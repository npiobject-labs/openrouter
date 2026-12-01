use std::time::Duration;

use axum::http::StatusCode;
use reqwest::Client;
use serde_json::{json, Value};

use crate::{
    config::{Config, REFERER, TITULO},
    error::ErrorApi,
    upstream::{Conexion, Upstream},
    video::ProveedorVideo,
};

/// Las consultas a un modelo pueden tardar; el resto de llamadas, no.
const ESPERA_CHAT: Duration = Duration::from_secs(120);
const ESPERA_CORTA: Duration = Duration::from_secs(20);
/// El proveedor de una transcripción corta a los 60 s de proceso: con 90 el
/// que corta es él, y su error llega entero.
const ESPERA_AUDIO: Duration = Duration::from_secs(90);

/// Cliente HTTP hacia los upstreams. Es el único sitio del servicio que conoce
/// las claves: la de OpenRouter desde la etapa 1 y, desde la 9, el token del
/// router de Hugging Face. Cada método recibe el `Upstream` al que habla;
/// `info_clave` y `generacion` son solo de OpenRouter porque solo él las tiene.
pub struct Cliente {
    http: Client,
    conexiones: [Conexion; 3],
    /// Higgsfield va aparte: no es un upstream de chat, solo de vídeo.
    base_hg: String,
    clave_hg: Option<String>,
}

impl Cliente {
    pub fn nuevo(config: &Config) -> Self {
        let http = Client::builder()
            .user_agent(TITULO)
            .build()
            .expect("no se pudo construir el cliente HTTP");
        Self {
            http,
            conexiones: [
                Conexion {
                    upstream: Upstream::OpenRouter,
                    base: config.base_openrouter.clone(),
                    clave: config.clave_openrouter.clone(),
                },
                Conexion {
                    upstream: Upstream::HuggingFace,
                    base: config.base_hf.clone(),
                    clave: config.clave_hf.clone(),
                },
                Conexion {
                    upstream: Upstream::Requesty,
                    base: config.base_rq.clone(),
                    clave: config.clave_rq.clone(),
                },
            ],
            base_hg: config.base_hg.clone(),
            clave_hg: config.clave_hg.clone(),
        }
    }

    /// El cliente HTTP compartido (lo usan también las fuentes declarativas).
    pub fn http(&self) -> &Client {
        &self.http
    }

    fn conexion(&self, upstream: Upstream) -> &Conexion {
        self.conexiones
            .iter()
            .find(|c| c.upstream == upstream)
            .expect("cada upstream tiene su conexión")
    }

    /// Si hay clave para ese upstream. No dice cuál.
    pub fn configurado(&self, upstream: Upstream) -> bool {
        self.conexion(upstream).configurada()
    }

    /// `{"openrouter": true, "hf": false}`: lo que enseñan `/salud` y
    /// `/v1/estado` para que un despliegue sepa qué puede comprar.
    pub fn configurados(&self) -> Value {
        let mut mapa = serde_json::Map::new();
        for c in &self.conexiones {
            mapa.insert(c.upstream.nombre().to_string(), json!(c.configurada()));
        }
        mapa.insert("higgsfield".into(), json!(self.clave_hg.is_some()));
        Value::Object(mapa)
    }

    /// La base y la clave de un upstream, o el 503 que corresponde. Para
    /// OpenRouter sigue siendo `sin_configurar`, que es lo publicado; para los
    /// demás, `upstream_sin_configurar`, porque el servicio sí funciona.
    fn acceso(&self, upstream: Upstream) -> Result<(&str, &str), ErrorApi> {
        let c = self.conexion(upstream);
        let clave = c.clave.as_deref().ok_or_else(|| match upstream {
            Upstream::OpenRouter => ErrorApi::sin_configurar("clave de OpenRouter"),
            otro => ErrorApi::upstream_sin_configurar(otro),
        })?;
        Ok((&c.base, clave))
    }

