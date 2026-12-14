//! `push-client::deliver` against a fake relay on loopback (wiremock), with
//! the real HTTP client: the contract §10.4 table, the request's shape, the
//! delayed set (`Retry-After`, backoff, the TTL's end), the order of
//! messages for one notification, `idempotency_key`, and what a delivery
//! does when its device changed or its relay is no longer allowed.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use push_client::config::PushClientConfig;
use push_client::crypto::DeviceKey;
use push_client::relay::HttpRelay;
use push_client::service::{PushClient, RecordingEvents, RecordingQueue};
use push_client::store::{DELAYED_SCOPE, MemoryKv, Store};
use push_client::types::{
    DeadReason, DeliverRequest, DeliveryState, DeviceState, Kind, RegisterRequest, SendRequest,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const NOW: i64 = 1_765_630_000_000;

struct Setup {
    server: MockServer,
    client: PushClient,
    store: MemoryKv,
    queue: Arc<RecordingQueue>,
    events: Arc<RecordingEvents>,
    now: Arc<AtomicI64>,
}

fn sender_secret() -> String {
    format!("ss1_{}", "c".repeat(52))
}

fn register_request(server: &MockServer, device_id: &str) -> RegisterRequest {
    serde_json::from_value(json!({
        "device_id": device_id,
        "label": "Demo phone",
        "platform": "ios",
        "relay_url": format!("{}/", server.uri()),
        "handle": format!("h1_{}", "a".repeat(26)),
        "sender_id": format!("s1_{}", "b".repeat(16)),
        "sender_secret": sender_secret(),
        "kid": "k1_testvector01",
        "key": KEY,
    }))
    .unwrap()
}

async fn setup() -> Setup {
    let server = MockServer::start().await;
    let host = server.address().to_string();
    let store = MemoryKv::default();
    let queue = Arc::new(RecordingQueue::default());
    let events = Arc::new(RecordingEvents::default());
    let now = Arc::new(AtomicI64::new(NOW));
    let clock = now.clone();
    let client = PushClient::new(
        PushClientConfig {
            allowed_relay_hosts: vec![host],
            request_timeout_ms: 2_000,
        },
        Store::new(Arc::new(store.clone())),
        Arc::new(HttpRelay::new().unwrap()),
        queue.clone(),
        events.clone(),
        Arc::new(move || clock.load(Ordering::SeqCst)),
    )
    .with_max_inline_wait(Duration::from_secs(1));
    client
        .register(register_request(&server, "dev-1"))
        .await
        .unwrap();
    Setup {
        server,
        client,
        store,
        queue,
        events,
        now,
    }
}

/// Queue one alert for every device and return the delivery.
async fn queued(s: &Setup, ttl_s: u32) -> DeliverRequest {
    queued_kind(s, ttl_s, Kind::Alert).await
}

async fn queued_kind(s: &Setup, ttl_s: u32, kind: Kind) -> DeliverRequest {
    s.client
        .send(SendRequest {
            collapse: "ses_root_demo".into(),
            kind,
            ttl_s,
            payload: json!({"item": {"id": "ny_demo", "count": 1}})
                .as_object()
                .cloned()
                .unwrap(),
            devices: None,
            caller_worker_id: None,
        })
        .await
        .unwrap();
    s.queue.take().remove(0)
}

fn answer(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

async fn relay_answers(s: &Setup, template: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/v1/send"))
        .respond_with(template)
        .mount(&s.server)
        .await;
}

async fn requests(s: &Setup) -> Vec<Request> {
    s.server.received_requests().await.unwrap_or_default()
}

fn state(s: &Setup) -> Value {
    s.store.raw("dev-1").unwrap()
}

/// The one delivery waiting in the delayed set.
fn delayed(s: &Setup) -> Value {
    let all = s.store.values(DELAYED_SCOPE);
    assert_eq!(all.len(), 1, "one delivery waits: {all:?}");
    all[0].clone()
}

/// Move the clock to when the waiting delivery is due, sweep, and take what
/// the sweep queued.
async fn when_due(s: &Setup) -> DeliverRequest {
    let due = delayed(s)["due_ms"].as_i64().unwrap();
    s.now.store(due, Ordering::SeqCst);
    assert_eq!(s.client.sweep_delayed().await.unwrap(), 1);
    assert_eq!(s.store.count(DELAYED_SCOPE), 0, "forgotten once queued");
    let mut queued = s.queue.take();
    assert_eq!(queued.len(), 1);
    queued.remove(0)
}

// Prevents: a delivery the relay can't take (a wrong path, body or
// bearer), or a ciphertext the device can't open.
#[tokio::test]
async fn an_accepted_send_carries_the_contract_body_and_records_the_time() {
    let s = setup().await;
    Mock::given(method("POST"))
        .and(path("/v1/send"))
        .and(header(
            "authorization",
            format!("Bearer {}", sender_secret()).as_str(),
        ))
        .respond_with(answer(202, json!({"delivery_id": "dl_x"})))
        .mount(&s.server)
        .await;
    let delivery = queued(&s, 3600).await;
    s.now.fetch_add(1_500, Ordering::SeqCst);
    let done = s.client.deliver(delivery.clone()).await.unwrap();
    assert_eq!(done.state, DeliveryState::Sent);
    assert_eq!(done.status, 202);
    assert_eq!(done.delivery_id.as_deref(), Some("dl_x"));

    let sent = requests(&s).await;
    assert_eq!(sent.len(), 1);
    let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
    let keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut keys = keys;
    keys.sort();
    assert_eq!(
        keys,
        [
            "collapse_id",
            "e",
            "handle",
            "idempotency_key",
            "kind",
            "sender_id",
            "ttl_s"
        ]
    );
    // Prevents: a retried copy the relay can't recognize (review item 9).
    assert_eq!(body["idempotency_key"], delivery.message_id.as_str());
    assert_eq!(body["handle"], format!("h1_{}", "a".repeat(26)));
    assert_eq!(body["kind"], "alert");
    assert_eq!(body["collapse_id"], "b7f96b57f1f9d2d39a9de559cbb46444");
    assert_eq!(body["ttl_s"], 3599, "the time left, rounded up");
    let e: push_client::types::Envelope = serde_json::from_value(body["e"].clone()).unwrap();
    let key = DeviceKey::new("k1_testvector01", KEY).unwrap();
    let plain: Value = serde_json::from_slice(
        &key.open(Kind::Alert, "b7f96b57f1f9d2d39a9de559cbb46444", &e)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(plain["item"]["id"], "ny_demo");
    assert_eq!(state(&s)["last_ok_ms"], NOW + 1_500);
}

// Prevents: a device the relay no longer serves being sent to forever, or
// a refused message retried forever (§10.4).
#[tokio::test]
async fn refusals_drop_and_gone_devices_are_marked_dead() {
    for (status, body, expected, reason) in [
        (
            400,
            json!({"code": "invalid", "message": "kind"}),
            DeliveryState::Dropped,
            None,
        ),
        (
            400,
            json!({"code": "too_large"}),
            DeliveryState::Dropped,
            None,
        ),
        (
            401,
            json!({"code": "unauthorized"}),
            DeliveryState::Dead,
            Some(DeadReason::SenderRevoked),
        ),
        (
            404,
            json!({"code": "handle_unknown"}),
            DeliveryState::Dead,
            Some(DeadReason::HandleUnknown),
        ),
        // Prevents: a wrong relay URL (any 404 but handle_unknown) killing
        // every device (review item 16): kept, retried later.
        (
            404,
            json!({"code": "not_found"}),
            DeliveryState::Requeued,
            None,
        ),
        (404, json!({}), DeliveryState::Requeued, None),
        (
            410,
            json!({"code": "token_dead", "reason": "Unregistered"}),
            DeliveryState::Dead,
            Some(DeadReason::TokenDead),
        ),
        (418, json!({}), DeliveryState::Dropped, None),
        (302, json!({}), DeliveryState::Dropped, None),
    ] {
        let s = setup().await;
        relay_answers(
            &s,
            answer(status, body.clone()).insert_header("location", "https://evil.example/"),
        )
        .await;
        let delivery = queued(&s, 3600).await;
        let done = s.client.deliver(delivery).await.unwrap();
        assert_eq!(done.state, expected, "{status} {body}");
        assert_eq!(done.status, status);
        assert_eq!(
            requests(&s).await.len(),
            1,
            "{status}: one request, no redirect followed"
        );
        let list = s.client.list().await.unwrap();
        match reason {
            Some(reason) => {
                assert_eq!(list.devices[0].state, DeviceState::Dead, "{status}");
                assert_eq!(list.devices[0].dead_reason, Some(reason));
                let events = s.events.events();
                assert_eq!(events.len(), 2, "registered, then dead");
                assert_eq!(events[1].revision, list.devices[0].revision);
                // The next send skips it, and its queued deliveries are
                // superseded.
                let again = s
                    .client
                    .send(SendRequest {
                        collapse: "c".into(),
                        kind: Kind::Update,
                        ttl_s: 60,
                        payload: Default::default(),
                        devices: None,
                        caller_worker_id: None,
                    })
                    .await
                    .unwrap();
                assert_eq!(again.queued, 0);
            }
            None => {
                assert_eq!(list.devices[0].state, DeviceState::Active, "{status}");
                if status == 400 {
                    assert_eq!(done.code.as_deref(), body["code"].as_str());
                }
            }
        }
    }
}

// Prevents: a short Retry-After making a delivery wait in the queue's slot
// longer than it must, or being lost.
#[tokio::test]
async fn a_retry_after_of_a_second_is_waited_inline_once() {
    for status in [429, 503] {
        let s = setup().await;
        Mock::given(method("POST"))
            .and(path("/v1/send"))
            .respond_with(
                answer(status, json!({"code": "rate_limited", "retry_after_s": 1}))
                    .insert_header("retry-after", "1"),
            )
            .up_to_n_times(1)
            .mount(&s.server)
            .await;
        relay_answers(&s, answer(202, json!({"delivery_id": "dl_y"}))).await;
        let delivery = queued(&s, 3600).await;
        let started = std::time::Instant::now();
        let done = s.client.deliver(delivery).await.unwrap();
        assert_eq!(done.state, DeliveryState::Sent, "{status}");
        assert!(
            started.elapsed() >= Duration::from_millis(950),
            "{status}: waited"
        );
        assert_eq!(requests(&s).await.len(), 2);
    }
}

// Prevents: a rate limit (a fresh device's small daily budget, a sender's
// minute limit) blocking a queue slot for its Retry-After, or losing the
// notification: the delivery waits in the delayed set, goes back on the
// queue when due, as often as the relay asks, until its TTL ends (review
// item 6).
#[tokio::test]
async fn a_rate_limit_requeues_after_retry_after_until_the_ttl_ends() {
    let s = setup().await;
    relay_answers(
        &s,
        answer(429, json!({"code": "rate_limited"})).insert_header("retry-after", "20"),
    )
    .await;
    let delivery = queued(&s, 60).await;
    let started = std::time::Instant::now();
    let done = s.client.deliver(delivery.clone()).await.unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "no inline wait"
    );
    assert_eq!((done.state, done.status), (DeliveryState::Requeued, 429));
    let waiting = delayed(&s);
    assert_eq!(waiting["due_ms"], NOW + 20_000);
    assert_eq!(waiting["message"]["attempt"], 1);
    assert_eq!(
        waiting["message"]["message_id"],
        delivery.message_id.as_str()
    );
    // Not due yet: the sweep leaves it.
    assert_eq!(s.client.sweep_delayed().await.unwrap(), 0);

    // Attempt 2, at +20 s: limited again, due at +40 s.
    let second = when_due(&s).await;
    assert_eq!(second.attempt, 1);
    assert_eq!(second.message_id, delivery.message_id, "the same message");
    let done = s.client.deliver(second).await.unwrap();
    assert_eq!(done.state, DeliveryState::Requeued);
    assert_eq!(delayed(&s)["message"]["attempt"], 2);

    // Attempt 3, at +40 s: the next try (+60 s) is the TTL's end: expired,
    // counted, nothing kept.
    let third = when_due(&s).await;
    let done = s.client.deliver(third).await.unwrap();
    assert_eq!((done.state, done.status), (DeliveryState::Expired, 429));
    assert_eq!(s.store.count(DELAYED_SCOPE), 0);
    let stats = s.client.stats();
    assert_eq!((stats.requeued, stats.expired, stats.sent), (2, 1, 0));
    assert_eq!(requests(&s).await.len(), 3);
    for request in requests(&s).await {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["idempotency_key"], delivery.message_id.as_str());
    }
    assert_eq!(
        s.client.list().await.unwrap().devices[0].state,
        DeviceState::Active
    );

    // A waiting delivery whose TTL passes before it is due is dropped by
    // the sweep, with the counter.
    let s = setup().await;
    relay_answers(
        &s,
        answer(503, json!({"code": "busy"})).insert_header("retry-after", "50"),
    )
    .await;
    let delivery = queued(&s, 60).await;
    s.client.deliver(delivery).await.unwrap();
    s.now.fetch_add(61_000, Ordering::SeqCst);
    assert_eq!(s.client.sweep_delayed().await.unwrap(), 0);
    assert_eq!(s.store.count(DELAYED_SCOPE), 0);
    assert!(s.queue.take().is_empty());
    assert_eq!(s.client.stats().expired, 1);
}

// Prevents: an outage dropping messages, or retrying them in a tight loop:
// a 503 without Retry-After, any other 5xx and no answer back off 2 s,
// 4 s, ... (review item 6).
#[tokio::test]
async fn an_outage_backs_off_exponentially() {
    for template in [
        answer(503, json!({"code": "sending_off"})),
        answer(500, json!({})),
    ] {
        let s = setup().await;
        relay_answers(&s, template).await;
        let delivery = queued(&s, 3600).await;
        let done = s.client.deliver(delivery).await.unwrap();
        assert_eq!(done.state, DeliveryState::Requeued);
        assert_eq!(delayed(&s)["due_ms"], NOW + 2_000);
        let again = when_due(&s).await;
        s.client.deliver(again).await.unwrap();
        assert_eq!(delayed(&s)["due_ms"], NOW + 2_000 + 4_000);
        assert_eq!(
            s.client.list().await.unwrap().devices[0].state,
            DeviceState::Active
        );
    }
}

// Prevents: a delayed alert landing after the clear sent after it, which
// would bring a resolved notification back (review item 3).
#[tokio::test]
async fn an_older_message_never_lands_after_a_newer_one() {
    let s = setup().await;
    Mock::given(method("POST"))
        .and(path("/v1/send"))
        .respond_with(answer(503, json!({"code": "busy"})).insert_header("retry-after", "5"))
        .up_to_n_times(1)
        .mount(&s.server)
        .await;
    relay_answers(&s, answer(202, json!({"delivery_id": "dl"}))).await;
    let alert = queued_kind(&s, 3600, Kind::Alert).await;
    assert_eq!(
        s.client.deliver(alert).await.unwrap().state,
        DeliveryState::Requeued
    );
    s.now.fetch_add(1_000, Ordering::SeqCst);
    let clear = queued_kind(&s, 600, Kind::Clear).await;
    assert_eq!(
        s.client.deliver(clear).await.unwrap().state,
        DeliveryState::Sent
    );
    let late = when_due(&s).await;
    let done = s.client.deliver(late).await.unwrap();
    assert_eq!(
        (done.state, done.code.as_deref()),
        (DeliveryState::Superseded, Some("newer_posted"))
    );
    let kinds: Vec<String> = requests(&s)
        .await
        .iter()
        .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()["kind"].to_string())
        .collect();
    assert_eq!(
        kinds,
        [r#""alert""#, r#""clear""#],
        "the late alert never posted"
    );
    // A retry of the same message (equal seq) still goes.
    s.now.fetch_add(1_000, Ordering::SeqCst);
    let update = queued_kind(&s, 600, Kind::Update).await;
    assert_eq!(
        s.client.deliver(update.clone()).await.unwrap().state,
        DeliveryState::Sent
    );
    assert_eq!(
        s.client.deliver(update).await.unwrap().state,
        DeliveryState::Sent
    );
}

// Prevents: every message refused by a relay that does not take
// idempotency_key yet (today's relay: its body is deny_unknown_fields).
#[tokio::test]
async fn a_relay_that_refuses_idempotency_key_gets_messages_without_it() {
    let s = setup().await;
    Mock::given(method("POST"))
        .and(path("/v1/send"))
        .and(body_string_contains("idempotency_key"))
        .respond_with(answer(
            400,
            json!({"code": "invalid", "message": "unknown field `idempotency_key`, expected one of `handle`, `sender_id`, `kind`, `collapse_id`, `ttl_s`, `e`"}),
        ))
        .mount(&s.server)
        .await;
    relay_answers(&s, answer(202, json!({"delivery_id": "dl"}))).await;
    let first = queued(&s, 3600).await;
    assert_eq!(
        s.client.deliver(first).await.unwrap().state,
        DeliveryState::Sent
    );
    assert_eq!(
        requests(&s).await.len(),
        2,
        "refused, then posted without it"
    );
    let second = queued(&s, 3600).await;
    assert_eq!(
        s.client.deliver(second).await.unwrap().state,
        DeliveryState::Sent
    );
    let sent = requests(&s).await;
    assert_eq!(sent.len(), 3, "remembered: one request");
    let body: Value = serde_json::from_slice(&sent[2].body).unwrap();
    assert!(body.get("idempotency_key").is_none());
}

#[tokio::test]
async fn an_unreachable_relay_is_retried() {
    let s = setup().await;
    // A port nobody listens on (wiremock keeps its servers in a pool).
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    s.client
        .apply(PushClientConfig {
            allowed_relay_hosts: vec![format!("127.0.0.1:{port}")],
            request_timeout_ms: 2_000,
        })
        .unwrap();
    let mut closed = register_request(&s.server, "dev-1");
    closed.relay_url = format!("http://127.0.0.1:{port}");
    s.client.register(closed).await.unwrap();
    let delivery = queued(&s, 3600).await;
    let done = s.client.deliver(delivery).await.unwrap();
    assert_eq!((done.state, done.status), (DeliveryState::Requeued, 0));
    assert_eq!(delayed(&s)["due_ms"], NOW + 2_000);
}

// Prevents: an old message posted with a sender or key the app replaced,
// or the new registration marked dead for the old one's refusal.
#[tokio::test]
async fn a_device_changed_since_the_send_supersedes_its_messages() {
    let s = setup().await;
    relay_answers(&s, answer(401, json!({"code": "unauthorized"}))).await;
    let old = queued(&s, 3600).await;
    let mut again = register_request(&s.server, "dev-1");
    again.sender_id = format!("s1_{}", "d".repeat(16));
    s.now.fetch_add(10, Ordering::SeqCst);
    s.client.register(again).await.unwrap();
    let done = s.client.deliver(old).await.unwrap();
    assert_eq!(done.state, DeliveryState::Superseded);
    assert!(requests(&s).await.is_empty());
    assert_eq!(state(&s)["state"], "active");

    s.client.remove("dev-1").await.unwrap();
    let gone = DeliverRequest {
        revision: 1,
        ..queued_for_removed()
    };
    assert_eq!(
        s.client.deliver(gone).await.unwrap().state,
        DeliveryState::Superseded
    );
}

fn queued_for_removed() -> DeliverRequest {
    serde_json::from_value(json!({
        "message_id": "m1_removeddevicemessage00000", "seq": 1,
        "device_id": "dev-1", "revision": 1, "kind": "alert",
        "collapse_id": "b7f96b57f1f9d2d39a9de559cbb46444", "ttl_s": 60, "expires_ms": NOW + 60_000,
        "e": {"v": 1, "kid": "k1_testvector01", "n": "ZGVmZ2hpamtsbW5v", "c": "AAAAAAAAAAAAAAAAAAAAAAA="}
    }))
    .unwrap()
}

// Prevents: deliveries going on to a relay the operator removed from
// allowed_relay_hosts, or a stale message posted after its TTL.
#[tokio::test]
async fn an_unallowed_relay_or_an_expired_message_posts_nothing() {
    let s = setup().await;
    relay_answers(&s, answer(202, json!({"delivery_id": "dl"}))).await;
    let delivery = queued(&s, 60).await;
    s.client.apply(PushClientConfig::default()).unwrap();
    let done = s.client.deliver(delivery.clone()).await.unwrap();
    assert_eq!(
        (done.state, done.code.as_deref()),
        (DeliveryState::Dropped, Some("relay_not_allowed"))
    );

    let s = setup().await;
    relay_answers(&s, answer(202, json!({"delivery_id": "dl"}))).await;
    let delivery = queued(&s, 60).await;
    s.now.fetch_add(61_000, Ordering::SeqCst);
    assert_eq!(
        s.client.deliver(delivery).await.unwrap().state,
        DeliveryState::Expired
    );
    assert!(requests(&s).await.is_empty());

    // ttl 0: posted with ttl_s 0 while its short window lasts.
    let s = setup().await;
    relay_answers(&s, answer(202, json!({"delivery_id": "dl"}))).await;
    let delivery = queued(&s, 0).await;
    assert_eq!(
        s.client.deliver(delivery).await.unwrap().state,
        DeliveryState::Sent
    );
    let body: Value = serde_json::from_slice(&requests(&s).await[0].body).unwrap();
    assert_eq!(body["ttl_s"], 0);
}
