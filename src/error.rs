use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde_json::json;
#[derive(Clone, Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: &'static str,
    pub used_at: Option<DateTime<Utc>>,
}
impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: &'static str) -> Self {
        Self {
            status,
            code,
            message,
            used_at: None,
        }
    }
    pub fn request() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Revisa los datos de la solicitud.",
        )
    }
    pub fn missing() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "No encontramos el recurso.",
        )
    }
    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "El acceso requiere credenciales válidas.",
        )
    }
    pub fn conflict(code: &'static str, message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }
    pub fn unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "No pudimos consultar el evento. Intenta de nuevo.",
        )
    }
    pub fn already_used(at: DateTime<Utc>) -> Self {
        let mut error = Self::conflict("already_used", "La entrada ya fue utilizada.");
        error.used_at = Some(at);
        error
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({"error":{"code":self.code,"message":self.message}});
        if let Some(at) = self.used_at {
            body["usedAt"] = json!(at);
        }
        (self.status, Json(body)).into_response()
    }
}
pub type Result<T> = std::result::Result<T, ApiError>;