    /// `GET /key`: etiqueta, uso y límite de la clave. No gasta crédito, así que
    /// sirve para comprobar la conexión en cada despliegue. Solo OpenRouter.
    pub async fn info_clave(&self) -> Result<Value, ErrorApi> {
        let upstream = Upstream::OpenRouter;
        let (base, clave) = self.acceso(upstream)?;
        let respuesta = self
            .http
            .get(format!("{base}/key"))
            .bearer_auth(clave)
            .timeout(ESPERA_CORTA)
            .send()
            .await
            .map_err(|e| sin_alcanzar(upstream, "no se pudo consultar la clave", e))?;

        let estado = respuesta.status();
        let cuerpo: Value = respuesta
            .json()
            .await
            .map_err(|e| respuesta_ilegible(upstream, e))?;

        if !estado.is_success() {
            return Err(ErrorApi::nuevo(
                StatusCode::SERVICE_UNAVAILABLE,
                upstream.codigo_rechaza(),
                format!("OpenRouter respondió {estado} al comprobar la clave."),
            )
            .con_upstream(cuerpo));
        }

        // La respuesta viene envuelta en "data"; devolvemos solo el contenido.
        Ok(cuerpo.get("data").cloned().unwrap_or(cuerpo))
    }

    /// `GET /models`: el catálogo entero del upstream. No gasta crédito, pero
    /// son cientos de modelos, así que se cachea arriba.
    ///
    /// A OpenRouter se le pide con `output_modalities=all`: sin el parámetro
    /// devuelve solo los modelos que escriben texto y esconde los de imagen,
    /// vídeo, voz, transcripción y embeddings. Hugging Face no lo conoce y
    /// devuelve todo lo que sirve.
    pub async fn modelos(&self, upstream: Upstream) -> Result<Value, ErrorApi> {
        let (base, clave) = self.acceso(upstream)?;
        let mut peticion = self.http.get(format!("{base}/models"));
        if upstream == Upstream::OpenRouter {
            peticion = peticion.query(&[("output_modalities", "all")]);
        }
        let respuesta = peticion
            .bearer_auth(clave)
            .timeout(ESPERA_CORTA)
            .send()
            .await
            .map_err(|e| sin_alcanzar(upstream, "no se pudo traer el catálogo", e))?;

        let estado = respuesta.status();
        let cuerpo: Value = respuesta
            .json()
            .await
            .map_err(|e| respuesta_ilegible(upstream, e))?;

        if !estado.is_success() {
            return Err(ErrorApi::nuevo(
                StatusCode::BAD_GATEWAY,
                upstream.codigo_rechaza(),
                format!(
                    "{} respondió {estado} al pedir el catálogo.",
                    upstream.titulo()
                ),
            )
            .con_upstream(cuerpo));
        }
        Ok(cuerpo)
    }

    /// `POST /chat/completions`: se reenvía el cuerpo tal cual y se devuelve la
    /// respuesta tal cual, con su bloque `usage`. Si rechaza, el fallo sale por
    /// `ErrorApi` como cualquier otro: quien llama ve un solo formato de error.
    /// El `model` del cuerpo tiene que venir ya sin nuestro prefijo: de eso se
    /// encarga `Destino`, antes de llegar aquí.
    pub async fn chat(&self, upstream: Upstream, cuerpo: Value) -> Result<Value, ErrorApi> {
        let (base, clave) = self.acceso(upstream)?;
        let mut peticion = self
            .http
            .post(format!("{base}/chat/completions"))
            .bearer_auth(clave);
        if upstream == Upstream::OpenRouter {
            // OpenRouter usa estas dos para atribuir el tráfico en su panel.
            peticion = peticion
                .header("HTTP-Referer", REFERER)
                .header("X-Title", TITULO);
        }
        let respuesta = peticion
            .json(&cuerpo)
            .timeout(ESPERA_CHAT)
            .send()
            .await
            .map_err(|e| sin_alcanzar(upstream, "no se pudo lanzar la consulta", e))?;

        let estado = respuesta.status();
        let cuerpo: Value = respuesta
            .json()
            .await
            .map_err(|e| respuesta_ilegible(upstream, e))?;

        if !estado.is_success() {
            return Err(ErrorApi::de_upstream(upstream, estado, cuerpo));
        }
        Ok(cuerpo)
    }

