//! Audio (etapa 13). De momento, la mitad que escucha: `POST
//! /v1/audio/transcriptions`, audio a texto. La que habla (`/v1/audio/speech`)
//! es la entrega 13b.
//!
//! Solo se compra en OpenRouter, con el mismo cuerpo que su ruta y con los
//! controles y la medición del chat: cortacircuitos, cuota, presupuesto y un
//! registro de uso por llamada, vaya bien o mal. El servicio no guarda ni el
//! audio ni el texto.

use std::{sync::Arc, time::Instant};

use axum::{
    extract::{rejection::JsonRejection, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde_json::Value;

use crate::{
    apps::Identidad,
    error::ErrorApi,
    guardia,
    rutas::{
        chat::{reconcilia, CABECERA_AVISO, CABECERA_UPSTREAM},
        uso::CABECERA_USO,
    },
    upstream::{Destino, Upstream},
    Servicio,
};

/// Lo más que puede pesar el cuerpo de una transcripción. El audio va en
/// base64, que engorda un tercio: 8 MB de cuerpo son unos 6 MB de audio, de
/// sobra para un turno de conversación y lejos de un dictado de una hora.
pub const TOPE_CUERPO: usize = 8 * 1024 * 1024;

/// `POST /v1/audio/transcriptions`: audio a texto.
///
/// El cuerpo es el de OpenRouter y se reenvía tal cual: `model`,
/// `input_audio: {data, format}` con el audio en base64, y lo que se quiera
/// añadir (`language`, `temperature`, `response_format`, `provider`). Vuelve
/// su JSON sin tocar (`text` y `usage`), con `X-Uso-Id` y `X-Upstream`.
pub async fn transcripciones(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    cabeceras: HeaderMap,
    cuerpo: Result<Json<Value>, JsonRejection>,
) -> Result<Response, ErrorApi> {
    let Json(cuerpo) = cuerpo.map_err(rechazo)?;
    let pedido = valida(&servicio, &cuerpo)?;

    // La huella es el hash del cuerpo entero, audio incluido: el mismo clip
    // mandado cinco veces en un minuto es un bucle, no una conversación.
    let huella = crate::apps::hash(&cuerpo.to_string());
    let aviso = guardia::comprueba(&servicio, &quien, &huella)?;

    let mut registro = servicio.uso.abre(pedido);
    registro.tipo = "transcripcion".into();
    registro.app_id = quien.app_id();
    registro.huella = Some(huella);
    registro.upstream = Upstream::OpenRouter.nombre().to_string();
    registro.operacion = cabeceras
        .get("x-operacion")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().chars().take(120).collect::<String>())
        .filter(|v| !v.is_empty());
    let id_uso = registro.id.clone();

    let reloj = Instant::now();
    let resultado = servicio.openrouter.transcribe(&cuerpo).await;
    registro.latencia_ms = reloj.elapsed().as_millis() as i64;

    let (respuesta, generacion) = match resultado {
        Ok(hecha) => hecha,
        Err(fallo) => {
            registro.estado = fallo.estado.as_u16();
            registro.motivo_fin = Some(fallo.codigo.to_string());
            servicio.uso.anota(registro);
            return Err(fallo.con_uso(&id_uso));
        }
    };

    registro.estado = StatusCode::OK.as_u16();
    registro.modelo_servido = Some(registro.modelo_pedido.clone());
    registro.id_openrouter = generacion.clone();
    let uso = respuesta.get("usage");
    let numero = |campo: &str| uso.and_then(|u| u.get(campo)).and_then(Value::as_f64);
    registro.tokens_entrada = numero("input_tokens").unwrap_or(0.0) as i64;
    registro.tokens_salida = numero("output_tokens").unwrap_or(0.0) as i64;
    registro.unidades = numero("seconds");
    // `usage.cost` es lo que cobró OpenRouter por esta transcripción: no hay
    // nada que estimar. [SUPUESTO] llega siempre. Plan B, ya puesto: si no
    // viene, se pregunta a `/generation` en segundo plano, como en el chat, y
    // mientras tanto el registro queda sin coste.
    let pendiente = match numero("cost") {
        Some(coste) => {
            registro.coste = Some(coste);
            registro.coste_origen = "openrouter".into();
            None
        }
        None => generacion,
    };
    servicio.uso.anota(registro);
    if let Some(generacion) = pendiente {
        reconcilia(servicio.clone(), id_uso.clone(), generacion);
    }

    let mut salida = HeaderMap::new();
    if let Ok(valor) = HeaderValue::from_str(&id_uso) {
        salida.insert(CABECERA_USO, valor);
    }
    if let Some(valor) = aviso.and_then(|a| HeaderValue::from_str(&a).ok()) {
        salida.insert(CABECERA_AVISO, valor);
    }
    salida.insert(
        CABECERA_UPSTREAM,
        HeaderValue::from_static(Upstream::OpenRouter.nombre()),
    );
    Ok((salida, (StatusCode::OK, Json(respuesta))).into_response())
}

/// Lo que tiene que traer el cuerpo antes de gastar nada. Devuelve el modelo
/// pedido.
fn valida(servicio: &Servicio, cuerpo: &Value) -> Result<String, ErrorApi> {
    let invalido = |mensaje: &str| {
        ErrorApi::nuevo(
            StatusCode::BAD_REQUEST,
            "cuerpo_invalido",
            mensaje.to_string(),
        )
    };
    let objeto = cuerpo
        .as_object()
        .ok_or_else(|| invalido("El cuerpo tiene que ser un objeto JSON."))?;

    // Sin modelo por defecto: en audio todavía no hay uno «de la casa».
    let pedido = objeto
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| {
            invalido("Hace falta \"model\": los de transcripción están en /v1/models?salida=transcription.")
        })?;
    solo_openrouter(servicio, pedido)?;

    let texto = |campo: &str| {
        objeto
            .get("input_audio")
            .and_then(|a| a.get(campo))
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
    };
    if texto("data").is_none() || texto("format").is_none() {
        return Err(invalido(
            "Hace falta \"input_audio\" con \"data\" (el audio en base64, sin prefijo de data URI) y \"format\" (wav, mp3, webm...).",
        ));
    }
    Ok(pedido.to_string())
}

