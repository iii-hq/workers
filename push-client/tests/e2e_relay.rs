//! End to end against a real push relay (its dev compose, `push` in mock
//! mode: nothing reaches Apple or Google). Run by `scripts/e2e-relay.sh`,
//! which starts a test engine with state, queue, session-manager, the
//! harness and push-client and sets:
//!
//! - `PUSH_CLIENT_E2E_ENGINE`: the test engine (`ws://127.0.0.1:49663`)
//! - `PUSH_CLIENT_E2E_RELAY_ENGINE`: the relay's engine (`ws://127.0.0.1:49665`)
//! - `PUSH_CLIENT_E2E_RELAY_HTTP`: the relay's API (`http://127.0.0.1:49666`)
//!
//! The path: a device registers at the relay and makes a sender; the "app"
//! hands both and a fresh key to `push-client::devices::register`; a fake
//! approval-gate holds a call; the harness's Needs-you index sets the item
//! and, 2 s later, `needs_you::push` calls `push-client::send`; push-client
//! encrypts, queues and posts to the relay; the relay hands it to `push`'s
//! mock. The mock's record for sha256(token) must carry a body that opens
//! with the device's key to the expected JSON. Then the clear, and a token
//! the provider reports dead, which push-client marks dead on the relay's
//! 410.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, RegisterFunction, register_worker};
use push_client::crypto::{DeviceKey, sha256_hex};
use push_client::types::{Envelope, Kind};
use serde_json::{Value, json};

const ROOT: &str = "ses_e2e_root";

struct Env {
    engine: String,
    relay_engine: String,
    relay_http: String,
}

fn env() -> Option<Env> {
    Some(Env {
        engine: std::env::var("PUSH_CLIENT_E2E_ENGINE").ok()?,
        relay_engine: std::env::var("PUSH_CLIENT_E2E_RELAY_ENGINE").ok()?,
        relay_http: std::env::var("PUSH_CLIENT_E2E_RELAY_HTTP").ok()?,
    })
}

fn named(name: &str) -> InitOptions {
    InitOptions {
        metadata: Some(WorkerMetadata {
            name: name.into(),
            ..WorkerMetadata::default()
        }),
        ..InitOptions::default()
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    SystemRandom::new().fill(&mut bytes).unwrap();
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(15_000),
    })
    .await
}

/// Poll `check` every 200 ms for up to `secs`.
async fn eventually<T, F, Fut>(secs: u64, what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(value) = check().await {
            return value;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

struct Relay {
    http: reqwest::Client,
    base: String,
}

impl Relay {
    async fn post(&self, path: &str, bearer: Option<&str>, body: Value) -> (u16, Value) {
        let mut request = self
            .http
            .post(format!("{}{path}", self.base))
            .header("x-real-ip", "192.0.2.44")
            .json(&body);
        if let Some(bearer) = bearer {
            request = request.bearer_auth(bearer);
        }
        let answer = request.send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or(Value::Null))
    }

    async fn device_state(&self, handle: &str, secret: &str) -> String {
        let answer = self
            .http
            .get(format!("{}/v1/devices/{handle}", self.base))
            .header("x-real-ip", "192.0.2.44")
            .bearer_auth(secret)
            .send()
            .await
            .unwrap();
        let body: Value = answer.json().await.unwrap_or(Value::Null);
        body["state"].as_str().unwrap_or_default().to_string()
    }
}

/// The mock's deliveries to sha256(token), oldest first.
async fn mock_sent(relay: &IIIClient, token_sha256: &str) -> Vec<Value> {
    let sent = call(relay, "push::mock::sent", json!({})).await.unwrap();
    sent["sent"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|record| record["token_sha256"] == token_sha256)
        .collect()
}

/// Open a mock record's encrypted body as `kind`.
///
/// An alert or update carries push-client's per-device collapse id (APNs
/// `apns-collapse-id` and `thread-id`). A clear is a background push with
/// no collapse id header (contract §10.6). Every payload names the collapse
/// id and kind beside the envelope (`cid`, `k`), which is what the app opens
/// it with.
fn open(key: &DeviceKey, record: &Value, kind: Kind) -> Value {
    let envelope: Envelope = serde_json::from_value(record["apns"]["payload"]["e"].clone())
        .unwrap_or_else(|e| panic!("no envelope in {record}: {e}"));
    let collapse_id = key.collapse_id(ROOT);
    assert_eq!(record["apns"]["payload"]["cid"], collapse_id, "{record}");
    assert_eq!(record["apns"]["payload"]["k"], kind.as_str(), "{record}");
    if kind == Kind::Clear {
        assert_eq!(record["apns"]["push_type"], "background", "{record}");
        assert!(record["apns"]["collapse_id"].is_null(), "{record}");
    } else {
        assert_eq!(
            record["apns"]["collapse_id"], collapse_id,
            "the relay passes push-client's per-device collapse id"
        );
        assert_eq!(record["apns"]["payload"]["aps"]["thread-id"], collapse_id);
    }
    let plain = key
        .open(kind, &collapse_id, &envelope)
        .unwrap_or_else(|e| panic!("does not open as {kind:?}: {e}"));
    serde_json::from_slice(&plain).unwrap()
}

/// A fake approval-gate: it holds calls (`list-pending` lists them) and
/// announces them through its two events, as approval-gate does.
fn gate(engine: &str) -> (IIIClient, Arc<Mutex<Vec<Value>>>) {
    let iii = register_worker(engine, named("e2e-approval-gate"));
    let held: Arc<Mutex<Vec<Value>>> = Arc::default();
    let pending = held.clone();
    iii.register_function(
        "approval::list-pending",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(json!({ "pending": pending.lock().unwrap().clone() }))
        })
        .description("e2e fake approval-gate"),
    );
    for event in [
        "approval::on-pending-created",
        "approval::on-pending-resolved",
    ] {
        iii.register_function(
            event,
            RegisterFunction::new(|record: Value| Ok::<_, Error>(record))
                .description("e2e fake approval-gate event"),
        );
    }
    (iii, held)
}

