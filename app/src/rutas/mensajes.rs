//! `POST /v1/messages` y `POST /v1/messages/count_tokens`: el formato de
//! mensajes de Anthropic, el que habla Claude Code.
//!
//! Es un paso directo a OpenRouter, que ya entiende ese formato en
//! `/api/v1/messages`. Lo que añade el servicio es lo mismo que en
//! `/v1/chat/completions`: la clave de aplicación, sus topes (`guardia.rs`) y
//! el registro de uso. Así Claude Code puede apuntar aquí con
//! `ANTHROPIC_BASE_URL=https://<servidor>` y `ANTHROPIC_AUTH_TOKEN=<clave de
//! aplicación>`, y cada proyecto gasta contra su propio presupuesto.
//!
//! El cuerpo y la respuesta viajan tal cual: un cliente de Anthropic espera
//! sus propios errores (`{"type":"error",...}`), así que los rechazos de
//! OpenRouter se devuelven sin envolver. Los nuestros (clave, topes) salen con
//! el sobre de siempre.

use std::{sync::Arc, time::Instant};

use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header::CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension,
};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{
    apps::Identidad,
    error::ErrorApi,
    guardia,
    rutas::{chat::reconcilia, uso::CABECERA_USO},
    upstream::Upstream,
    uso::Registro,
    Servicio,
};

const CABECERA_AVISO: HeaderName = HeaderName::from_static("x-presupuesto");
const CABECERA_UPSTREAM: HeaderName = HeaderName::from_static("x-upstream");

/// Cabeceras de Anthropic que se reenvían a OpenRouter si llegan.
const REENVIADAS: [&str; 2] = ["anthropic-version", "anthropic-beta"];

/// `POST /v1/messages`, con o sin `stream`.
pub async fn mensajes(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    cabeceras: HeaderMap,
    crudo: Bytes,
) -> Result<Response, ErrorApi> {
    let cuerpo = objeto_json(&crudo)?;
    let pedido = cuerpo
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let en_vivo = cuerpo
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let huella = crate::apps::hash(&cuerpo.to_string());
    let aviso = guardia::comprueba(&servicio, &quien, &huella)?;

    let mut registro = servicio.uso.abre(pedido);
    registro.app_id = quien.app_id();
    registro.huella = Some(huella);
    registro.upstream = Upstream::OpenRouter.nombre().to_string();
    registro.operacion = operacion(&cabeceras);
    let id_uso = registro.id.clone();

    let reloj = Instant::now();
    let respuesta = match servicio
        .openrouter
        .mensajes("/messages", &cuerpo, &reenviadas(&cabeceras))
        .await
    {
        Ok(r) => r,
        Err(fallo) => {
            registro.estado = fallo.estado.as_u16();
            registro.motivo_fin = Some(fallo.codigo.to_string());
            registro.latencia_ms = reloj.elapsed().as_millis() as i64;
            servicio.uso.anota(registro);
            return Err(fallo.con_uso(&id_uso));
        }
    };

    let estado = respuesta.status();
    let mut salida = HeaderMap::new();
    if let Ok(v) = HeaderValue::from_str(&id_uso) {
        salida.insert(CABECERA_USO, v);
    }
    if let Some(v) = aviso.as_deref().and_then(|a| HeaderValue::from_str(a).ok()) {
        salida.insert(CABECERA_AVISO, v);
    }
    salida.insert(CABECERA_UPSTREAM, HeaderValue::from_static("openrouter"));
    if let Some(tipo) = respuesta.headers().get(CONTENT_TYPE) {
        salida.insert(CONTENT_TYPE, tipo.clone());
    }

    // Rechazo de OpenRouter, o respuesta entera: se lee, se mide y se devuelve.
    if !estado.is_success() || !en_vivo {
        let datos = respuesta.bytes().await.unwrap_or_default();
        registro.latencia_ms = reloj.elapsed().as_millis() as i64;
        registro.estado = estado.as_u16();
        match serde_json::from_slice::<Value>(&datos) {
            Ok(json) if estado.is_success() => mide_respuesta(&mut registro, &json),
            Ok(json) => {
                registro.motivo_fin = json
                    .pointer("/error/type")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or(Some("openrouter_rechaza".into()));
            }
            Err(_) => registro.motivo_fin = Some("respuesta_ilegible".into()),
        }
        cierra(&servicio, registro);
        return Ok((estado, salida, datos).into_response());
    }

    // Streaming: cada trozo sale en cuanto llega; los eventos se leen al vuelo
    // para medir tokens, y el registro se anota cuando el flujo termina (o el
    // cliente se va).
    let (envia, recibe) = mpsc::channel::<Result<Bytes, std::io::Error>>(32);
    let servicio_flujo = servicio.clone();
    tokio::spawn(async move {
        let mut respuesta = respuesta;
        let mut lector = LectorSse::default();
        loop {
            match respuesta.chunk().await {
                Ok(Some(trozo)) => {
                    lector.lee(&trozo, &mut registro);
                    if envia.send(Ok(trozo)).await.is_err() {
                        registro.motivo_fin.get_or_insert("cliente_desconectado".into());
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    registro.motivo_fin = Some("flujo_cortado".into());
                    let _ = envia.send(Err(std::io::Error::other(e))).await;
                    break;
                }
            }
        }
        registro.latencia_ms = reloj.elapsed().as_millis() as i64;
        registro.estado = estado.as_u16();
        cierra(&servicio_flujo, registro);
    });

    let flujo = futures_util::stream::unfold(recibe, |mut recibe| async move {
        recibe.recv().await.map(|trozo| (trozo, recibe))
    });
    Ok((estado, salida, Body::from_stream(flujo)).into_response())
}

/// `POST /v1/messages/count_tokens`: no genera nada ni gasta crédito, así
/// que no pasa por los topes ni se anota. Solo exige clave, como todo `/v1`.
///
/// [SUPUESTO] OpenRouter atiende `/api/v1/messages/count_tokens`. Plan B si
/// responde 404: Claude Code lo trata como opcional y sigue funcionando.
pub async fn cuenta_tokens(
    State(servicio): State<Arc<Servicio>>,
    cabeceras: HeaderMap,
    crudo: Bytes,
) -> Result<Response, ErrorApi> {
    let cuerpo = objeto_json(&crudo)?;
    let respuesta = servicio
        .openrouter
        .mensajes("/messages/count_tokens", &cuerpo, &reenviadas(&cabeceras))
        .await?;
    let estado = respuesta.status();
    let mut salida = HeaderMap::new();
    if let Some(tipo) = respuesta.headers().get(CONTENT_TYPE) {
        salida.insert(CONTENT_TYPE, tipo.clone());
    }
    let datos = respuesta.bytes().await.unwrap_or_default();
    Ok((estado, salida, datos).into_response())
}

fn objeto_json(crudo: &[u8]) -> Result<Value, ErrorApi> {
    match serde_json::from_slice::<Value>(crudo) {
        Ok(v) if v.is_object() => Ok(v),
        _ => Err(ErrorApi::nuevo(
            StatusCode::BAD_REQUEST,
            "cuerpo_invalido",
            "El cuerpo tiene que ser un objeto JSON.",
        )),
    }
}

fn operacion(cabeceras: &HeaderMap) -> Option<String> {
    cabeceras
        .get("x-operacion")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().chars().take(120).collect::<String>())
        .filter(|v| !v.is_empty())
}

