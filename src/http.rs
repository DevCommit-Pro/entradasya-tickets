use crate::{
    AppState, auth,
    error::{ApiError, Result},
    model::*,
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{
        DefaultBodyLimit, Path, Query, Request, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Instant;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/tickets/mine", get(mine))
        .route("/tickets/{id}", get(detail))
        .route("/tickets/{id}/pdf", get(pdf_pending))
        .route("/internal/tickets/issue", post(issue))
        .route("/internal/tickets/by-code/{code}", get(by_code))
        .route("/internal/tickets/by-code/{code}/use", post(use_ticket))
        .route("/internal/tickets/count", get(count))
        .route("/internal/tickets/events/{id}/context", get(context))
        .route("/internal/tickets/events/{id}/usages", get(usages))
        .fallback(|| async { ApiError::missing() })
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(envelope_and_log))
        .with_state(state)
}
async fn envelope_and_log(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "unmatched".into());
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    let status = response.status();
    tracing::info!(%method,route,status=status.as_u16(),elapsed_ms=started.elapsed().as_millis(),"request_completed");
    if !status.is_client_error() && !status.is_server_error() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    parts.headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let bytes = to_bytes(body, 64 * 1024).await.unwrap_or_default();
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        && value["error"]["code"].is_string()
        && value["error"]["message"].is_string()
    {
        return (parts, Json(value)).into_response();
    }
    let code = if status == StatusCode::NOT_FOUND {
        "not_found"
    } else if status.is_server_error() {
        "internal_error"
    } else {
        "invalid_request"
    };
    (
        parts,
        Json(json!({"error":{"code":code,"message":"La solicitud no es válida."}})),
    )
        .into_response()
}
fn body<T>(value: std::result::Result<Json<T>, JsonRejection>) -> Result<T> {
    value.map(|Json(v)| v).map_err(|_| ApiError::request())
}
async fn health(State(state): State<AppState>) -> Result<Json<Value>> {
    drop(state.lock()?);
    Ok(Json(
        json!({"status":"ok","service":"tickets","storage":"memory","time":state.now(),"dependencies":{"events":"not_checked"}}),
    ))
}
async fn mine(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Vec<Ticket>>> {
    let user = auth::required(&headers, &state.config.jwt_secret)?;
    Ok(Json(state.lock()?.mine(&user.sub)))
}
fn owned(state: &AppState, headers: &HeaderMap, id: &str) -> Result<Ticket> {
    let user = auth::required(headers, &state.config.jwt_secret)?;
    let ticket = state.lock()?.by_id(id)?;
    if ticket.user_id != user.sub {
        return Err(ApiError::missing());
    }
    Ok(ticket)
}
async fn detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Ticket>> {
    Ok(Json(owned(&state, &headers, &id)?))
}
async fn pdf_pending(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    owned(&state, &headers, &id)?;
    Err(ApiError::new(
        StatusCode::NOT_IMPLEMENTED,
        "feature_not_implemented",
        "La descarga PDF todavía no está habilitada en esta etapa.",
    ))
}
async fn issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    value: std::result::Result<Json<IssueInput>, JsonRejection>,
) -> Result<impl IntoResponse> {
    auth::internal(&headers, &state.config.internal_key)?;
    let (created, tickets) = state.lock()?.issue(body(value)?, state.now())?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(json!({"tickets":tickets})),
    ))
}
async fn by_code(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Ticket>> {
    auth::internal(&headers, &state.config.internal_key)?;
    Ok(Json(state.lock()?.by_code(&code)?))
}
async fn use_ticket(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
    value: std::result::Result<Json<UseInput>, JsonRejection>,
) -> Result<Json<UseResult>> {
    auth::internal(&headers, &state.config.internal_key)?;
    let input = body(value)?;
    let replay = { state.lock()?.prepare_use(&code, &input)? };
    if let Some(replay) = replay {
        return Ok(Json(replay));
    }
    // No mutex guard crosses this HTTP await; revalidate under lock before consuming.
    let event = state.events.context(&input.event_id).await?;
    if event.status != EventStatus::Published {
        return Err(ApiError::conflict(
            "invalid",
            "El evento no está habilitado para ingresos.",
        ));
    }
    Ok(Json(state.lock()?.use_ticket(&code, input, state.now())?))
}
async fn context(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<EventContext>> {
    auth::internal(&headers, &state.config.internal_key)?;
    if !valid_id(&id) {
        return Err(ApiError::request());
    }
    Ok(Json(state.events.context(&id).await?))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CountQuery {
    event_id: String,
}
async fn count(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: std::result::Result<Query<CountQuery>, QueryRejection>,
) -> Result<Json<Value>> {
    auth::internal(&headers, &state.config.internal_key)?;
    let Query(query) = query.map_err(|_| ApiError::request())?;
    if !valid_id(&query.event_id) {
        return Err(ApiError::request());
    }
    state.events.context(&query.event_id).await?;
    let (issued, used) = state.lock()?.count(&query.event_id);
    Ok(Json(
        json!({"eventId":query.event_id,"issued":issued,"used":used}),
    ))
}
async fn usages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<Usage>>> {
    auth::internal(&headers, &state.config.internal_key)?;
    if !valid_id(&id) {
        return Err(ApiError::request());
    }
    state.events.context(&id).await?;
    Ok(Json(state.lock()?.usages(&id)))
}
