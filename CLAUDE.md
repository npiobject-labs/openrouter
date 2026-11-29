# openrouter — instrucciones del proyecto

Flujo "PC arranca, móvil continúa": el desarrollo, la revisión y las pruebas se hacen desde sesiones en la nube (claude.ai/code con este repo seleccionado, desde web o móvil), con el PC apagado. Trabaja en español. Perfil del usuario: desarrollador senior en solitario; no expliques conceptos básicos; marca toda suposición no verificada como [SUPUESTO] e indica su plan B.

## Parámetros

| Parámetro | Valor |
|---|---|
| Proyecto | `openrouter` |
| Owner de GitHub | `npiobject-labs` |
| App de Fly.io | `openrouter-npiobject-labs` |
| Carpeta de Drive (id) | `1PHZR1t8BjYHhIqvCzrzA2US6S1SVRDEj` |
| Subdominio del VPS | `apisor.oracle402.com` (variable `API_DOMINIO`) |
| Puerto interno en el VPS | `8081` (variable `VPS_PUERTO_INTERNO`) |

Esta tabla la rellena sola `.github/workflows/init-plantilla.yml` en el primer push de un repo creado desde la plantilla; no hay nada que tocar a mano salvo el id de Drive.

- **App de Fly.io**: `derivada` significa que `deploy.yml` la calcula como `<repo>-<owner>` en minúsculas, saneado a `[a-z0-9-]` y recortado a 30 caracteres. Si existe la variable de repositorio `FLY_APP`, esa manda; anota aquí el valor cuando la definas.
- **Carpeta de Drive (id)**: vacío significa que este proyecto no usa Drive. Ver ARRANQUE.md para activarlo a mitad de proyecto.

## Fuente de verdad

El repositorio `npiobject-labs/openrouter`, rama `main`, es la **única** fuente de verdad, tanto para el código como para la documentación de `docs/planificacion/`. Todo lo que importe vive aquí y se edita aquí.

Google Drive es **opcional** y, cuando está configurado, **solo un destino de copias**, nunca un origen:

- Si el id de la sección **Parámetros** está vacío, este proyecto no usa Drive: omite el paso sin comentarlo.
- Si hay id, al cerrar sesión se suben copias de `docs/planificacion/` a esa carpeta. Solo crear o sobrescribir por nombre: nunca borrar ni renombrar nada en Drive.
- Nunca se toma nada de Drive como origen ni se importa contenido desde allí. Si el repo y Drive difieren, gana el repo.
- La carpeta tiene que ser una carpeta normal de `Mi unidad`. Nunca uses el "Proyecto" de Drive del mismo nombre: el conector no puede escribir en él.

La carpeta local del PC es un espejo de solo lectura. Nunca la trates como origen ni construyas un camino local → nube.

## URLs vivas

| Qué | URL | Despliegue |
|---|---|---|
| Mock estático (Pages) | https://npiobject-labs.github.io/openrouter/ | `.github/workflows/pages.yml` en push a `main` |
| Bitácora (Pages) | https://npiobject-labs.github.io/openrouter/bitacora.html | idem; el índice lo genera `pages.yml` |
| Backend (Fly.io, opcional) | `https://<app de Fly>.fly.dev/` · `/salud` · `/holamundo` | `.github/workflows/deploy.yml` en push a `main` que toque `app/**`; previsualización de `main` |
| **Backend en el VPS (producción)** | https://apisor.oracle402.com/ · `/salud` · `/v1/...` | `.github/workflows/deploy-vps.yml` en push a `release` que toque `app/**` o `vps/**`; `release` solo avanza cuando el usuario lo pide |
| Comprobación del backend (Pages) | https://npiobject-labs.github.io/openrouter/holamundo.html | página estática que llama a `/holamundo` y `/salud` desde el navegador |
| Consola del servicio (Pages) | https://npiobject-labs.github.io/openrouter/consola.html | cliente de referencia; pide la clave de servicio y llama a `/v1/...` |
| Documentación de la API (Pages) | https://npiobject-labs.github.io/openrouter/api.html | contrato para apps consumidoras; lo genera `docs/openapi.json` |
| **Conectar una aplicación (Pages)** | https://npiobject-labs.github.io/openrouter/conectar.html | asistente de alta: crea la app, le pone topes, prueba su clave y entrega el código; es la guía para cada nueva conexión |