    /// `POST /audio/transcriptions`: audio a texto, solo en OpenRouter. El
    /// cuerpo se reenvía tal cual y vuelve su JSON (`text` y `usage`, con el
    /// coste real) junto al id de la generación, que viaja en la cabecera
    /// `X-Generation-Id` y no en el cuerpo.
    pub async fn transcribe(&self, cuerpo: &Value) -> Result<(Value, Option<String>), ErrorApi> {
        let upstream = Upstream::OpenRouter;
        let (base, clave) = self.acceso(upstream)?;
        let respuesta = self
            .http
            .post(format!("{base}/audio/transcriptions"))
            .bearer_auth(clave)
            .header("HTTP-Referer", REFERER)
            .header("X-Title", TITULO)
            .json(cuerpo)
            .timeout(ESPERA_AUDIO)
            .send()
            .await
            .map_err(|e| sin_alcanzar(upstream, "no se pudo lanzar la transcripción", e))?;

        let estado = respuesta.status();
        let generacion = respuesta
            .headers()
            .get("x-generation-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let cuerpo: Value = respuesta
            .json()
            .await
            .map_err(|e| respuesta_ilegible(upstream, e))?;

        if !estado.is_success() {
            return Err(ErrorApi::de_upstream(upstream, estado, cuerpo));
        }
        Ok((cuerpo, generacion))
    }

    /// `GET /generation?id=`: la contabilidad real de una generación ya
    /// terminada. Tampoco gasta crédito. Solo OpenRouter la tiene: el coste de
    /// Hugging Face se queda en la estimación del catálogo.
    ///
    /// [SUPUESTO] el coste viene en `total_cost` y el proveedor en
    /// `provider_name`, dentro de `data`. Plan B si cambian esos nombres: el
    /// registro se queda con el coste estimado del catálogo, que es lo que ya
    /// hace cuando esta llamada falla.
    pub async fn generacion(&self, id: &str) -> Result<Value, ErrorApi> {
        let upstream = Upstream::OpenRouter;
        let (base, clave) = self.acceso(upstream)?;
        let respuesta = self
            .http
            .get(format!("{base}/generation"))
            .query(&[("id", id)])
            .bearer_auth(clave)
            .timeout(ESPERA_CORTA)
            .send()
            .await
            .map_err(|e| sin_alcanzar(upstream, "no se pudo consultar la generación", e))?;

        let estado = respuesta.status();
        let cuerpo: Value = respuesta
            .json()
            .await
            .map_err(|e| respuesta_ilegible(upstream, e))?;

        if !estado.is_success() {
            return Err(ErrorApi::de_upstream(upstream, estado, cuerpo));
        }
        Ok(cuerpo.get("data").cloned().unwrap_or(cuerpo))
    }
}

impl Cliente {
    /// Si hay clave para generar vídeo con ese proveedor.
    pub fn video_configurado(&self, p: ProveedorVideo) -> bool {
        match p {
            ProveedorVideo::OpenRouter => self.configurado(Upstream::OpenRouter),
            ProveedorVideo::Higgsfield => self.clave_hg.is_some(),
        }
    }

    /// La petición ya autenticada para el proveedor de vídeo: OpenRouter con
    /// `Bearer` y Higgsfield con `Key`, como pide su documentación.
    fn video_peticion(
        &self,
        p: ProveedorVideo,
        metodo: reqwest::Method,
        ruta: &str,
    ) -> Result<reqwest::RequestBuilder, ErrorApi> {
        match p {
            ProveedorVideo::OpenRouter => {
                let (base, clave) = self.acceso(Upstream::OpenRouter)?;
                Ok(self
                    .http
                    .request(metodo, format!("{base}{ruta}"))
                    .bearer_auth(clave)
                    .header("HTTP-Referer", REFERER)
                    .header("X-Title", TITULO))
            }
            ProveedorVideo::Higgsfield => {
                let clave = self.clave_hg.as_deref().ok_or_else(|| {
                    ErrorApi::nuevo(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "upstream_sin_configurar",
                        "El servicio no tiene clave de Higgsfield configurada (secreto \
                         HIGGSFIELD_API_KEY); los modelos \"higgsfield:\" no responden hasta que \
                         se defina.",
                    )
                })?;
                Ok(self
                    .http
                    .request(metodo, format!("{}{ruta}", self.base_hg))
                    .header("Authorization", format!("Key {clave}")))
            }
        }
    }

