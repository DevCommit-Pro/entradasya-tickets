use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tickets::{
    AppState, Config,
    error::ApiError,
    events_client::{EventsLookup, Lookup},
    model::{EventContext, EventStatus},
    router,
    store::Store,
};
use tower::ServiceExt;
const SECRET: &str = "test-only-shared-jwt-secret-at-least-32-bytes";
const KEY: &str = "test-only-internal-api-key-at-least-32-bytes";
fn now() -> DateTime<Utc> {
    "2030-01-01T12:00:00Z".parse().unwrap()
}
fn issue_input(id: &str, quantity: u32) -> Value {
    json!({"orderId":id,"userId":"u-cli-1","holderName":"Camila Rojas","eventId":"e-demo","eventName":"Demo","eventDate":"2030-01-02T20:00:00-04:00","venue":"Teatro","city":"La Paz","sectorName":"General","quantity":quantity})
}
fn use_input(scan: &str) -> Value {
    json!({"eventId":"e-demo","scanId":scan,"doormanId":"u-door-1","doormanName":"Diego Mamani"})
}
struct FakeEvents {
    contexts: Mutex<HashMap<String, EventContext>>,
    fail: AtomicBool,
    calls: AtomicUsize,
    probe: Mutex<Option<Weak<Mutex<Store>>>>,
}
impl FakeEvents {
    fn new() -> Self {
        let mut contexts = HashMap::new();
        for id in ["e-demo", "e-empty", "e-other"] {
            contexts.insert(
                id.to_owned(),
                EventContext {
                    event_id: id.into(),
                    organizer_id: "u-org-1".into(),
                    status: EventStatus::Published,
                },
            );
        }
        Self {
            contexts: Mutex::new(contexts),
            fail: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
            probe: Mutex::new(None),
        }
    }
}
impl EventsLookup for FakeEvents {
    fn context<'a>(&'a self, id: &'a str) -> Lookup<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
            if self.fail.load(Ordering::SeqCst) {
                return Err(ApiError::unavailable());
            }
            {
                if let Some(store) = self.probe.lock().unwrap().as_ref().and_then(Weak::upgrade) {
                    let _guard = store.try_lock().expect("mutex held across dependency call");
                }
            }
            self.contexts
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .ok_or_else(ApiError::missing)
        })
    }
}
fn fixture() -> (AppState, Router, Arc<FakeEvents>) {
    let config = Config {
        port: 4005,
        jwt_secret: SECRET.into(),
        internal_key: KEY.into(),
        events_url: "http://127.0.0.1:4002".into(),
        http_timeout_ms: 2000,
    };
    config.validate().unwrap();
    let fake = Arc::new(FakeEvents::new());
    let state = AppState::with_lookup(config, Store::default(), fake.clone()).with_clock(now);
    (state.clone(), router(state), fake)
}
fn token(who: &str) -> String {
    let (id, role) = match who {
        "owner" => ("u-cli-1", "customer"),
        "other" => ("u-cli-2", "customer"),
        "organizer" => ("u-org-1", "organizer"),
        _ => ("u-door-1", "doorman"),
    };
    let time = Utc::now().timestamp();
    encode(&Header::new(Algorithm::HS256),&json!({"sub":id,"role":role,"name":"Demo","email":"demo@example.com","iat":time,"exp":time+3600}),&EncodingKey::from_secret(SECRET.as_bytes()).unwrap()).unwrap()
}
fn request(method: &str, path: &str, who: &str, body: Option<Value>) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if who == "internal" {
        req = req.header("X-Internal-Key", KEY);
    } else if who != "public" {
        req = req.header("authorization", format!("Bearer {}", token(who)));
    }
    req.body(
        body.map(|b| Body::from(b.to_string()))
            .unwrap_or_else(Body::empty),
    )
    .unwrap()
}
async fn execute(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let result = app.clone().oneshot(req).await.unwrap();
    let status = result.status();
    let bytes = to_bytes(result.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    who: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    execute(app, request(method, path, who, body)).await
}
async fn issue(app: &Router, id: &str, quantity: u32) -> Value {
    let (status, result) = call(
        app,
        "POST",
        "/internal/tickets/issue",
        "internal",
        Some(issue_input(id, quantity)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    result["tickets"].clone()
}
async fn consume(app: &Router, code: &str, scan: &str) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        &format!("/internal/tickets/by-code/{code}/use"),
        "internal",
        Some(use_input(scan)),
    )
    .await
}

#[tokio::test]
async fn issue_one_ticket_per_unit_with_unique_codes_and_exact_fields() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-1", 6).await;
    assert_eq!(tickets.as_array().unwrap().len(), 6);
    let mut codes = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    for ticket in tickets.as_array().unwrap() {
        let code = ticket["code"].as_str().unwrap();
        assert_eq!(code.len(), 12);
        assert!(code.starts_with("EY-"));
        assert_eq!(&code[7..8], "-");
        assert!(
            code[3..7]
                .chars()
                .chain(code[8..].chars())
                .all(|c| "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(c))
        );
        codes.insert(code);
        ids.insert(ticket["id"].as_str().unwrap());
        assert_eq!(ticket["status"], "valid");
        assert!(ticket["usedAt"].is_null());
        assert_eq!(ticket["userId"], "u-cli-1");
        assert_eq!(ticket["eventDate"], "2030-01-03T00:00:00Z");
        assert_eq!(ticket["issuedAt"], "2030-01-01T12:00:00Z");
    }
    assert_eq!(codes.len(), 6);
    assert_eq!(ids.len(), 6);
}
#[tokio::test]
async fn issue_replay_uses_same_ids_and_conflicting_payload_is_rejected() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-same", 2).await;
    let (status, result) = call(
        &app,
        "POST",
        "/internal/tickets/issue",
        "internal",
        Some(issue_input("o-same", 2)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["tickets"], tickets);
    for field in ["userId", "eventId", "holderName", "sectorName"] {
        let mut changed = issue_input("o-same", 2);
        changed[field] = json!("changed");
        assert_eq!(
            call(
                &app,
                "POST",
                "/internal/tickets/issue",
                "internal",
                Some(changed)
            )
            .await
            .1["error"]["code"],
            "idempotency_conflict"
        );
    }
    assert_eq!(
        call(
            &app,
            "POST",
            "/internal/tickets/issue",
            "internal",
            Some(issue_input("o-same", 3))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "owner", None)
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_issue_same_order_does_not_duplicate() {
    let (_, app, _) = fixture();
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let app = app.clone();
        tasks.push(tokio::spawn(async move {
            call(
                &app,
                "POST",
                "/internal/tickets/issue",
                "internal",
                Some(issue_input("o-race", 3)),
            )
            .await
        }));
    }
    let mut created = 0;
    for task in tasks {
        let (status, body) = task.await.unwrap();
        assert!([StatusCode::OK, StatusCode::CREATED].contains(&status));
        assert_eq!(body["tickets"].as_array().unwrap().len(), 3);
        if status == StatusCode::CREATED {
            created += 1;
        }
    }
    assert_eq!(created, 1);
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "owner", None)
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        3
    );
}
#[tokio::test]
async fn no_fake_paid_tickets_seeded_and_health_is_local_only() {
    let (_, app, fake) = fixture();
    let (status, body) = call(&app, "GET", "/health", "public", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["storage"], "memory");
    assert_eq!(body["dependencies"]["events"], "not_checked");
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "owner", None).await.1,
        json!([])
    );
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn private_list_and_details_require_jwt_and_correct_owner() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-owner", 1).await;
    let id = tickets[0]["id"].as_str().unwrap();
    let path = format!("/tickets/{id}");
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "public", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", &path, "public", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", &path, "other", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "GET", &path, "organizer", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "GET", &path, "owner", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "other", None).await.1,
        json!([])
    );
}
#[tokio::test]
async fn tickets_sorted_by_event_date_and_include_used_entries() {
    let (_, app, _) = fixture();
    let late = issue(&app, "o-late", 1).await;
    let mut early = issue_input("o-early", 1);
    early["eventDate"] = json!("2029-01-01T20:00:00Z");
    assert_eq!(
        call(
            &app,
            "POST",
            "/internal/tickets/issue",
            "internal",
            Some(early)
        )
        .await
        .0,
        StatusCode::CREATED
    );
    consume(&app, late[0]["code"].as_str().unwrap(), "scan-1").await;
    let (_, items) = call(&app, "GET", "/tickets/mine", "owner", None).await;
    assert_eq!(items[0]["orderId"], "o-early");
    assert_eq!(items[1]["status"], "used");
}
#[tokio::test]
async fn internal_routes_not_accessible_with_public_jwt() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-key", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    for who in ["public", "owner", "organizer", "doorman"] {
        assert_eq!(
            call(
                &app,
                "POST",
                "/internal/tickets/issue",
                who,
                Some(issue_input("o-2", 1))
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(
                &app,
                "GET",
                &format!("/internal/tickets/by-code/{code}"),
                who,
                None
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("/internal/tickets/by-code/{code}/use"),
                who,
                Some(use_input("s"))
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(
                &app,
                "GET",
                "/internal/tickets/events/e-demo/context",
                who,
                None
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }
}
#[tokio::test]
async fn validates_quantity_snapshot_fields_and_malformed_json() {
    let (_, app, _) = fixture();
    for field in [
        "orderId",
        "userId",
        "holderName",
        "eventId",
        "eventName",
        "venue",
        "city",
        "sectorName",
    ] {
        let mut value = issue_input("o", 1);
        value[field] = json!(" ");
        assert_eq!(
            call(
                &app,
                "POST",
                "/internal/tickets/issue",
                "internal",
                Some(value)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    for q in [json!(0), json!(7), json!(-1), json!(1.5)] {
        let mut value = issue_input("o", 1);
        value["quantity"] = q;
        assert_eq!(
            call(
                &app,
                "POST",
                "/internal/tickets/issue",
                "internal",
                Some(value)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let mut value = issue_input("o", 1);
    value["eventDate"] = json!("2030-01-01T20:00:00");
    assert_eq!(
        call(
            &app,
            "POST",
            "/internal/tickets/issue",
            "internal",
            Some(value)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut req = request("POST", "/internal/tickets/issue", "internal", None);
    *req.body_mut() = Body::from("{");
    assert_eq!(
        execute(&app, req).await.1["error"]["code"],
        "invalid_request"
    );
    assert_eq!(
        call(&app, "GET", "/tickets/mine", "owner", None).await.1,
        json!([])
    );
}
#[tokio::test]
async fn first_use_retry_and_second_scan_preserve_first_entry_time() {
    let (_, app, fake) = fixture();
    let tickets = issue(&app, "o-use", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    let (status, first) = consume(&app, code, "scan-1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["ticket"]["status"], "used");
    assert_eq!(first["usage"]["usedAt"], "2030-01-01T12:00:00Z");
    assert_eq!(first["usage"]["doormanId"], "u-door-1");
    // Recovery of the same consumed attempt does not depend on events remaining online.
    fake.fail.store(true, Ordering::SeqCst);
    let (status, replay) = consume(&app, code, "scan-1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, first);
    let (status, second) = consume(&app, code, "scan-2").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(second["error"]["code"], "already_used");
    assert_eq!(second["usedAt"], first["usage"]["usedAt"]);
    fake.fail.store(false, Ordering::SeqCst);
    let (_, stats) = call(
        &app,
        "GET",
        "/internal/tickets/count?eventId=e-demo",
        "internal",
        None,
    )
    .await;
    assert_eq!(stats["issued"], 1);
    assert_eq!(stats["used"], 1);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_scans_allow_one_consumption() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-race-use", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    let mut tasks = Vec::new();
    for i in 0..30 {
        let app = app.clone();
        let code = code.to_owned();
        tasks.push(tokio::spawn(async move {
            consume(&app, &code, &format!("scan-{i}")).await
        }));
    }
    let mut allowed = 0;
    for task in tasks {
        let (status, body) = task.await.unwrap();
        if status == StatusCode::OK {
            allowed += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["error"]["code"], "already_used");
        }
    }
    assert_eq!(allowed, 1);
    let (_, uses) = call(
        &app,
        "GET",
        "/internal/tickets/events/e-demo/usages",
        "internal",
        None,
    )
    .await;
    assert_eq!(uses.as_array().unwrap().len(), 1);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_scan_retries_do_not_create_multiple_usages() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-same-scan", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let app = app.clone();
        let code = code.to_owned();
        tasks.push(tokio::spawn(async move {
            consume(&app, &code, "same-scan").await
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap().0, StatusCode::OK);
    }
    assert_eq!(
        call(
            &app,
            "GET",
            "/internal/tickets/events/e-demo/usages",
            "internal",
            None
        )
        .await
        .1
        .as_array()
        .unwrap()
        .len(),
        1
    );
}
#[tokio::test]
async fn scan_id_cannot_be_reused_for_other_ticket_or_porter() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-scan", 2).await;
    let first = tickets[0]["code"].as_str().unwrap();
    let second = tickets[1]["code"].as_str().unwrap();
    consume(&app, first, "scan-id").await;
    assert_eq!(
        consume(&app, second, "scan-id").await.1["error"]["code"],
        "idempotency_conflict"
    );
    let mut value = use_input("scan-id");
    value["doormanId"] = json!("other-porter");
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/internal/tickets/by-code/{first}/use"),
            "internal",
            Some(value)
        )
        .await
        .1["error"]["code"],
        "idempotency_conflict"
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/internal/tickets/by-code/{second}"),
            "internal",
            None
        )
        .await
        .1["status"],
        "valid"
    );
}
#[tokio::test]
async fn wrong_event_and_invalid_code_do_not_consume() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-event", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    let mut value = use_input("wrong");
    value["eventId"] = json!("e-other");
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/internal/tickets/by-code/{code}/use"),
            "internal",
            Some(value)
        )
        .await
        .1["error"]["code"],
        "wrong_event"
    );
    assert_eq!(
        consume(&app, "EY-XXXX-0000", "invalid").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/internal/tickets/by-code/{}", code.to_lowercase()),
            "internal",
            None
        )
        .await
        .1["status"],
        "valid"
    );
    assert_eq!(consume(&app, code, "valid").await.0, StatusCode::OK);
}
#[tokio::test]
async fn dependency_failure_or_cancelled_event_never_marks_ticket_used() {
    let (_, app, fake) = fixture();
    let tickets = issue(&app, "o-dep", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    fake.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        consume(&app, code, "dep").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    fake.fail.store(false, Ordering::SeqCst);
    fake.contexts
        .lock()
        .unwrap()
        .get_mut("e-demo")
        .unwrap()
        .status = EventStatus::Cancelled;
    assert_eq!(
        consume(&app, code, "cancelled").await.1["error"]["code"],
        "invalid"
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/internal/tickets/by-code/{code}"),
            "internal",
            None
        )
        .await
        .1["status"],
        "valid"
    );
}
#[tokio::test]
async fn count_and_context_distinguish_empty_event_from_unknown_event() {
    let (_, app, _) = fixture();
    let (status, body) = call(
        &app,
        "GET",
        "/internal/tickets/count?eventId=e-empty",
        "internal",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["issued"], 0);
    assert_eq!(body["used"], 0);
    let (status, body) = call(
        &app,
        "GET",
        "/internal/tickets/events/e-empty/context",
        "internal",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["organizerId"], "u-org-1");
    assert_eq!(
        call(
            &app,
            "GET",
            "/internal/tickets/count?eventId=unknown",
            "internal",
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "GET", "/internal/tickets/count", "internal", None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
#[tokio::test]
async fn usages_supply_all_audit_fields_and_issue_replay_returns_current_status() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-audit", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    consume(&app, code, "audit").await;
    let (_, usages) = call(
        &app,
        "GET",
        "/internal/tickets/events/e-demo/usages",
        "internal",
        None,
    )
    .await;
    for field in [
        "scanId",
        "ticketId",
        "code",
        "eventId",
        "usedAt",
        "doormanId",
        "doormanName",
        "holderName",
        "sectorName",
    ] {
        assert!(usages[0].get(field).is_some(), "missing {field}");
    }
    let (status, replayed) = call(
        &app,
        "POST",
        "/internal/tickets/issue",
        "internal",
        Some(issue_input("o-audit", 1)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed["tickets"][0]["status"], "used");
    assert_eq!(replayed["tickets"][0]["id"], tickets[0]["id"]);
}
#[tokio::test]
async fn rejects_client_timestamp_and_invalid_scan_fields() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-forged", 1).await;
    let code = tickets[0]["code"].as_str().unwrap();
    let path = format!("/internal/tickets/by-code/{code}/use");
    let mut input = use_input("s");
    input["usedAt"] = json!("2000-01-01T00:00:00Z");
    assert_eq!(
        call(&app, "POST", &path, "internal", Some(input)).await.0,
        StatusCode::BAD_REQUEST
    );
    for field in ["eventId", "scanId", "doormanId", "doormanName"] {
        let mut input = use_input("s");
        input[field] = json!(" ");
        assert_eq!(
            call(&app, "POST", &path, "internal", Some(input)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}
#[tokio::test]
async fn pdf_pending_checks_owner_and_does_not_return_fake_pdf() {
    let (_, app, _) = fixture();
    let tickets = issue(&app, "o-pdf", 1).await;
    let id = tickets[0]["id"].as_str().unwrap();
    let path = format!("/tickets/{id}/pdf");
    assert_eq!(
        call(&app, "GET", &path, "public", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", &path, "other", None).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, body) = call(&app, "GET", &path, "owner", None).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"]["code"], "feature_not_implemented");
}
#[test]
fn config_rejects_invalid_origin_and_unbounded_timeouts() {
    let mut config = Config {
        port: 4005,
        jwt_secret: SECRET.into(),
        internal_key: KEY.into(),
        events_url: "http://127.0.0.1:4002".into(),
        http_timeout_ms: 2000,
    };
    assert!(config.validate().is_ok());
    for url in [
        "not-url",
        "file:///tmp/events",
        "http://user:password@localhost:4002",
        "http://localhost/api",
        "http://localhost?x=1",
    ] {
        config.events_url = url.into();
        assert!(config.validate().is_err());
    }
    config.events_url = "http://localhost:4002".into();
    config.http_timeout_ms = 0;
    assert!(config.validate().is_err());
    config.http_timeout_ms = 6000;
    assert!(config.validate().is_err());
}

#[tokio::test]
async fn dependency_call_does_not_hold_ticket_store_mutex() {
    let (state, app, fake) = fixture();
    // This check is serial: unrelated concurrent requests may legitimately hold the mutex.
    *fake.probe.lock().unwrap() = Some(Arc::downgrade(&state.store));
    let tickets = issue(&app, "o-probe", 1).await;
    assert_eq!(
        consume(&app, tickets[0]["code"].as_str().unwrap(), "probe")
            .await
            .0,
        StatusCode::OK
    );
}
#[tokio::test]
async fn invalid_jwt_never_exposes_private_ticket_list() {
    let (_, app, _) = fixture();
    for token in [
        "invalid.jwt.signature".to_owned(),
        {
            let now = Utc::now().timestamp();
            encode(&Header::new(Algorithm::HS256),&json!({"sub":"u-cli-1","name":"Demo","email":"demo@example.com","role":"customer","iat":now-3600,"exp":now-1}),&EncodingKey::from_secret(SECRET.as_bytes()).unwrap()).unwrap()
        },
        {
            let now = Utc::now().timestamp();
            encode(&Header::new(Algorithm::HS512),&json!({"sub":"u-cli-1","name":"Demo","email":"demo@example.com","role":"customer","iat":now,"exp":now+3600}),&EncodingKey::from_secret(SECRET.as_bytes()).unwrap()).unwrap()
        },
    ] {
        let request = Request::builder()
            .uri("/tickets/mine")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let (status, body) = execute(&app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], "unauthorized");
    }
}