Pages está siempre activo. Fly también: `FLY_API_TOKEN` es un secreto de la organización `npiobject-labs` y lo heredan sus repos **públicos**, así que `deploy.yml` despliega sin configurar nada. Si el repo fuera privado (plan Free) o viviera fuera de la organización, el secreto no llega y `deploy.yml` termina en verde con el aviso "Fly no configurado" sin desplegar nada.

## Código

- Todo cambio termina en commit + push a `main`. Mensajes de commit en español, imperativo.
- Backend en `app/` (Rust, axum + tokio + reqwest). `GET /` devuelve texto plano; `GET /salud` devuelve `{"ok":true,"build":"<BUILD_ID>",...}`, donde `BUILD_ID` es el SHA que inyecta el workflow, más si hay clave de OpenRouter y de servicio configuradas.
- El contrato del servicio vive bajo `/v1/`, compatible con la API de OpenAI donde hay equivalente. Publicada una ruta, no se rompe: lo incompatible iría a `/v2/`. Hoy existen `GET /v1/estado` (consulta la clave en OpenRouter, no gasta crédito), `GET /v1/models` (catálogo completo con caché de una hora; `?upstream=hf` para el de Hugging Face), `POST /v1/chat/completions` (proxy fino, sin streaming hasta la etapa 7) `POST /v1/messages` y `POST /v1/messages/count_tokens` (formato de Anthropic, el de Claude Code: paso directo a OpenRouter con streaming, topes y registro de uso, en `rutas/mensajes.rs`) las de uso (`GET /v1/uso`, `GET /v1/uso/{id}`, `GET /v1/uso/resumen` y `GET /v1/uso/exportar`) las de aplicaciones (`POST /v1/apps`, `GET /v1/apps` y `DELETE /v1/apps/{id}`) las de presupuesto (`GET /v1/presupuesto` y `PUT /v1/apps/{id}/presupuesto`) y las de vídeo (`GET /v1/videos/models`, `POST /v1/videos/estimar`, `POST /v1/videos`, `GET /v1/videos/{id}` y `GET /v1/videos/{id}/contenido`) y las de fuentes (`GET /v1/fuentes`, `POST /v1/fuentes`, `DELETE /v1/fuentes/{id}` y `POST /v1/fuentes/{id}/probar`).
- **Upstreams (etapa 9).** El servicio compra en dos sitios: OpenRouter, como siempre, y el **router de Hugging Face** (`https://router.huggingface.co/v1`, API de OpenAI; una clave da acceso a Groq, Cerebras, Together, Fireworks, DeepInfra, Novita, Scaleway, OVHcloud, Nscale...). Lo decide el **prefijo del id de modelo** (`app/src/upstream.rs`): `hf:<id>` va a Hugging Face sin el prefijo (`hf:meta-llama/Llama-3.3-70B-Instruct:groq` pide `meta-llama/Llama-3.3-70B-Instruct:groq`; `:<host>` elige quién sirve, `:cheapest` y `:fastest` dejan elegir al router); todo lo demás va a OpenRouter tal cual. Las claves siguen viviendo solo en `app/src/openrouter.rs`.
- El token es **opcional**: `HF_TOKEN` (secreto de repositorio, lo vuelca `deploy.yml` a Fly) y `VPS_HF_TOKEN` (al `.env` del VPS vía `deploy-vps.yml`; no es obligatorio para desplegar). Sin él, un `hf:` responde `503 upstream_sin_configurar` y el resto funciona; `/salud` y `/v1/estado` dicen qué hay en `"upstreams": {"openrouter": true, "hf": false}`. Los rechazos de Hugging Face salen con `hf_rechaza` / `hf_inalcanzable` / `hf_tardo_demasiado`, mismo sobre.
- **Catálogo**: a OpenRouter se le pide `/models?output_modalities=all`, así que `/v1/models` trae también imagen, vídeo, voz, transcripción y embeddings (filtro `salida=<modalidad>`), y cada modelo conserva `canonical_slug`, `hugging_face_id` y dice su `upstream`. `GET /v1/models?upstream=hf` da el catálogo del router normalizado: `hf:<id>` con el precio del host más barato y `hf:<id>:<host>` por cada host con precio, latencia y tokens/s; caché de una hora por upstream.
- **Requesty (etapa 10)** es el tercer upstream, prefijo **`rq:`** (`rq:vertex/gemini-3.1-flash-lite@eu`, `rq:nebius/openai/gpt-oss-120b`). Endpoint `https://router.eu.requesty.ai/v1` (`REQUESTY_BASE` solo para pruebas). Clave opcional: `REQUESTY_API_KEY` (Fly) y `VPS_REQUESTY_API_KEY` (VPS), creadas con el **registro de prompts apagado** y tope de 2 $/mes en su panel. `/v1/models?upstream=rq` da su catálogo con `region`, `retencion`, `retencion_dias`, `entrena` y `cuantizacion` (en los demás upstreams, `null`), y los filtros `region=eu` y `sin_retencion=1`. El coste es el real de `usage.cost` (`coste_origen = "rq"`), sin reconciliar. Errores `rq_rechaza` / `rq_inalcanzable` / `rq_tardo_demasiado`.
- **Respaldo automático (etapa 10).** Si una consulta a OpenRouter falla sin llegar a contestar (sin conexión, tiempo agotado, 5xx, 429 o 402), se repite con el mismo modelo: primero en Hugging Face (por el `hugging_face_id` que publica OpenRouter) y después en Requesty (por nombre normalizado; la variante de la UE que no retiene ni entrena, la más barata; con `json_schema` si la consulta lo pide). Un 4xx se devuelve tal cual. La respuesta dice quién contestó en `X-Upstream` y, si hubo respaldo, `X-Respaldo: openrouter`; `X-Respaldo: no` en la petición lo apaga. Cada intento es un registro de uso, y los de respaldo van sin huella para no disparar el cortacircuitos de bucles.
- **Vídeo (etapa 11, `app/src/video.rs` y `rutas/videos.rs`).** Generar y editar vídeo con la API asíncrona de vídeo de OpenRouter (`/videos`, `/videos/{id}`, `/videos/{id}/content`; catálogo en `/videos/models` con precios por SKU: céntimos o dólares por segundo, por resolución, con o sin audio, o por token de vídeo) y con **Higgsfield** (`https://api.higgsfield.ai`, cabecera `Authorization: Key <clave>`, una ruta por modelo, estado en `/requests/{id}/status`, estimador gratuito en `/estimate/{modelo}`, salidas públicas 7 días, no cobra lo que falla). Ids: sin prefijo, OpenRouter; `higgsfield:<modelo>`, Higgsfield. Clave opcional `HIGGSFIELD_API_KEY` / `VPS_HIGGSFIELD_API_KEY`. `POST /v1/videos` estima antes de encolar (SKUs de OpenRouter o estimador de Higgsfield; sin forma de estimar, 1 $) y corta con `402 presupuesto_insuficiente` si no cabe en lo que le queda a la app; el registro de uso cuenta lo estimado hasta que el trabajo termina y entonces lo sustituye por el real (OpenRouter `usage.cost`), el estimado (Higgsfield) o 0 si falló. Los trabajos viven en la tabla `videos`; `GET /v1/videos/{id}` pregunta al proveedor como mucho cada 3 s. Los vídeos de OpenRouter se descargan por `/v1/videos/{id}/contenido`, porque su URL pide la clave; los de Higgsfield, por su URL pública. La consola tiene una sección «Vídeo».
- **Fuentes declarativas (etapa 12, `app/src/fuentes.rs` y `rutas/fuentes.rs`).** Un proveedor más ya no es código: cualquier API compatible con OpenAI se da de alta en caliente con `POST /v1/fuentes` (solo administración; id `[a-z][a-z0-9-]{1,23}`, no reservado: `openrouter`, `hf`, `huggingface`, `rq`, `requesty`, `higgsfield`, `auto`, `alias`, `todas`), queda en la tabla `fuentes` y sus modelos se piden como `<fuente>:<modelo>` (los ids de OpenRouter llevan `/` antes de cualquier `:`, así que no chocan). La clave de cada fuente se cifra con ChaCha20-Poly1305 (clave derivada con SHA-256 de `FUENTES_CLAVE_MAESTRA`, nonce de 12 bytes de `randomblob`, guardada como `v1:<hex>`) y no sale nunca: `GET /v1/fuentes` enseña a las apps solo nombre, prefijo, tipo, región, retención y salud; la administración ve además base, precios, `activa` y `con_clave`. Sin `FUENTES_CLAVE_MAESTRA` solo se admiten fuentes sin clave; si la maestra cambia, las claves guardadas dan `503 fuente_clave_ilegible` hasta volver a darlas de alta. El alta comprueba la salud al momento (`GET <base><ruta_modelos>`, no gasta) y `POST /v1/fuentes/{id}/probar` la repite; `DELETE` desactiva, no borra. Catálogo en `/v1/models?upstream=<fuente>` con caché de una hora (precios de `pricing` o los declarados, `region` y `retencion` de la fuente). Chat: mismos controles de `guardia.rs` y mismo registro de uso con `upstream` = id de la fuente; coste de `usage.cost` (`coste: usage`) o estimado con precios (`coste: catalogo`); sin respaldo; errores `fuente_rechaza` / `fuente_inalcanzable` / `fuente_tardo_demasiado`. La consola tiene un panel «Fuentes» (solo administración) y las añade al selector del catálogo.
- **Medición igual para los dos**: `guardia.rs` corta antes de salir hacia cualquiera, y el registro de uso lleva `upstream` (`/v1/uso` y hermanas aceptan `?upstream=`, el resumen `agrupar=upstream`). El coste de Hugging Face queda `estimado` con su catálogo (el del host pedido, o el del más barato) y no se reconcilia: `/generation` es solo de OpenRouter. `tools/verificar-servicio.sh` comprueba todo esto con `CON_HF`.
- **Todo `/v1` exige `Authorization: Bearer <clave>`**, y sin `SERVICIO_CLAVE` configurada el servicio responde `503` a todo `/v1`: un proxy abierto en una URL pública es crédito regalado. Desde la etapa 5 hay dos tipos de clave: `SERVICIO_CLAVE` es la **de administración**, la única que entra en `/v1/apps` y la única que ve el gasto de todas; las **de aplicación** se dan de alta en `POST /v1/apps`, se revocan con `DELETE /v1/apps/{id}` sin tocar el despliegue, y solo ven lo suyo. La clave de OpenRouter (`OPENROUTER_API_KEY`) solo la conoce `app/src/openrouter.rs` y nunca sale del backend.
- **Todo error sale con el mismo sobre**, venga del servicio o de OpenRouter: `{"ok":false,"error":{"message","code","type"}}`. `message`, `code` y `type` van en inglés porque es lo que leen sin adaptaciones los clientes de la API de OpenAI; `code` es nuestro código estable en español (`sin_clave`, `clave_invalida`, `openrouter_rechaza`, `ruta_desconocida`, `sin_configurar`...) y `type` se deduce del estado HTTP. Cuando rechaza OpenRouter se conserva su código de estado y su cuerpo original en `error.upstream`. `deploy.yml` lo verifica en cada despliegue y falla si el sobre cambia.
- **Toda llamada a `/v1/chat/completions` queda medida**, salga bien o mal: tokens, coste, latencia, proveedor, modelo servido y motivo de fin van al histórico (`app/src/uso.rs`), que desde la etapa 4 es una base SQLite en el volumen de Fly montado en `/datos`. El id del registro vuelve en la cabecera `X-Uso-Id`, que va en `expose_headers` del CORS junto a `X-Cache`. El coste sale primero estimado con los precios del catálogo y una tarea en segundo plano lo reconcilia con `GET /generation` de OpenRouter; `coste_origen` dice cuál de los dos es.
- **El histórico vive en un volumen de Fly**, `datos`, montado en `/datos`, con SQLite en modo WAL y una sola conexión bajo mutex. El volumen lo crea `deploy.yml` si no existe, comprobando antes que no esté: `flyctl volumes create` no es idempotente y cada despliegue dejaría uno suelto. Obliga a una sola máquina, que es lo que ya hace `--ha=false`. Si el fichero no se puede abrir, el servicio avisa por el log y sigue en memoria en vez de caerse; `GET /v1/estado` lo delata con `"almacen":"memoria"` y `deploy.yml` falla el run. `BD_RUTA` cambia el fichero, y solo se usa para probar en el PC.
- **De cada clave de aplicación solo se guarda su hash** (`app/src/apps.rs`, SHA-256): la clave se enseña una sola vez al crearla y no hay forma de recuperarla. Dar de baja **desactiva, no borra**, porque el histórico de uso referencia la aplicación y un informe del mes pasado tiene que poder decir quién gastó. La clave se genera con `randomblob` del propio SQLite, para no añadir una dependencia solo por esto. `deploy.yml` comprueba en cada despliegue que `GET /v1/apps` no devuelve ni claves ni hashes.
- **Cada llamada se anota con su aplicación**, y la cabecera opcional `X-Operacion` guarda el trabajo de negocio al que pertenece, para agrupar después varias llamadas de un mismo presupuesto. Con clave de aplicación, `/v1/uso` y sus rutas hermanas solo devuelven lo de esa aplicación, y un registro ajeno responde como si no existiera; con la de administración, `?app=` filtra y `agrupar=app` reparte el gasto.
- **Cada aplicación puede llevar topes** (`app/src/guardia.rs`): presupuesto en dólares por día o por mes con umbral de aviso y de corte, y cuota de llamadas por minuto. Antes de salir hacia OpenRouter se comprueban en este orden, del más barato al más caro de evaluar: el cortacircuitos de bucles, la cuota y el presupuesto. Pasado el aviso, la respuesta lleva la cabecera `X-Presupuesto` sin cortar nada; pasado el corte, `402 presupuesto_agotado`. **La clave de administración no tiene topes**: ponérselos sería encerrarse fuera de casa, y `deploy.yml` lo comprueba en cada despliegue.
- **El cortacircuitos mira la huella del cuerpo**, no el ritmo: la misma consulta repetida cinco veces en un minuto se corta con `429 bucle`, mientras que cinco consultas distintas pasan. Un bucle repite; un uso intenso, no. La huella es el hash del cuerpo ya completado, así que dos peticiones sin `model` cuentan como la misma.
- Secretos y variables del backend: `OPENROUTER_API_KEY` y `SERVICIO_CLAVE` (secretos de repositorio, los vuelca `deploy.yml` a Fly), `MODELO_DEFECTO` (variable de repositorio, opcional), `FUENTES_CLAVE_MAESTRA` (secreto opcional: cifra las claves de las fuentes declarativas; larga y aleatoria, y si se pierde hay que volver a dar de alta las claves), `CORS_ORIGENES` (lista de orígenes separada por comas; vacía = cualquiera; en el VPS la fija `deploy-vps.yml` desde `VPS_CORS_ORIGENES`, por defecto Pages), y `OPENROUTER_BASE` y `BD_RUTA` (solo para pruebas locales).
- **El VPS tiene sus propios secretos**, con prefijo `VPS_`: `VPS_HOST`, `VPS_USUARIO`, `VPS_SSH_CLAVE` (clave dedicada, la crea `tools/vps-clave.ps1`), `VPS_HOST_KEY` (huella del servidor), `VPS_OPENROUTER_API_KEY` (clave de OpenRouter distinta de la de Fly, con límite de crédito en OpenRouter) y `VPS_SERVICIO_CLAVE` (clave de administración del VPS, distinta de la de Fly); opcional `VPS_FUENTES_CLAVE_MAESTRA` (la de las fuentes en el VPS, distinta de la de Fly). Variables: `VPS_PUERTO` (SSH; es variable y no secreto porque como secreto GitHub enmascara cada «22» del log), `VPS_PUERTO_INTERNO`, `API_DOMINIO`. Fly y el VPS son dos despliegues con dos bases y dos juegos de claves de aplicación: no se sincronizan.
- `openrouter-backend --salud` es el healthcheck del contenedor: pide `/salud` al propio proceso y sale con 0 o 1. La imagen no lleva `curl`. El apagado limpio atiende SIGINT y SIGTERM (el de `docker stop` y el de Fly).
- **La verificación de un despliegue es un solo script**, `tools/verificar-servicio.sh <url> <sha>`, que llaman `deploy.yml` y `deploy-vps.yml`: `/salud` con el SHA, `/holamundo` con CORS, el sobre de error, `/v1/apps` sin claves, `/v1/presupuesto` con `administracion:true`, `/v1/uso`, `/v1/fuentes` (sin claves, alta y baja en caliente de una fuente de prueba), y con clave de OpenRouter `/v1/estado` (`almacen:sqlite`) y `/v1/models`. Si añades una comprobación, va ahí y vale para los dos.
- `/v1/uso`, `/v1/uso/resumen` y `/v1/uso/exportar` aceptan `?operacion=` (el valor de `X-Operacion`), y el resumen `agrupar=operacion`: es como una aplicación de presupuestos pregunta cuánto costó cada presupuesto.
- `GET /holamundo` devuelve `holamundo` en texto plano; `/holamundo` y `/salud` llevan `Access-Control-Allow-Origin: *` porque los consume `docs/holamundo.html` desde Pages (otro origen). Si añades más rutas para el frontend, ponles la misma cabecera. `deploy.yml` verifica las dos rutas y falla si cambian.
- `GET /v1/models` da el formato de la API de OpenAI más precio en dólares por millón, contexto, modalidades y si admite herramientas y salida estructurada. Filtros: `texto`, `proveedor`, `contexto_min`, `gratis=1`; con `refrescar=1` se salta la caché. La cabecera `X-Cache` dice de dónde salió la lista (`miss`, `hit`, `stale`), y va en `expose_headers` del CORS para que el navegador pueda leerla. Si OpenRouter no responde se sirve la copia caducada antes que un error.
- **`docs/openapi.json` es el contrato publicado** y la fuente única de la documentación: `docs/api.html` no repite nada, lo lee y se pinta sola. Toda etapa que publique, cambie o retire una ruta actualiza ese JSON en el mismo commit, sube `info.version` a la etapa entregada y mueve la etapa de `x-etapas` a `estado: "entregada"`. Las rutas que aún no existen viven solo en `x-etapas`, nunca en `paths`: quien genere un cliente desde el contrato debe obtener únicamente lo que ya responde. Los códigos de error se listan en `x-codigos-de-error`.
- **Toda conexión de una aplicación nueva empieza en `docs/conectar.html`**, y se llega desde la consola (llamada bajo la cabecera y dentro del panel de Aplicaciones) y desde el pie de `consola.html`, `api.html` e `index.html`. Una página a la que solo se llega escribiendo la URL no existe: hace de verdad cada paso (alta, topes, prueba con la clave de la aplicación) y entrega el fragmento de código para PowerShell, Python, JavaScript, Rust y curl con la URL del servidor elegido y la clave como marcador. Comparte servidores y clave de administración guardada con la consola. Su lista de reglas para el repositorio consumidor (secreto `LLM_API_KEY`, módulo aislado, funcionar sin clave, proteger la propia API) es la referencia; `docs/planificacion/integracion-gestionpresupuestos.md` es la misma guía en texto. `tools/probar-clave.ps1` hace el paso de prueba desde el PC.
- **Las cabeceras también son contrato.** El JSON sale con `application/json; charset=utf-8` (PowerShell 5.1 decodifica en Latin-1 lo que no lo declara) y el CORS admite `X-Operacion` en el preflight (sin eso, el navegador bloquea a cualquier cliente web que siga el contrato). `tools/verificar-servicio.sh` comprueba las dos en cada despliegue: las encontró el primer consumidor real, no la verificación.
- `docs/consola.html` es el cliente de referencia del servicio y crece con cada etapa. Tiene selector de servidor (VPS por defecto, Fly, y cualquier otro con `?api=https://...`) y guarda una clave por servidor en `localStorage`. `docs/index.html` es el mock de todas las etapas, no llama a nada.
- `docs/holamundo.html` toma el nombre de la app de Fly del `<meta name="fly-app">` (`<repo>-<owner>`, como lo deriva `deploy.yml`). Si el proyecto define `FLY_APP` con otro nombre, actualiza ese `content` en el mismo commit.
- `app/fly.toml` no lleva clave `app`: el nombre se pasa con `--app` desde `deploy.yml`.
- El backend escucha en 8080, que es lo que espera Fly; la variable de entorno `PUERTO` solo la usa `tools/arrancar.ps1` para probar en el PC.
- Mocks estáticos en `docs/`. `docs/index.html` es el mock vivo; los anteriores se archivan en `docs/mocks/NNN-nombre.html`.
- El índice `docs/mocks/index.html` lo genera `pages.yml` en cada publicación, leyendo el `<title>` y el `<meta name="build">` de cada mock archivado. No lo edites ni lo commitees: está en `.gitignore`.
- Cada mock lleva `<meta name="build" content="OP-B1-AAAAMMDD-NNN">` con un número nuevo en cada iteración.
- Nunca pongas claves, endpoints internos ni datos reales en `docs/`: el sitio es público.