    /// Manda la petición y devuelve el JSON, o el error con el sobre de siempre.
    async fn video_json(
        &self,
        p: ProveedorVideo,
        peticion: reqwest::RequestBuilder,
        espera: Duration,
    ) -> Result<Value, ErrorApi> {
        let respuesta = peticion
            .timeout(espera)
            .send()
            .await
            .map_err(|e| video_sin_alcanzar(p, e))?;
        let estado = respuesta.status();
        let cuerpo: Value = respuesta.json().await.unwrap_or(Value::Null);
        if !estado.is_success() {
            return Err(match p {
                ProveedorVideo::OpenRouter => {
                    ErrorApi::de_upstream(Upstream::OpenRouter, estado, cuerpo)
                }
                ProveedorVideo::Higgsfield => ErrorApi {
                    estado,
                    codigo: "higgsfield_rechaza",
                    mensaje: cuerpo
                        .get("detail")
                        .map(|d| {
                            d.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| d.to_string())
                        })
                        .unwrap_or_else(|| format!("Higgsfield respondió {estado}.")),
                    upstream: Some(cuerpo),
                    uso: None,
                },
            });
        }
        Ok(cuerpo)
    }

    /// El catálogo de vídeo del proveedor, bruto. No gasta crédito.
    pub async fn video_modelos(&self, p: ProveedorVideo) -> Result<Value, ErrorApi> {
        let ruta = match p {
            ProveedorVideo::OpenRouter => "/videos/models",
            ProveedorVideo::Higgsfield => "/models",
        };
        let peticion = self.video_peticion(p, reqwest::Method::GET, ruta)?;
        self.video_json(p, peticion, ESPERA_CORTA).await
    }

    /// Lo que cobrará Higgsfield por un trabajo, en dólares, sin encolarlo:
    /// `POST /estimate/{modelo}` con el mismo cuerpo.
    pub async fn video_estima_higgsfield(
        &self,
        modelo: &str,
        cuerpo: &Value,
    ) -> Result<f64, ErrorApi> {
        let peticion = self
            .video_peticion(
                ProveedorVideo::Higgsfield,
                reqwest::Method::POST,
                &format!("/estimate/{modelo}"),
            )?
            .json(cuerpo);
        let r = self
            .video_json(ProveedorVideo::Higgsfield, peticion, ESPERA_CORTA)
            .await?;
        r.get("usd")
            .and_then(|u| {
                u.as_str()
                    .and_then(|t| t.parse().ok())
                    .or_else(|| u.as_f64())
            })
            .ok_or_else(|| {
                ErrorApi::nuevo(
                    StatusCode::BAD_GATEWAY,
                    "respuesta_ilegible",
                    "Higgsfield no devolvió el importe estimado (usd).",
                )
                .con_upstream(r.clone())
            })
    }

    /// Encola un trabajo. OpenRouter: `POST /videos` con `model` en el
    /// cuerpo. Higgsfield: `POST /{modelo}` con el cuerpo del modelo.
    pub async fn video_crea(
        &self,
        p: ProveedorVideo,
        modelo: &str,
        cuerpo: &Value,
    ) -> Result<Value, ErrorApi> {
        let ruta = match p {
            ProveedorVideo::OpenRouter => "/videos".to_string(),
            ProveedorVideo::Higgsfield => format!("/{modelo}"),
        };
        let peticion = self
            .video_peticion(p, reqwest::Method::POST, &ruta)?
            .json(cuerpo);
        self.video_json(p, peticion, ESPERA_CHAT).await
    }

    /// El estado de un trabajo en el proveedor.
    pub async fn video_estado(&self, p: ProveedorVideo, id: &str) -> Result<Value, ErrorApi> {
        let ruta = match p {
            ProveedorVideo::OpenRouter => format!("/videos/{id}"),
            ProveedorVideo::Higgsfield => format!("/requests/{id}/status"),
        };
        let peticion = self.video_peticion(p, reqwest::Method::GET, &ruta)?;
        self.video_json(p, peticion, ESPERA_CORTA).await
    }