fn reenviadas(cabeceras: &HeaderMap) -> Vec<(&'static str, String)> {
    REENVIADAS
        .iter()
        .filter_map(|n| {
            cabeceras
                .get(*n)
                .and_then(|v| v.to_str().ok())
                .map(|v| (*n, v.to_string()))
        })
        .collect()
}

/// Lo medible de una respuesta de Anthropic completa (sin streaming).
fn mide_respuesta(registro: &mut Registro, json: &Value) {
    registro.id_openrouter = texto(json.get("id"));
    registro.modelo_servido = texto(json.get("model"));
    registro.proveedor = texto(json.get("provider"));
    registro.motivo_fin = texto(json.get("stop_reason"));
    if let Some(u) = json.get("usage") {
        suma_uso(registro, u);
    }
}

/// `usage` de Anthropic: `input_tokens`, `output_tokens` y los de caché. Si
/// OpenRouter añade `cost`, es el dato bueno.
fn suma_uso(registro: &mut Registro, u: &Value) {
    let n = |k: &str| u.get(k).and_then(Value::as_i64);
    if let Some(v) = n("input_tokens") {
        registro.tokens_entrada = v + n("cache_creation_input_tokens").unwrap_or(0);
    }
    if let Some(v) = n("cache_read_input_tokens") {
        registro.tokens_cache = v;
    }
    if let Some(v) = n("output_tokens") {
        registro.tokens_salida = v;
    }
    if let Some(c) = u.get("cost").and_then(Value::as_f64) {
        registro.coste = Some(c);
        registro.coste_origen = "openrouter".into();
    }
}