## Documentación

- Cada documento de planificación, decisión o resumen de sesión se escribe en `docs/planificacion/` de este repo, y solo ahí se edita.
- Si existe `docs/plantilla/`, es el historial de la plantilla de origen que apartó `init-plantilla.yml`: referencia de solo lectura, nunca se edita ni se mezcla con `docs/planificacion/`.
- Si hay id de Drive en **Parámetros**, al cerrar sesión se sube copia como fichero, sin conversión a formato Google (`disableConversionToGoogleType=true`), tanto `.md` como `.html/.png/.svg`.
- No hay edición incremental en Drive: se vuelve a subir el fichero completo con el mismo nombre, o con sufijo de versión (`-v2`, `-v3`) si quieres conservar la copia anterior.

## Verificación antes de avisar

**El sandbox de la sesión no alcanza Pages, Fly ni el VPS**: `curl` a `*.github.io`, `*.fly.dev` o al VPS devuelve `CONNECT tunnel failed, response 403`. Tampoco hay daemon de Docker. Por eso **la verificación de un despliegue la hace siempre un workflow**, que corre en el runner de GitHub y sí tiene salida a internet:

- `pages.yml` da por bueno el despliegue con el paso `deploy-pages`, **pero eso solo prueba que el artefacto se subió**, no que se esté sirviendo. Si tras el push aparece además un run `pages build and deployment` con un paso `Build with Jekyll`, el **Source** de Pages sigue en «Deploy from a branch»: el sitio sirve la raíz del repo (README en `/`, `docs/` colgando de `/docs/`) y los runs de `pages.yml` salen verdes sin efecto. Comprobarlo es parte de la verificación; el arreglo es manual, en Settings.
- `deploy.yml` (Fly) y `deploy-vps.yml` (VPS) terminan llamando a `tools/verificar-servicio.sh`, que hace `curl` a `/salud` (falla si la respuesta no contiene el SHA del commit), a `/holamundo`, al sobre de error y, con clave, a `/v1/apps`, `/v1/presupuesto`, `/v1/uso`, `/v1/estado` y `/v1/models`. Las que hablan con OpenRouter solo corren si el despliegue tiene su clave; no gastan crédito.

