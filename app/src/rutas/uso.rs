use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    http::{
        header::{HeaderName, CONTENT_DISPOSITION, CONTENT_TYPE},
        StatusCode,
    },
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde_json::{json, Value};

use crate::{apps::Identidad, error::ErrorApi, upstream::Upstream, uso::Agrupacion, Servicio};

/// Cabecera con la que el cliente sabe qué registro mirar después. Va en
/// `expose_headers` del CORS: sin eso el navegador no la deja leer.
pub const CABECERA_USO: HeaderName = HeaderName::from_static("x-uso-id");

const POR_DEFECTO: usize = 50;

/// `GET /v1/uso`: las últimas llamadas, de la más reciente a la más antigua.
///
/// Desde la etapa 4 salen del histórico en disco, así que sobreviven a un
/// reinicio. Para ventanas de tiempo y totales está `/v1/uso/resumen`.
pub async fn lista(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    Query(parametros): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ErrorApi> {
    let n = parametros
        .get("n")
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(POR_DEFECTO)
        .clamp(1, 1000);

    let app = filtro_de_app(&quien, &parametros);
    let operacion = filtro_de_operacion(&parametros);
    let upstream = filtro_de_upstream(&servicio, &parametros)?;
    let tipo = filtro_de_tipo(&parametros)?;
    Ok(Json(json!({
        "object": "list",
        "data": servicio.uso.ultimos_de_tipo(
            n,
            app.as_deref(),
            operacion.as_deref(),
            upstream.as_deref(),
            tipo.as_deref(),
        ),
        "total": servicio.uso.total(),
    })))
}

/// `GET /v1/uso/{id}`: una llamada concreta, la que devolvió `X-Uso-Id`.
pub async fn una(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ErrorApi> {
    servicio
        .uso
        .uno(&id)
        // Una aplicacion solo ve sus propias llamadas: un registro de otra no
        // existe para ella.
        .filter(|r| quien.admin || r.app_id == quien.app_id())
        .map(|r| Json(json!(r)))
        .ok_or_else(|| {
            ErrorApi::nuevo(
                StatusCode::NOT_FOUND,
                "uso_desconocido",
                format!("No hay registro de uso con id {id}."),
            )
        })
}

/// `GET /v1/uso/resumen`: totales por día, modelo, aplicación, operación o
/// upstream.
///
/// `desde` y `hasta` se comparan como texto contra la fecha ISO, así que valen
/// tanto `2026-09-12` como `2026-09-12T14:00:00Z`. Sin ellos, todo el histórico.
pub async fn resumen(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    Query(parametros): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ErrorApi> {
    let agrupar = Agrupacion::desde(parametros.get("agrupar").map(String::as_str));
    let app = filtro_de_app(&quien, &parametros);
    let operacion = filtro_de_operacion(&parametros);
    let upstream = filtro_de_upstream(&servicio, &parametros)?;
    let tipo = filtro_de_tipo(&parametros)?;
    let filas = servicio.uso.resumen_de_tipo(
        intervalo(&parametros, "desde").as_deref(),
        intervalo(&parametros, "hasta").as_deref(),
        &agrupar,
        app.as_deref(),
        operacion.as_deref(),
        upstream.as_deref(),
        tipo.as_deref(),
    );

    // Los contadores se suman como enteros: un "llamadas: 3.0" en el JSON
    // obliga a la app que lee a redondear sin motivo.
    let cuenta = |campo: &str| -> i64 {
        filas
            .iter()
            .filter_map(|f| f.get(campo).and_then(Value::as_i64))
            .sum()
    };
    // El `+ 0.0` evita el "-0.0" con el que sale la suma de nada.
    let coste: f64 = filas
        .iter()
        .filter_map(|f| f.get("coste").and_then(Value::as_f64))
        .sum::<f64>()
        + 0.0;

    Ok(Json(json!({
        "object": "list",
        "agrupar": match agrupar {
            Agrupacion::Modelo => "modelo",
            Agrupacion::App => "app",
            Agrupacion::Operacion => "operacion",
            Agrupacion::Upstream => "upstream",
            Agrupacion::Tipo => "tipo",
            Agrupacion::Dia => "dia",
        },
        "data": filas,
        "totales": {
            "llamadas": cuenta("llamadas"),
            "fallos": cuenta("fallos"),
            "tokens_entrada": cuenta("tokens_entrada"),
            "tokens_salida": cuenta("tokens_salida"),
            "coste": coste,
        },
    })))
}

/// `GET /v1/uso/exportar`: el histórico de un intervalo en JSON o en CSV.
///
/// El CSV va con `Content-Disposition` para que el navegador lo guarde con un
/// nombre decente en vez de pintarlo en pantalla.
pub async fn exportar(
    State(servicio): State<Arc<Servicio>>,
    Extension(quien): Extension<Identidad>,
    Query(parametros): Query<HashMap<String, String>>,
) -> Result<Response, ErrorApi> {
    let formato = parametros
        .get("formato")
        .map(String::as_str)
        .unwrap_or("json");

    let app = filtro_de_app(&quien, &parametros);
    let operacion = filtro_de_operacion(&parametros);
    let upstream = filtro_de_upstream(&servicio, &parametros)?;
    let tipo = filtro_de_tipo(&parametros)?;
    let registros = servicio.uso.intervalo_de_tipo(
        intervalo(&parametros, "desde").as_deref(),
        intervalo(&parametros, "hasta").as_deref(),
        app.as_deref(),
        operacion.as_deref(),
        upstream.as_deref(),
        tipo.as_deref(),
    );

    match formato {
        "json" => Ok(Json(json!({ "object": "list", "data": registros })).into_response()),
        "csv" => {
            // Las columnas nuevas van al final (`upstream` en la etapa 9,
            // `tipo` y `unidades` en la 13): quien lea por cabecera las
            // encuentra y quien lea por posición no pierde ninguna de antes.
            let mut csv = String::from(
                "id,fecha,modelo_pedido,modelo_servido,proveedor,tokens_entrada,tokens_salida,\
tokens_razonamiento,tokens_cache,coste,coste_origen,latencia_ms,motivo_fin,estado,upstream,tipo,unidades\n",
            );
            for r in &registros {
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    campo(&r.id),
                    campo(&r.fecha),
                    campo(&r.modelo_pedido),
                    campo(r.modelo_servido.as_deref().unwrap_or("")),
                    campo(r.proveedor.as_deref().unwrap_or("")),
                    r.tokens_entrada,
                    r.tokens_salida,
                    r.tokens_razonamiento,
                    r.tokens_cache,
                    r.coste.map(|c| format!("{c:.8}")).unwrap_or_default(),
                    campo(&r.coste_origen),
                    r.latencia_ms,
                    campo(r.motivo_fin.as_deref().unwrap_or("")),
                    r.estado,
                    campo(&r.upstream),
                    campo(&r.tipo),
                    r.unidades.map(|u| u.to_string()).unwrap_or_default(),
                ));
            }
            Ok((
                [
                    (CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                    (
                        CONTENT_DISPOSITION,
                        "attachment; filename=\"uso.csv\"".to_string(),
                    ),
                ],
                csv,
            )
                .into_response())
        }
        otro => Err(ErrorApi::nuevo(
            StatusCode::BAD_REQUEST,
            "formato_invalido",
            format!("Formato {otro} desconocido: usa csv o json."),
        )),
    }
}

/// Por qué aplicación se filtra. Con clave de aplicación, siempre la suya: no
/// puede mirar el gasto de otra ni pidiéndolo. Con clave de administración,
/// lo que diga `?app=`, y sin ese parámetro, todo.
fn filtro_de_app(quien: &Identidad, parametros: &HashMap<String, String>) -> Option<String> {
    if !quien.admin {
        return quien.app_id();
    }
    parametros
        .get("app")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// `?operacion=`: el trabajo de negocio que la aplicación mandó en
/// `X-Operacion`. Es la pregunta natural de una aplicación de presupuestos:
/// cuánto costó analizar este presupuesto.
fn filtro_de_operacion(parametros: &HashMap<String, String>) -> Option<String> {
    parametros
        .get("operacion")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// `?upstream=`: solo lo comprado en ese upstream (`openrouter` o `hf`). Un
/// valor desconocido es un error y no "nada", para que una errata no pase por
/// un histórico vacío.
pub fn filtro_de_upstream(
    servicio: &Servicio,
    parametros: &HashMap<String, String>,
) -> Result<Option<String>, ErrorApi> {
    let Some(valor) = parametros
        .get("upstream")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    if let Some(u) = Upstream::desde_nombre(valor) {
        return Ok(Some(u.nombre().to_string()));
    }
    // Una fuente declarativa (etapa 12), también si ya está de baja: su
    // histórico sigue siendo consultable.
    if crate::fuentes::id_valido(valor)
        && servicio
            .uso
            .con(|c| crate::fuentes::una(c, valor))
            .is_some()
    {
        return Ok(Some(valor.to_string()));
    }
    Err(upstream_desconocido(valor))
}

/// `?tipo=`: solo el chat, las transcripciones o las voces. Un valor que no es
/// ninguno de los tres es un error de quien llama, no una lista vacía.
pub fn filtro_de_tipo(parametros: &HashMap<String, String>) -> Result<Option<String>, ErrorApi> {
    let Some(valor) = parametros
        .get("tipo")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    if crate::uso::TIPOS.contains(&valor) {
        return Ok(Some(valor.to_string()));
    }
    Err(ErrorApi::nuevo(
        StatusCode::BAD_REQUEST,
        "tipo_desconocido",
        format!(
            "No hay ningún tipo de uso llamado \"{valor}\"; los que hay son {}.",
            crate::uso::TIPOS.join(", ")
        ),
    ))
}

/// El 400 de un `?upstream=` que no es ninguno de los que hay.
pub fn upstream_desconocido(valor: &str) -> ErrorApi {
    let conocidos: Vec<&str> = Upstream::TODOS.iter().map(|u| u.nombre()).collect();
    ErrorApi::nuevo(
        StatusCode::BAD_REQUEST,
        "upstream_desconocido",
        format!(
            "No hay ningún upstream llamado \"{valor}\"; los que hay son {}.",
            conocidos.join(", ")
        ),
    )
}

/// Un parámetro de fecha, descartando el vacío para que `?desde=` no filtre.
///
/// Las fechas se comparan como texto contra la fecha ISO del registro, así que
/// un `hasta=2026-09-12` a secas dejaría fuera ese mismo día entero: se
/// completa hasta su último segundo, que es lo que espera cualquiera.
fn intervalo(parametros: &HashMap<String, String>, nombre: &str) -> Option<String> {
    let valor = parametros
        .get(nombre)
        .map(String::as_str)
        .filter(|v| !v.is_empty())?;

    Some(if nombre == "hasta" && valor.len() == 10 {
        format!("{valor}T23:59:59Z")
    } else {
        valor.to_string()
    })
}

/// Escapa un campo de CSV: comillas dobladas y todo entrecomillado si hace
/// falta. Los identificadores de modelo llevan barras y puntos, no comas, pero
/// el motivo de fin viene de fuera y no se controla.
fn campo(valor: &str) -> String {
    if valor.contains([',', '"', '\n']) {
        format!("\"{}\"", valor.replace('"', "\"\""))
    } else {
        valor.to_string()
    }
}