fn texto(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

/// Estima con el catálogo si no hay coste, anota y, si hay id de generación,
/// reconcilia con `/generation` en segundo plano.
///
/// [SUPUESTO] el `id` que devuelve OpenRouter en `/messages` es el de la
/// generación (`gen-...`). Plan B: si no lo es, la reconciliación no encuentra
/// nada y el registro se queda con el coste estimado del catálogo.
fn cierra(servicio: &Arc<Servicio>, mut registro: Registro) {
    let referencia = registro
        .modelo_servido
        .clone()
        .unwrap_or_else(|| registro.modelo_pedido.trim_start_matches('~').to_string());
    registro.estima(servicio.catalogo.precio(&referencia));
    let pendiente = registro
        .id_openrouter
        .clone()
        .filter(|id| id.starts_with("gen-") && registro.coste_origen != "openrouter");
    let id_uso = registro.id.clone();
    servicio.uso.anota(registro);
    if let Some(generacion) = pendiente {
        reconcilia(servicio.clone(), id_uso, generacion);
    }
}

/// Lee eventos SSE de Anthropic a medida que pasan, sin retenerlos: solo
/// `message_start` (id, modelo, tokens de entrada) y `message_delta` (tokens
/// de salida y motivo de fin).
#[derive(Default)]
struct LectorSse {
    pendiente: String,
}

impl LectorSse {
    fn lee(&mut self, trozo: &[u8], registro: &mut Registro) {
        self.pendiente.push_str(&String::from_utf8_lossy(trozo));
        while let Some(fin) = self.pendiente.find('\n') {
            let linea: String = self.pendiente.drain(..=fin).collect();
            let Some(datos) = linea.trim_end().strip_prefix("data:") else {
                continue;
            };
            let Ok(evento) = serde_json::from_str::<Value>(datos.trim()) else {
                continue;
            };
            match evento.get("type").and_then(Value::as_str) {
                Some("message_start") => {
                    if let Some(m) = evento.get("message") {
                        registro.id_openrouter = texto(m.get("id"));
                        registro.modelo_servido = texto(m.get("model"));
                        registro.proveedor = texto(m.get("provider"));
                        if let Some(u) = m.get("usage") {
                            suma_uso(registro, u);
                        }
                    }
                }
                Some("message_delta") => {
                    if let Some(r) = evento.pointer("/delta/stop_reason").and_then(Value::as_str) {
                        registro.motivo_fin = Some(r.to_string());
                    }
                    if let Some(u) = evento.get("usage") {
                        suma_uso(registro, u);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::uso::Uso;

    #[test]
    fn lee_tokens_de_un_flujo_partido() {
        let uso = Uso::nuevo(None);
        let mut r = uso.abre("~anthropic/claude-sonnet-latest".into());
        let mut lector = LectorSse::default();
        let flujo = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"gen-1\",\"model\":\"anthropic/claude-sonnet-5.5\",\"usage\":{\"input_tokens\":120,\"cache_read_input_tokens\":30,\"output_tokens\":1}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hola\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":42}}\n\n";
        // Partido por la mitad de una línea, como llega por la red.
        let (a, b) = flujo.split_at(57);
        lector.lee(a.as_bytes(), &mut r);
        lector.lee(b.as_bytes(), &mut r);
        assert_eq!(r.id_openrouter.as_deref(), Some("gen-1"));
        assert_eq!(r.modelo_servido.as_deref(), Some("anthropic/claude-sonnet-5.5"));
        assert_eq!(r.tokens_entrada, 120);
        assert_eq!(r.tokens_cache, 30);
        assert_eq!(r.tokens_salida, 42);
        assert_eq!(r.motivo_fin.as_deref(), Some("end_turn"));
    }

    #[test]
    fn mide_una_respuesta_entera() {
        let uso = Uso::nuevo(None);
        let mut r = uso.abre("x".into());
        let json: Value = serde_json::from_str(
            r#"{"id":"gen-2","model":"m","stop_reason":"tool_use","usage":{"input_tokens":10,"output_tokens":5,"cost":0.0012}}"#,
        )
        .unwrap();
        mide_respuesta(&mut r, &json);
        assert_eq!(r.tokens_entrada, 10);
        assert_eq!(r.tokens_salida, 5);
        assert_eq!(r.coste, Some(0.0012));
        assert_eq!(r.coste_origen, "openrouter");
        assert_eq!(r.motivo_fin.as_deref(), Some("tool_use"));
    }

    #[test]
    fn rechaza_un_cuerpo_que_no_es_objeto() {
        assert!(objeto_json(b"[1,2]").is_err());
        assert!(objeto_json(b"{\"model\":\"x\"}").is_ok());
    }
}