No anuncies "puedes probarlo" hasta confirmar por la API de GitHub Actions que el run del workflow para el SHA que acabas de enviar está en `success`. Si en 5 minutos no está, avisa del fallo con la causa leída en los logs, no del éxito. Al avisar, da siempre: SHA, URL y número de `build`.

Si necesitas comprobar algo desde la sesión, hazlo contra la API de GitHub (`https://api.github.com/repos/npiobject-labs/openrouter/actions/runs/...`), que sí es accesible.

`pages.yml` solo se puede validar en `main`: el entorno `github-pages` únicamente despliega desde la rama por defecto, así que un `workflow_dispatch` sobre una rama de trabajo no sirve de verificación. `deploy.yml` sí acepta cualquier rama.

## Despliegue

- Estático: GitHub Pages vía `.github/workflows/pages.yml` (push a `main` publica `docs/`). Requiere **Settings → Pages → Source: GitHub Actions** una vez a mano. Se aplica también a este repo: el sitio de la plantilla estuvo sirviendo el README hasta que se hizo.
- **Backend de producción: el VPS**, vía `.github/workflows/deploy-vps.yml` en push a `release`. La rama `release` solo avanza con fast-forward desde `main` y solo cuando el usuario lo pide; nunca se desarrolla en ella. El workflow construye la imagen en el runner con el `Dockerfile` de `app/`, la transfiere por SSH (`docker save | docker load`, sin registro de por medio), escribe `/srv/openrouter/.env` desde los secretos, ejecuta `vps/desplegar.sh <sha>` y verifica con `tools/verificar-servicio.sh`. A mano con un SHA anterior es un rollback. En el VPS: el Caddy que ya sirve otros dominios reenvía `apisor.oracle402.com` al contenedor publicado solo en `127.0.0.1:8081` (`vps/apisor.caddy` va a `/etc/caddy/sites.d/`, importado por nombre desde el `Caddyfile`); datos en `/srv/openrouter/datos`, copias diarias con `sqlite3 .backup` en `/srv/openrouter/copias` (`vps/copia.sh` + timer de systemd). `vps-preparar.yml` (a mano, idempotente) prepara la máquina; `vps-inspeccionar.yml` (a mano, solo lectura) dice qué hay en ella. Guía de operación en `docs/planificacion/runbook-vps.md`.
- Backend de previsualización (opcional): Fly.io vía `.github/workflows/deploy.yml`. `FLY_API_TOKEN` **llega heredado de la organización `npiobject-labs`** (secreto de organización, repos públicos); no hay que crear ni guardar ningún token por proyecto. Nunca lo imprimas en los logs.
- Si el proyecto usa además un VPS con rama `release`, solo tocas `release` cuando el usuario lo pida explícitamente.
- No intentes SSH, scp, rsync ni curl al VPS, a Fly ni a `*.github.io` desde la sesión: el sandbox los bloquea.