/// El audio solo se compra en OpenRouter: un modelo con prefijo de otro
/// upstream o de una fuente declarativa se rechaza antes de salir.
pub(crate) fn solo_openrouter(servicio: &Servicio, pedido: &str) -> Result<(), ErrorApi> {
    let ajeno = Destino::de(pedido).upstream != Upstream::OpenRouter
        || crate::rutas::fuentes::resolver(servicio, pedido).is_some();
    if ajeno {
        return Err(ErrorApi::nuevo(
            StatusCode::BAD_REQUEST,
            "upstream_sin_audio",
            format!(
                "El audio solo se compra en OpenRouter: \"{pedido}\" lleva el prefijo de otro upstream. Pide el modelo sin prefijo."
            ),
        ));
    }
    Ok(())
}

/// Un cuerpo que axum no ha querido leer, con nuestro sobre: demasiado grande
/// es un `413` con código propio; lo demás, un `400` de cuerpo inválido.
fn rechazo(rechazo: JsonRejection) -> ErrorApi {
    if rechazo.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return ErrorApi::nuevo(
            StatusCode::PAYLOAD_TOO_LARGE,
            "audio_demasiado_grande",
            format!(
                "El cuerpo pasa de {} MB. Parte el audio en trozos más cortos.",
                TOPE_CUERPO / (1024 * 1024)
            ),
        );
    }
    ErrorApi::nuevo(
        StatusCode::BAD_REQUEST,
        "cuerpo_invalido",
        format!("El cuerpo tiene que ser JSON con Content-Type application/json: {rechazo}"),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::{
        catalogo::Catalogo,
        openrouter::{pruebas as falso, Cliente},
        uso::Uso,
    };
    use axum::body::to_bytes;
    use serde_json::json;

    fn servicio(base_openrouter: &str) -> Arc<Servicio> {
        let config = falso::config(base_openrouter, "http://127.0.0.1:1", None);
        Arc::new(Servicio {
            openrouter: Cliente::nuevo(&config),
            catalogo: Catalogo::default(),
            catalogo_video: crate::video::CatalogoVideo::default(),
            catalogo_fuentes: crate::fuentes::CatalogoFuentes::default(),
            uso: Uso::nuevo(Some("/no/existe/uso.db")),
            config,
        })
    }

    async fn pide(servicio: Arc<Servicio>, cuerpo: Value) -> Result<Response, ErrorApi> {
        pide_como(servicio, Identidad::administracion(), cuerpo).await
    }

    async fn pide_como(
        servicio: Arc<Servicio>,
        quien: Identidad,
        cuerpo: Value,
    ) -> Result<Response, ErrorApi> {
        let mut cabeceras = HeaderMap::new();
        cabeceras.insert("x-operacion", HeaderValue::from_static("sesion-7"));
        transcripciones(
            State(servicio),
            Extension(quien),
            cabeceras,
            Ok(Json(cuerpo)),
        )
        .await
    }

    fn clip() -> Value {
        json!({
            "model": "openai/whisper-1",
            "input_audio": { "data": "UklGRg==", "format": "wav" },
            "language": "es"
        })
    }

    #[tokio::test]
    async fn una_transcripcion_vuelve_tal_cual_y_queda_medida_con_su_coste() {
        let (base, peticiones) = falso::servidor_falso(
            200,
            r#"{"text":"Son doce euros con cincuenta.","usage":{"seconds":9.2,"input_tokens":83,"output_tokens":30,"total_tokens":113,"cost":0.000508}}"#,
        );
        let servicio = servicio(&base);
        let respuesta = pide(servicio.clone(), clip()).await.unwrap();

        assert_eq!(respuesta.status(), StatusCode::OK);
        assert_eq!(respuesta.headers()["x-upstream"], "openrouter");
        let id_uso = respuesta.headers()["x-uso-id"]
            .to_str()
            .unwrap()
            .to_string();
        let cuerpo = to_bytes(respuesta.into_body(), 1 << 20).await.unwrap();
        assert!(String::from_utf8_lossy(&cuerpo).contains("Son doce euros"));

        // A OpenRouter le llega la ruta de audio, el cuerpo sin tocar y su clave.
        let peticion = peticiones.recv().unwrap();
        assert!(
            peticion.starts_with("POST /audio/transcriptions"),
            "{peticion}"
        );
        assert!(peticion.contains(r#""language":"es""#));
        assert!(peticion.contains("authorization: Bearer sk-or-prueba"));

        let r = servicio.uso.uno(&id_uso).unwrap();
        assert_eq!(r.tipo, "transcripcion");
        assert_eq!(r.unidades, Some(9.2));
        assert_eq!(r.coste, Some(0.000508));
        assert_eq!(r.coste_origen, "openrouter");
        assert_eq!((r.tokens_entrada, r.tokens_salida), (83, 30));
        assert_eq!(r.operacion.as_deref(), Some("sesion-7"));
        assert_eq!(r.estado, 200);
        assert!(r.huella.is_some());
    }

    #[tokio::test]
    async fn un_rechazo_de_openrouter_tambien_se_anota() {
        let (base, _peticiones) =
            falso::servidor_falso(400, r#"{"error":{"message":"Model not found","code":400}}"#);
        let servicio = servicio(&base);
        let fallo = pide(servicio.clone(), clip()).await.unwrap_err();
        assert_eq!(fallo.codigo, "openrouter_rechaza");
        assert_eq!(fallo.estado, StatusCode::BAD_REQUEST);
        let r = servicio.uso.ultimos(1, None, None, None).remove(0);
        assert_eq!(r.tipo, "transcripcion");
        assert_eq!(r.estado, 400);
        assert_eq!(r.coste, None);
    }

    #[tokio::test]
    async fn lo_que_no_vale_se_rechaza_sin_salir_ni_anotar() {
        // Nadie escucha en el puerto 1: si saliera, el error sería otro.
        let servicio = servicio("http://127.0.0.1:1");
        let casos = [
            (json!([1, 2]), "cuerpo_invalido"),
            (
                json!({ "input_audio": { "data": "x", "format": "wav" } }),
                "cuerpo_invalido",
            ),
            (json!({ "model": "openai/whisper-1" }), "cuerpo_invalido"),
            (
                json!({ "model": "openai/whisper-1", "input_audio": { "data": "x" } }),
                "cuerpo_invalido",
            ),
            (
                json!({ "model": "hf:openai/whisper-large-v3", "input_audio": { "data": "x", "format": "wav" } }),
                "upstream_sin_audio",
            ),
            (
                json!({ "model": "rq:openai/whisper-1", "input_audio": { "data": "x", "format": "wav" } }),
                "upstream_sin_audio",
            ),
        ];
        for (cuerpo, codigo) in casos {
            let fallo = pide(servicio.clone(), cuerpo.clone()).await.unwrap_err();
            assert_eq!(fallo.codigo, codigo, "{cuerpo}");
            assert_eq!(fallo.estado, StatusCode::BAD_REQUEST);
        }
        assert_eq!(servicio.uso.total(), 0);
    }

    #[tokio::test]
    async fn el_mismo_clip_cinco_veces_en_un_minuto_es_un_bucle() {
        // La administración no tiene topes; una aplicación, sí.
        let servicio = servicio("http://127.0.0.1:1");
        let app = Identidad {
            app: Some(crate::apps::App {
                id: "app_desdecero".into(),
                nombre: "desdecero".into(),
                activa: true,
                creada: "2026-12-01T00:00:00Z".into(),
                limites: Default::default(),
            }),
            admin: false,
        };
        let mut codigos = Vec::new();
        for _ in 0..6 {
            let fallo = pide_como(servicio.clone(), app.clone(), clip())
                .await
                .unwrap_err();
            codigos.push(fallo.codigo);
        }
        // Cinco intentos salen (y fallan: no hay nadie al otro lado); el
        // sexto ya no sale.
        assert_eq!(codigos[4], "openrouter_inalcanzable");
        assert_eq!(codigos[5], "bucle");
        assert_eq!(servicio.uso.total(), 5);
    }
}
