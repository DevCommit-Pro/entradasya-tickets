use crate::{
    error::{ApiError, Result},
    model::{EventContext, EventStatus},
};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::{future::Future, pin::Pin, time::Duration};
pub type Lookup<'a> = Pin<Box<dyn Future<Output = Result<EventContext>> + Send + 'a>>;
pub trait EventsLookup: Send + Sync {
    fn context<'a>(&'a self, event_id: &'a str) -> Lookup<'a>;
}
pub struct HttpEvents {
    client: Client,
    base: Url,
    key: String,
}
impl HttpEvents {
    pub fn new(base: Url, key: String, timeout_ms: u64) -> std::result::Result<Self, String> {
        let client = Client::builder()
            .timeout(Duration::from_millis(timeout_ms))
            .connect_timeout(Duration::from_millis(timeout_ms))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "No se pudo configurar el cliente HTTP.")?;
        Ok(Self { client, base, key })
    }
    fn request_url(&self, event_id: &str) -> Result<Url> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| ApiError::unavailable())?
            .clear()
            .push("internal")
            .push("events")
            .push(event_id);
        Ok(url)
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireContext {
    id: String,
    organizer_id: String,
    status: EventStatus,
}
impl EventsLookup for HttpEvents {
    fn context<'a>(&'a self, event_id: &'a str) -> Lookup<'a> {
        Box::pin(async move {
            let url = self.request_url(event_id)?;
            let mut response = self
                .client
                .get(url)
                .header("X-Internal-Key", &self.key)
                .send()
                .await
                .map_err(|_| ApiError::unavailable())?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                return Err(ApiError::missing());
            }
            if response.status() != reqwest::StatusCode::OK {
                return Err(ApiError::unavailable());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| ApiError::unavailable())?
            {
                if bytes.len() + chunk.len() > 5 * 1024 * 1024 {
                    return Err(ApiError::unavailable());
                }
                bytes.extend_from_slice(&chunk);
            }
            parse_context(event_id, &bytes)
        })
    }
}

fn parse_context(event_id: &str, bytes: &[u8]) -> Result<EventContext> {
    let context: WireContext =
        serde_json::from_slice(bytes).map_err(|_| ApiError::unavailable())?;
    if context.id != event_id || context.organizer_id.trim().is_empty() {
        return Err(ApiError::unavailable());
    }
    Ok(EventContext {
        event_id: context.id,
        organizer_id: context.organizer_id,
        status: context.status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_encoded_event_path_without_query_injection() {
        let client = HttpEvents::new(
            Url::parse("http://localhost:4002").unwrap(),
            "test-only-key".into(),
            2000,
        )
        .unwrap();
        let url = client.request_url("e /?fragment#").unwrap();
        assert_eq!(url.host_str(), Some("localhost"));
        assert!(
            url.path()
                .starts_with("/internal/events/e%20%2F%3Ffragment%23")
        );
        assert!(url.query().is_none());
        assert!(url.fragment().is_none());
    }
    #[test]
    fn parses_events_wire_format_and_rejects_wrong_resource_or_invalid_shape() {
        let valid =
            br#"{"id":"e-demo","organizerId":"u-org-1","status":"published","imageUrl":null}"#;
        let context = parse_context("e-demo", valid).unwrap();
        assert_eq!(context.event_id, "e-demo");
        assert_eq!(context.status, EventStatus::Published);
        assert_eq!(
            parse_context("e-other", valid).unwrap_err().code,
            "service_unavailable"
        );
        for invalid in [
            br#"{}"#.as_slice(),
            br#"{"id":"e-demo","organizerId":"","status":"published"}"#,
            br#"{"id":"e-demo","organizerId":"u-org-1","status":"unknown"}"#,
        ] {
            assert!(parse_context("e-demo", invalid).is_err());
        }
    }
}