## Aterrizaje en el PC

- Solo a petición y solo con Claude Desktop conectado: `tools/aterrizar.ps1` (idempotente, sobrescribe la copia local sin preguntar). "¿Estoy al día?" = `tools/estado.ps1`. Ambos aceptan `-Proyecto`, `-Owner`, `-Remote`, `-Root` y `-Rama`.
- `tools/arrancar.ps1` levanta la app entera en el PC sin tocar la nube: compila el backend, lo sirve en `localhost:8080` y publica `docs/` en `localhost:8081`. Acepta `-PuertoApi`, `-PuertoWeb`, `-Release` y `-SinNavegador`. Necesita Rust; no necesita Docker.
- `tools/probar-bom.ps1` prueba el servicio con un fichero de materiales real: lee `.xlsx` sin Excel ni módulos, manda solo la cabecera y unas filas, pide el mapeo de columnas con salida estructurada y enseña lo que costó la llamada. `-SoloMuestra` enseña lo que se enviaría sin gastar crédito, y `-Comparar` mide el mismo BOM contra tres escalones de precio del catálogo, porque la calidad del mapeo depende del modelo y un modelo pequeño rellena nulos con toda la confianza. Guía en `docs/planificacion/prueba-bom.md`.
- `tools/apps.ps1` gestiona las aplicaciones desde el PC con la clave de administración: sin argumentos lista, `-Crear <nombre>` da de alta y enseña la clave una sola vez, `-Baja <id>` la revoca pidiendo que escribas el id, y `-Gasto` reparte el consumo por aplicación con su nombre en vez del identificador.
- `tools/eliminar.ps1` borra el proyecto entero: app de Fly, repositorio y copia local. Sin `-Confirmar` solo enseña el plan; con él pide escribir el nombre. Drive y las sesiones quedan a mano. Solo se ejecuta si el usuario lo pide explícitamente.
- Servidas desde `localhost`, las páginas de `docs/` llaman al backend local en vez de al de Fly, tomando el puerto de `?api=` (8080 por defecto). En Pages no cambia nada.

