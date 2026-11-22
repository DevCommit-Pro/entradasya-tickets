use crate::{
    error::{ApiError, Result},
    model::*,
};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use uuid::Uuid;
struct Issuance {
    input: IssueInput,
    ids: Vec<String>,
}
#[derive(Default)]
pub struct Store {
    tickets: HashMap<String, Ticket>,
    codes: HashMap<String, String>,
    orders: HashMap<String, Issuance>,
    uses: HashMap<String, Usage>,
}
impl Store {
    pub fn by_id(&self, id: &str) -> Result<Ticket> {
        self.tickets.get(id).cloned().ok_or_else(ApiError::missing)
    }
    pub fn by_code(&self, code: &str) -> Result<Ticket> {
        let code = normalized_code(code);
        let id = self.codes.get(&code).ok_or_else(ApiError::missing)?;
        self.by_id(id)
    }
    pub fn mine(&self, user: &str) -> Vec<Ticket> {
        let mut items: Vec<_> = self
            .tickets
            .values()
            .filter(|t| t.user_id == user)
            .cloned()
            .collect();
        items.sort_by(|a, b| a.event_date.cmp(&b.event_date).then(a.id.cmp(&b.id)));
        items
    }
    fn fresh_code(&self) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        loop {
            let id = Uuid::new_v4();
            let bytes = id.as_bytes();
            // Skip UUID version/variant bytes so all selected bits are random.
            let chars: Vec<char> = [0usize, 1, 2, 3, 4, 5, 10, 11]
                .into_iter()
                .map(|i| ALPHABET[usize::from(bytes[i]) % ALPHABET.len()] as char)
                .collect();
            let code = format!(
                "EY-{}-{}",
                chars[..4].iter().collect::<String>(),
                chars[4..].iter().collect::<String>()
            );
            if !self.codes.contains_key(&code) {
                return code;
            }
        }
    }
    pub fn issue(&mut self, input: IssueInput, now: DateTime<Utc>) -> Result<(bool, Vec<Ticket>)> {
        input.validate()?;
        if let Some(existing) = self.orders.get(&input.order_id) {
            if existing.input != input {
                return Err(ApiError::conflict(
                    "idempotency_conflict",
                    "La orden ya emitió entradas con otros datos.",
                ));
            }
            return Ok((
                false,
                existing
                    .ids
                    .iter()
                    .map(|id| self.by_id(id))
                    .collect::<Result<Vec<_>>>()?,
            ));
        }
        let mut tickets = Vec::new();
        for _ in 0..input.quantity {
            let mut id = Uuid::new_v4().to_string();
            while self.tickets.contains_key(&id) {
                id = Uuid::new_v4().to_string();
            }
            let ticket = Ticket {
                id: id.clone(),
                code: self.fresh_code(),
                order_id: input.order_id.clone(),
                user_id: input.user_id.clone(),
                event_id: input.event_id.clone(),
                event_name: input.event_name.clone(),
                event_date: input.event_date,
                venue: input.venue.clone(),
                city: input.city.clone(),
                sector_name: input.sector_name.clone(),
                holder_name: input.holder_name.clone(),
                status: TicketStatus::Valid,
                used_at: None,
                issued_at: now,
            };
            self.codes.insert(ticket.code.clone(), id.clone());
            self.tickets.insert(id, ticket.clone());
            tickets.push(ticket);
        }
        self.orders.insert(
            input.order_id.clone(),
            Issuance {
                input,
                ids: tickets.iter().map(|t| t.id.clone()).collect(),
            },
        );
        Ok((true, tickets))
    }
    // Returns known result for an identical retry, otherwise validates eligibility without mutating.
    pub fn prepare_use(&self, code: &str, input: &UseInput) -> Result<Option<UseResult>> {
        input.validate()?;
        let code = normalized_code(code);
        if let Some(usage) = self.uses.get(&input.scan_id) {
            if usage.code != code
                || usage.event_id != input.event_id
                || usage.doorman_id != input.doorman_id
                || usage.doorman_name != input.doorman_name
            {
                return Err(ApiError::conflict(
                    "idempotency_conflict",
                    "El intento de ingreso ya corresponde a otros datos.",
                ));
            }
            return Ok(Some(UseResult {
                ticket: self.by_id(&usage.ticket_id)?,
                usage: usage.clone(),
            }));
        }
        let ticket = self.by_code(&code)?;
        if ticket.status == TicketStatus::Cancelled {
            return Err(ApiError::conflict("invalid", "La entrada está anulada."));
        }
        if ticket.event_id != input.event_id {
            return Err(ApiError::conflict(
                "wrong_event",
                "La entrada pertenece a otro evento.",
            ));
        }
        if ticket.status == TicketStatus::Used {
            return Err(ApiError::already_used(
                ticket.used_at.ok_or_else(ApiError::unavailable)?,
            ));
        }
        Ok(None)
    }
    pub fn use_ticket(
        &mut self,
        code: &str,
        input: UseInput,
        now: DateTime<Utc>,
    ) -> Result<UseResult> {
        if let Some(result) = self.prepare_use(code, &input)? {
            return Ok(result);
        }
        let id = self.by_code(code)?.id;
        let ticket = self.tickets.get_mut(&id).ok_or_else(ApiError::missing)?;
        let usage = Usage {
            scan_id: input.scan_id.clone(),
            ticket_id: id,
            code: ticket.code.clone(),
            event_id: ticket.event_id.clone(),
            used_at: now,
            doorman_id: input.doorman_id,
            doorman_name: input.doorman_name,
            holder_name: ticket.holder_name.clone(),
            sector_name: ticket.sector_name.clone(),
        };
        ticket.status = TicketStatus::Used;
        ticket.used_at = Some(now);
        let result = UseResult {
            ticket: ticket.clone(),
            usage: usage.clone(),
        };
        self.uses.insert(input.scan_id, usage);
        Ok(result)
    }
    pub fn count(&self, event: &str) -> (usize, usize) {
        let tickets: Vec<_> = self
            .tickets
            .values()
            .filter(|t| t.event_id == event && t.status != TicketStatus::Cancelled)
            .collect();
        let used = tickets
            .iter()
            .filter(|t| t.status == TicketStatus::Used)
            .count();
        (tickets.len(), used)
    }
    pub fn usages(&self, event: &str) -> Vec<Usage> {
        let mut usages: Vec<_> = self
            .uses
            .values()
            .filter(|u| u.event_id == event)
            .cloned()
            .collect();
        usages.sort_by(|a, b| b.used_at.cmp(&a.used_at).then(a.scan_id.cmp(&b.scan_id)));
        usages
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_ticket_cannot_be_consumed() {
        let input:IssueInput=serde_json::from_value(serde_json::json!({"orderId":"o","userId":"u","holderName":"Ana","eventId":"e","eventName":"Demo","eventDate":"2030-01-01T20:00:00Z","venue":"Teatro","city":"La Paz","sectorName":"General","quantity":1})).unwrap();
        let mut store = Store::default();
        let (_, tickets) = store.issue(input, Utc::now()).unwrap();
        let ticket = &tickets[0];
        store.tickets.get_mut(&ticket.id).unwrap().status = TicketStatus::Cancelled;
        let result = store.use_ticket(
            &ticket.code,
            UseInput {
                event_id: "e".into(),
                scan_id: "scan".into(),
                doorman_id: "door".into(),
                doorman_name: "Portero".into(),
            },
            Utc::now(),
        );
        assert_eq!(result.unwrap_err().code, "invalid");
        assert_eq!(store.count("e"), (0, 0));
    }
}