    /// El vídeo de un trabajo de OpenRouter, que solo se descarga con su clave.
    /// Se devuelve la respuesta sin leer para pasarla al cliente en flujo.
    pub async fn video_contenido(
        &self,
        id: &str,
        indice: u32,
    ) -> Result<reqwest::Response, ErrorApi> {
        let p = ProveedorVideo::OpenRouter;
        let respuesta = self
            .video_peticion(p, reqwest::Method::GET, &format!("/videos/{id}/content"))?
            .query(&[("index", indice)])
            .timeout(ESPERA_CHAT)
            .send()
            .await
            .map_err(|e| video_sin_alcanzar(p, e))?;
        let estado = respuesta.status();
        if !estado.is_success() {
            let cuerpo: Value = respuesta.json().await.unwrap_or(Value::Null);
            return Err(ErrorApi::de_upstream(Upstream::OpenRouter, estado, cuerpo));
        }
        Ok(respuesta)
    }
}

fn video_sin_alcanzar(p: ProveedorVideo, e: reqwest::Error) -> ErrorApi {
    match p {
        ProveedorVideo::OpenRouter => sin_alcanzar(Upstream::OpenRouter, "vídeo", e),
        ProveedorVideo::Higgsfield => ErrorApi::nuevo(
            StatusCode::BAD_GATEWAY,
            if e.is_timeout() {
                "higgsfield_tardo_demasiado"
            } else {
                "higgsfield_inalcanzable"
            },
            format!("vídeo: {e}"),
        ),
    }
}

fn sin_alcanzar(upstream: Upstream, que: &str, e: reqwest::Error) -> ErrorApi {
    let codigo = if e.is_timeout() {
        upstream.codigo_tardo_demasiado()
    } else {
        upstream.codigo_inalcanzable()
    };
    ErrorApi::nuevo(StatusCode::BAD_GATEWAY, codigo, format!("{que}: {e}"))
}

fn respuesta_ilegible(upstream: Upstream, e: reqwest::Error) -> ErrorApi {
    ErrorApi::nuevo(
        StatusCode::BAD_GATEWAY,
        "respuesta_ilegible",
        format!("{} devolvió algo que no es JSON: {e}", upstream.titulo()),
    )
}