## Cierre de sesión

- Termina cada sesión con un resumen de 5 líneas (qué cambió, SHA, URL para probar, resultado en Drive, qué falta), guárdalo en el repo en `docs/planificacion/sesiones/AAAAMMDD-HHMM.md` y, si hay id de Drive, sube copia a Drive en `sesiones/`.
- Además, entrada nueva en `docs/bitacora/AAAAMMDD-HHMM.json` (ver sección **Bitácora**).

## Bitácora

Página pública: https://npiobject-labs.github.io/openrouter/bitacora.html · formato en `docs/bitacora/README.md`.

BITACORA: al cerrar sesión, además del resumen en docs/planificacion/sesiones/,
crea SIEMPRE un fichero nuevo docs/bitacora/AAAAMMDD-HHMM.json. Nunca edites ni
borres entradas anteriores, y nunca toques docs/bitacora.html ni
docs/bitacora/index.json (lo genera el workflow de Pages).

Campos: fecha (ISO con zona), titulo, objetivo, prompts (array de objetos con
texto y nota opcional), cambios (array), sha, sha_completo, run (id del run de
Actions), mock (ruta relativa al mock archivado de esa sesión), build, pagina,
fly (URL de /salud o null), pendiente (array), enlaces (array de {texto,url}),
notas. Obligatorios: fecha y titulo; el workflow falla si faltan.

Los prompts son una transcripción fiel de lo que pidió el usuario en esa sesión,
en sus términos, no un resumen de lo que hiciste. Si la sesión fue larga y la
transcripción es aproximada, dilo en el campo notas.

docs/ es público: nunca copies a la bitácora prompts que contengan claves,
rutas internas, datos personales o nombres de clientes. Si un prompt los
contiene, resúmelo en su lugar y anótalo en notas.
