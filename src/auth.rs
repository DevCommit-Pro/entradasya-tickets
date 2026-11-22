use crate::error::{ApiError, Result};
use axum::http::HeaderMap;
use chrono::Utc;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub name: String,
    pub email: String,
    pub role: String,
    pub exp: i64,
    pub iat: i64,
}
pub fn optional(headers: &HeaderMap, secret: &str) -> Result<Option<Claims>> {
    if !headers.contains_key("authorization") {
        return Ok(None);
    }
    if headers.get_all("authorization").iter().count() != 1 {
        return Err(ApiError::unauthorized());
    }
    let header = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    let mut words = header.split_whitespace();
    let scheme = words.next().ok_or_else(ApiError::unauthorized)?;
    let token = words.next().ok_or_else(ApiError::unauthorized)?;
    if !scheme.eq_ignore_ascii_case("bearer") || words.next().is_some() {
        return Err(ApiError::unauthorized());
    }
    let mut validation = Validation::new(Algorithm::HS256);
    validation.leeway = 0;
    validation.validate_nbf = true;
    let claims = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()).map_err(|_| ApiError::unauthorized())?,
        &validation,
    )
    .map_err(|_| ApiError::unauthorized())?
    .claims;
    let now = Utc::now().timestamp();
    if claims.sub.trim().is_empty()
        || claims.name.trim().is_empty()
        || claims.email.trim().is_empty()
        || !["customer", "organizer", "doorman"].contains(&claims.role.as_str())
        || claims.iat > now
        || claims.iat < 0
        || claims.exp <= now
        || claims.exp <= claims.iat
    {
        return Err(ApiError::unauthorized());
    }
    Ok(Some(claims))
}
pub fn required(headers: &HeaderMap, secret: &str) -> Result<Claims> {
    optional(headers, secret)?.ok_or_else(ApiError::unauthorized)
}
pub fn internal(headers: &HeaderMap, key: &str) -> Result<()> {
    if headers.get_all("x-internal-key").iter().count() != 1 {
        return Err(ApiError::unauthorized());
    }
    let supplied = headers
        .get("x-internal-key")
        .and_then(|h| h.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    // No public user JWT authorizes internal mutations.
    if supplied != key {
        return Err(ApiError::unauthorized());
    }
    Ok(())
}
