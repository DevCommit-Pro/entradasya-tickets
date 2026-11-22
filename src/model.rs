use crate::error::{ApiError, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TicketStatus {
    Valid,
    Used,
    Cancelled,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    pub id: String,
    pub code: String,
    pub order_id: String,
    pub user_id: String,
    pub event_id: String,
    pub event_name: String,
    pub event_date: DateTime<Utc>,
    pub venue: String,
    pub city: String,
    pub sector_name: String,
    pub holder_name: String,
    pub status: TicketStatus,
    pub used_at: Option<DateTime<Utc>>,
    pub issued_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueInput {
    pub order_id: String,
    pub user_id: String,
    pub holder_name: String,
    pub event_id: String,
    pub event_name: String,
    pub event_date: DateTime<Utc>,
    pub venue: String,
    pub city: String,
    pub sector_name: String,
    pub quantity: u32,
}
impl IssueInput {
    pub fn validate(&self) -> Result<()> {
        if !(1..=6).contains(&self.quantity)
            || [&self.order_id, &self.user_id, &self.event_id]
                .into_iter()
                .any(|value| !valid_id(value))
            || [
                &self.holder_name,
                &self.event_name,
                &self.venue,
                &self.city,
                &self.sector_name,
            ]
            .into_iter()
            .any(|value| value.trim().is_empty() || value.len() > 1024)
        {
            return Err(ApiError::request());
        }
        Ok(())
    }
}
pub fn valid_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128
}
pub fn normalized_code(code: &str) -> String {
    code.trim().to_ascii_uppercase()
}
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UseInput {
    pub event_id: String,
    pub scan_id: String,
    pub doorman_id: String,
    pub doorman_name: String,
}
impl UseInput {
    pub fn validate(&self) -> Result<()> {
        if [&self.event_id, &self.scan_id, &self.doorman_id]
            .into_iter()
            .any(|value| !valid_id(value))
            || self.doorman_name.trim().is_empty()
            || self.doorman_name.len() > 320
        {
            return Err(ApiError::request());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub scan_id: String,
    pub ticket_id: String,
    pub code: String,
    pub event_id: String,
    pub used_at: DateTime<Utc>,
    pub doorman_id: String,
    pub doorman_name: String,
    pub holder_name: String,
    pub sector_name: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct UseResult {
    pub ticket: Ticket,
    pub usage: Usage,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EventStatus {
    Draft,
    Published,
    Cancelled,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventContext {
    pub event_id: String,
    pub organizer_id: String,
    pub status: EventStatus,
}