async fn hold(gate: &IIIClient, held: &Mutex<Vec<Value>>, function_call_id: &str) {
    let record = json!({
        "session_id": ROOT, "function_call_id": function_call_id,
        "function_id": "shell::exec", "ordinary": true,
        "pending_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64,
        "session_title": "Pricing page review",
    });
    held.lock().unwrap().push(record.clone());
    call(gate, "approval::on-pending-created", record)
        .await
        .unwrap();
}

async fn resolve(gate: &IIIClient, held: &Mutex<Vec<Value>>, function_call_id: &str) {
    held.lock()
        .unwrap()
        .retain(|r| r["function_call_id"] != function_call_id);
    call(
        gate,
        "approval::on-pending-resolved",
        json!({"session_id": ROOT, "function_call_id": function_call_id, "decision": "allow"}),
    )
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "needs the relay's dev compose and a test engine: scripts/e2e-relay.sh"]
async fn a_needs_you_item_reaches_the_relays_mock_encrypted_for_the_device() {
    let Some(env) = env() else {
        eprintln!("PUSH_CLIENT_E2E_* not set; run scripts/e2e-relay.sh");
        return;
    };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let relay = Relay {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap(),
        base: env.relay_http.trim_end_matches('/').to_string(),
    };

    // The phone at the relay: an APNs token, its handle, one sender.
    let token = hex(&random::<32>());
    let token_sha256 = sha256_hex(token.as_bytes());
    let (status, device) = relay
        .post(
            "/v1/devices",
            None,
            json!({"platform": "apns", "app_id": "dev.iii", "token": token}),
        )
        .await;
    assert_eq!(status, 201, "{device}");
    let handle = device["handle"].as_str().unwrap().to_string();
    let device_secret = device["device_secret"].as_str().unwrap().to_string();
    let (status, sender) = relay
        .post(
            &format!("/v1/devices/{handle}/senders"),
            Some(&device_secret),
            json!({}),
        )
        .await;
    assert_eq!(status, 201, "{sender}");
    let key_bytes = random::<32>();
    // For the script's check that none of these reached a log.
    if let Ok(path) = std::env::var("PUSH_CLIENT_E2E_SECRETS_FILE") {
        let lines = [
            token.as_str(),
            device_secret.as_str(),
            sender["sender_secret"].as_str().unwrap(),
            &B64.encode(key_bytes),
        ]
        .join("\n");
        std::fs::write(path, lines + "\n").unwrap();
    }

    // The app hands this engine the sender and a fresh key.
    let kid = format!("k1_e2e{}", hex(&random::<5>()));
    let key = DeviceKey::new(&kid, &B64.encode(key_bytes)).unwrap();
    let app = register_worker(&env.engine, named("e2e-app"));
    let registration = json!({
        "device_id": "e2e-phone", "label": "E2E phone", "platform": "ios",
        "relay_url": relay.base, "handle": handle,
        "sender_id": sender["sender_id"], "sender_secret": sender["sender_secret"],
        "kid": kid, "key": B64.encode(key_bytes),
    });
    eventually(60, "push-client registers the device", || {
        let (app, registration) = (&app, registration.clone());
        async move {
            call(app, "push-client::devices::register", registration)
                .await
                .ok()
        }
    })
    .await;
    // The harness sees push-client::send before the item is set.
    eventually(30, "the harness and push-client are up", || {
        let app = &app;
        async move {
            let list = call(
                app,
                "engine::functions::list",
                json!({"include_internal": true}),
            )
            .await
            .ok()?;
            let text = list.to_string();
            (text.contains("\"push-client::send\"")
                && text.contains("\"harness::needs-you::list\""))
            .then_some(())
        }
    })
    .await;

    let relay_engine = register_worker(
        &env.relay_engine,
        InitOptions {
            namespace: Some("dev".into()),
            ..named("e2e-relay-reader")
        },
    );
    let (gate, held) = gate(&env.engine);
    // The harness observes the gate's events once they exist.
    tokio::time::sleep(Duration::from_secs(3)).await;

    // 1. A held call: one alert, after the 2 s hold.
    hold(&gate, &held, "fc_e2e_1").await;
    let item = eventually(20, "the Needs-you item", || {
        let app = &app;
        async move {
            let list = call(
                app,
                "harness::needs-you::list",
                json!({"root_session_id": ROOT}),
            )
            .await
            .ok()?;
            list["items"].as_array()?.first().cloned()
        }
    })
    .await;
    let alert = eventually(60, "the mock delivery of the alert", || {
        let (relay_engine, sha) = (&relay_engine, token_sha256.as_str());
        async move { mock_sent(relay_engine, sha).await.into_iter().next() }
    })
    .await;
    assert_eq!(alert["provider"], "apns");
    let body = open(&key, &alert, Kind::Alert);
    let mut expected = json!({
        "v": 1, "kind": "alert", "at_ms": body["at_ms"],
        "item": {
            "id": item["id"], "kind": "approval", "session_id": ROOT, "root_session_id": ROOT,
            "summary": "Call shell::exec", "risk": "normal", "count": 1,
        },
        "quick": item["quick"],
    });
    if let Some(title) = item.get("title") {
        expected["item"]["title"] = title.clone();
    }
    assert_eq!(body, expected);
    assert_eq!(
        body["quick"]["allow"],
        json!({"function_id": "approval::resolve",
            "payload": {"session_id": ROOT, "function_call_id": "fc_e2e_1", "decision": "allow"}})
    );
    assert!(body["at_ms"].as_i64().unwrap() > 1_765_000_000_000);
    eprintln!(
        "alert: token sha256 {}…, collapse {}…, {} bytes of ciphertext, opened to {body}",
        &token_sha256[..12],
        &key.collapse_id(ROOT)[..8],
        alert["apns"]["payload"]["e"]["c"].as_str().unwrap().len()
    );

    // 2. Answered: the notification clears.
    resolve(&gate, &held, "fc_e2e_1").await;
    let clear = eventually(60, "the mock delivery of the clear", || {
        let (relay_engine, sha) = (&relay_engine, token_sha256.as_str());
        async move { mock_sent(relay_engine, sha).await.into_iter().nth(1) }
    })
    .await;
    let body = open(&key, &clear, Kind::Clear);
    assert_eq!(
        body,
        json!({"v": 1, "kind": "clear", "at_ms": body["at_ms"],
            "item": {"root_session_id": ROOT, "count": 0}})
    );
    eprintln!("clear: opened to {body}");

    // 3. APNs reports the token dead: the relay marks the device dead, its
    //    next send answers 410, and push-client marks the device dead.
    call(
        &relay_engine,
        "push::mock::script",
        json!({"provider": "apns", "replace": true,
            "outcomes": [{"outcome": "unregistered", "status": 410, "reason": "Unregistered"}]}),
    )
    .await
    .unwrap();
    hold(&gate, &held, "fc_e2e_2").await;
    eventually(60, "the relay marks the token dead", || {
        let (relay, handle, secret) = (&relay, handle.as_str(), device_secret.as_str());
        async move { (relay.device_state(handle, secret).await == "dead").then_some(()) }
    })
    .await;
    resolve(&gate, &held, "fc_e2e_2").await;
    let dead = eventually(60, "push-client marks the device dead", || {
        let app = &app;
        async move {
            let list = call(app, "push-client::devices::list", json!({}))
                .await
                .ok()?;
            let device = list["devices"].as_array()?.first()?.clone();
            (device["state"] == "dead").then_some(device)
        }
    })
    .await;
    assert_eq!(dead["dead_reason"], "token_dead");
    let shown = dead.to_string();
    assert!(!shown.contains("ss1_") && !shown.contains(&B64.encode(key_bytes)));
    eprintln!("dead: {dead}");

    let _ = call(
        &app,
        "push-client::devices::remove",
        json!({"device_id": "e2e-phone"}),
    )
    .await;
    gate.shutdown_async().await;
    app.shutdown_async().await;
    relay_engine.shutdown_async().await;
}
