use laravel::config::Section;
use laravel::container::Inject;
use laravel::http::{IntoResponse, Json, Next, Request, Response, StatusCode, middleware};
use laravel::routing::Params;
use serde::de::DeserializeOwned;
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::http::page::heading;
use crate::uptime::page_url;
use crate::{Incident, Maintenance, NewIncident, NewMaintenance, NewUpdate, Uptime, UptimeConfig};

/// `GET {UPTIME_PATH}.json`, or `/status.json` when the page is at `/`: the overall status, a
/// summary per component with its uptimes, the open and recent incidents, and the maintenance
/// windows that are running or coming.
///
/// ```json
/// {
///   "page": { "title": "Acme status", "url": "https://acme.test/status", "updated_at": "2026-12-09T10:00:00Z" },
///   "status": { "indicator": "operational", "description": "All systems operational" },
///   "components": [
///     {
///       "slug": "api", "name": "API", "description": null, "group": "Platform",
///       "status": "operational", "checked_at": "2026-12-09T09:59:30Z", "latency_ms": 84,
///       "uptime": { "24h": 100.0, "7d": 99.98, "30d": 99.95, "90d": 99.97 }
///     }
///   ],
///   "incidents": [],
///   "maintenances": []
/// }
/// ```
pub async fn summary(
    uptime: Inject<Uptime>,
    config: Section<UptimeConfig>,
) -> laravel::Result<Response> {
    let summary = uptime.summary().await?;
    let body = json!({
        "page": {
            "title": config.title(&laravel::config().app.name),
            "url": page_url(&config),
            "updated_at": summary.generated_at,
        },
        "status": {
            "indicator": summary.status,
            "description": heading(summary.status),
        },
        "components": summary.components,
        "incidents": summary.incidents,
        "maintenances": summary.maintenances,
    });
    Ok(Json(body)
        .with_header("cache-control", "public, max-age=30")
        .into_response())
}

/// Lets a request through when it carries `UPTIME_API_TOKEN` as its bearer token.
#[middleware]
pub async fn authorize(
    config: Section<UptimeConfig>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let expected = config.api_token.as_deref().unwrap_or_default();
    let given = request.bearer_token().unwrap_or_default();
    if expected.is_empty() || !bool::from(given.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(laravel::abort_with(
            401,
            "The uptime API needs `UPTIME_API_TOKEN` as a bearer token.",
        ));
    }
    Ok(next.run(request).await)
}

/// `POST {UPTIME_PATH}/api/incidents`: open an incident, as [`NewIncident`] describes it, as in
/// `{"title": "Payments are slow", "impact": "degraded_performance", "components": ["payments"],
/// "message": "We're looking into it."}`.
pub async fn open_incident(
    uptime: Inject<Uptime>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Incident>)> {
    let incident: NewIncident = body(&request)?;
    Ok((
        StatusCode::CREATED,
        Json(uptime.open_incident(incident).await?),
    ))
}

/// `POST {UPTIME_PATH}/api/incidents/{incident}/updates`: post an update, as [`NewUpdate`]
/// describes it, as in `{"status": "resolved", "message": "Payments are fast again."}`.
pub async fn update_incident(
    uptime: Inject<Uptime>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Json<Incident>> {
    let update: NewUpdate = body(&request)?;
    Ok(Json(uptime.update_incident(id, update).await?))
}

/// `POST {UPTIME_PATH}/api/maintenances`: schedule a maintenance window, as [`NewMaintenance`]
/// describes it, as in `{"title": "Database upgrade", "components": ["api"], "starts_at":
/// "2026-12-10T02:00:00Z", "ends_at": "2026-12-10T03:00:00Z"}`.
pub async fn schedule_maintenance(
    uptime: Inject<Uptime>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Maintenance>)> {
    let maintenance: NewMaintenance = body(&request)?;
    Ok((
        StatusCode::CREATED,
        Json(uptime.schedule_maintenance(maintenance).await?),
    ))
}

/// The request's JSON body as `T`: a `400` when there's none, a `422` when it doesn't fit.
fn body<T: DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let content = request
        .content()
        .filter(|content| !content.is_empty())
        .ok_or_else(|| laravel::abort_with(400, "The request needs a JSON body."))?;
    serde_json::from_slice(content)
        .map_err(|error| laravel::abort_with(422, format!("The JSON body is invalid: {error}")))
}

/// `DELETE {UPTIME_PATH}/api/maintenances/{maintenance}`: cancel a maintenance window.
pub async fn cancel_maintenance(
    uptime: Inject<Uptime>,
    Params(id): Params<i64>,
) -> laravel::Result<StatusCode> {
    uptime.cancel_maintenance(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
