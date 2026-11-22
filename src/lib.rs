pub mod auth;
pub mod error;
pub mod events_client;
mod http;
pub mod model;
pub mod store;

use chrono::{DateTime, Utc};
use error::{ApiError, Result};
use events_client::{EventsLookup, HttpEvents};
pub use http::router;
use std::{
    env,
    sync::{Arc, Mutex, MutexGuard},
};
use store::Store;
#[derive(Clone)]
pub struct Config {
    pub port: u16,
    pub jwt_secret: String,
    pub internal_key: String,
    pub events_url: String,
    pub http_timeout_ms: u64,
}
impl Config {
    pub fn from_env() -> std::result::Result<Self, String> {
        let config = Self {
            port: env::var("PORT")
                .unwrap_or_else(|_| "4005".into())
                .parse()
                .map_err(|_| "PORT no válido.")?,
            jwt_secret: env::var("JWT_SECRET").map_err(|_| "Falta JWT_SECRET.")?,
            internal_key: env::var("INTERNAL_API_KEY").map_err(|_| "Falta INTERNAL_API_KEY.")?,
            events_url: env::var("EVENTS_URL").map_err(|_| "Falta EVENTS_URL.")?,
            http_timeout_ms: env::var("HTTP_TIMEOUT_MS")
                .unwrap_or_else(|_| "2000".into())
                .parse()
                .map_err(|_| "HTTP_TIMEOUT_MS no válido.")?,
        };
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> std::result::Result<reqwest::Url, String> {
        if self.port == 0
            || self.jwt_secret.len() < 32
            || self.internal_key.len() < 32
            || !(1..=5000).contains(&self.http_timeout_ms)
        {
            return Err("Puerto, timeout o secretos no válidos.".into());
        }
        let url = reqwest::Url::parse(&self.events_url).map_err(|_| "EVENTS_URL no válido.")?;
        if !["http", "https"].contains(&url.scheme())
            || url.host_str().is_none()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(
                "EVENTS_URL debe ser un origen HTTP sin credenciales, rutas ni query.".into(),
            );
        }
        Ok(url)
    }
}
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub store: Arc<Mutex<Store>>,
    pub events: Arc<dyn EventsLookup>,
    clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}
impl AppState {
    pub fn new(config: Config) -> std::result::Result<Self, String> {
        let url = config.validate()?;
        let events = HttpEvents::new(url, config.internal_key.clone(), config.http_timeout_ms)?;
        Ok(Self::with_lookup(
            config,
            Store::default(),
            Arc::new(events),
        ))
    }
    pub fn with_lookup(config: Config, store: Store, events: Arc<dyn EventsLookup>) -> Self {
        Self {
            config: Arc::new(config),
            store: Arc::new(Mutex::new(store)),
            events,
            clock: Arc::new(Utc::now),
        }
    }
    pub fn with_clock(mut self, clock: impl Fn() -> DateTime<Utc> + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }
    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }
    pub fn lock(&self) -> Result<MutexGuard<'_, Store>> {
        self.store.lock().map_err(|_| ApiError::unavailable())
    }
}