#[cfg(test)]
pub(crate) mod pruebas {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
    };

    use super::*;

    /// Un servidor HTTP de una sola petición en un hilo, para ver qué manda el
    /// cliente sin salir de la máquina: la sesión no llega ni a OpenRouter ni
    /// a Hugging Face. Devuelve la base (`http://127.0.0.1:puerto`) y un canal
    /// por el que llega la petición cruda (línea de estado, cabeceras y cuerpo).
    pub(crate) fn servidor_falso(estado: u16, cuerpo: &str) -> (String, mpsc::Receiver<String>) {
        let escucha = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", escucha.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let respuesta = format!(
            "HTTP/1.1 {estado} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{cuerpo}",
            cuerpo.len()
        );
        thread::spawn(move || {
            let (mut flujo, _) = escucha.accept().unwrap();
            let mut bytes = Vec::new();
            let mut trozo = [0u8; 4096];
            loop {
                let n = flujo.read(&mut trozo).unwrap_or(0);
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&trozo[..n]);
                let texto = String::from_utf8_lossy(&bytes);
                if let Some(fin) = texto.find("\r\n\r\n") {
                    let largo = texto
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if bytes.len() >= fin + 4 + largo {
                        break;
                    }
                }
            }
            flujo.write_all(respuesta.as_bytes()).unwrap();
            let _ = flujo.flush();
            let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
        });
        (base, rx)
    }

    pub(crate) fn config(base_openrouter: &str, base_hf: &str, clave_hf: Option<&str>) -> Config {
        Config {
            clave_openrouter: Some("sk-or-prueba".into()),
            clave_hf: clave_hf.map(str::to_string),
            clave_rq: None,
            clave_hg: None,
            clave_servicio: None,
            modelo_defecto: "m".into(),
            modelo_multimodal: "mm".into(),
            base_openrouter: base_openrouter.into(),
            base_hf: base_hf.into(),
            base_rq: "http://127.0.0.1:1".into(),
            base_hg: "http://127.0.0.1:1".into(),
            build: "dev".into(),
            puerto: 0,
            bd: None,
            cors_origenes: Vec::new(),
            clave_maestra_fuentes: None,
        }
    }

    #[tokio::test]
    async fn a_openrouter_se_le_pide_el_catalogo_completo() {
        let (base, peticiones) = servidor_falso(200, r#"{"data":[{"id":"a/b"}]}"#);
        let cliente = Cliente::nuevo(&config(&base, "http://127.0.0.1:1", None));

        let cuerpo = cliente.modelos(Upstream::OpenRouter).await.unwrap();
        assert_eq!(cuerpo["data"][0]["id"], "a/b");

        let peticion = peticiones.recv().unwrap();
        let primera = peticion.lines().next().unwrap();
        assert!(
            primera.starts_with("GET /models?output_modalities=all HTTP/1.1"),
            "{primera}"
        );
        assert!(peticion.contains("authorization: Bearer sk-or-prueba"));
    }

    #[tokio::test]
    async fn sin_token_de_hugging_face_responde_503_upstream_sin_configurar() {
        let cliente = Cliente::nuevo(&config("http://127.0.0.1:1", "http://127.0.0.1:1", None));
        assert!(cliente.configurado(Upstream::OpenRouter));
        assert!(!cliente.configurado(Upstream::HuggingFace));
        assert_eq!(
            cliente.configurados(),
            json!({ "openrouter": true, "hf": false, "rq": false, "higgsfield": false })
        );

        let fallo = cliente
            .chat(
                Upstream::HuggingFace,
                json!({ "model": "openai/gpt-oss-120b" }),
            )
            .await
            .unwrap_err();
        assert_eq!(fallo.estado, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(fallo.codigo, "upstream_sin_configurar");
        assert!(fallo.mensaje.contains("HF_TOKEN"), "{}", fallo.mensaje);

        // El catálogo de Hugging Face, igual.
        let fallo = cliente.modelos(Upstream::HuggingFace).await.unwrap_err();
        assert_eq!(fallo.codigo, "upstream_sin_configurar");
    }

    #[tokio::test]
    async fn la_consulta_a_hugging_face_lleva_su_token_y_el_modelo_sin_prefijo() {
        let (base, peticiones) = servidor_falso(
            200,
            r#"{"id":"chatcmpl-1","model":"openai/gpt-oss-120b","usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
        );
        let cliente = Cliente::nuevo(&config("http://127.0.0.1:1", &base, Some("hf_prueba")));

        let respuesta = cliente
            .chat(
                Upstream::HuggingFace,
                json!({ "model": "openai/gpt-oss-120b:groq", "messages": [] }),
            )
            .await
            .unwrap();
        assert_eq!(respuesta["usage"]["completion_tokens"], 5);

        let peticion = peticiones.recv().unwrap();
        assert!(
            peticion.starts_with("POST /chat/completions HTTP/1.1"),
            "{peticion}"
        );
        assert!(peticion.contains("authorization: Bearer hf_prueba"));
        assert!(
            !peticion.contains("sk-or-prueba"),
            "la clave de OpenRouter no puede viajar a Hugging Face"
        );
        assert!(
            !peticion.to_ascii_lowercase().contains("http-referer"),
            "las cabeceras de atribución son de OpenRouter"
        );
        assert!(peticion.contains(r#""model":"openai/gpt-oss-120b:groq""#));
    }

    #[tokio::test]
    async fn un_rechazo_de_hugging_face_sale_con_su_codigo_y_su_cuerpo() {
        let (base, _peticiones) = servidor_falso(
            404,
            r#"{"error":{"message":"The requested model does not exist."}}"#,
        );
        let cliente = Cliente::nuevo(&config("http://127.0.0.1:1", &base, Some("hf_prueba")));

        let fallo = cliente
            .chat(Upstream::HuggingFace, json!({ "model": "no/existe" }))
            .await
            .unwrap_err();
        assert_eq!(fallo.estado, StatusCode::NOT_FOUND, "se conserva el estado");
        assert_eq!(fallo.codigo, "hf_rechaza");
        assert_eq!(fallo.mensaje, "The requested model does not exist.");
        assert!(fallo.upstream.is_some());
    }
}
