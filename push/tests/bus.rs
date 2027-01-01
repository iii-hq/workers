//! The worker on the bus, against a fake engine: registrations and their
//! flags, mock mode end to end, the token-dead event, credentials through
//! `secrets::resolve`, and configuration reloads.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use iii_sdk::{IIIClient, InitOptions, register_worker};
use push::config::PushConfig;
use push::configuration;
use push::events::{BusSink, token_sha256};
use push::functions::{self, MockFunctions};
use push::http::TrustAnchors;
use push::secrets::{BusResolver, SecretCache};
use push::service::Push;
use serde_json::{Value, json};
use support::fake_engine::{FakeEngine, error_of, result_of};
use support::{FCM_ACCOUNT_REF, service_account};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const APNS_TOKEN: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

struct Worker {
    engine: FakeEngine,
    iii: Arc<IIIClient>,
    push: Arc<Push>,
    mock: Arc<MockFunctions>,
    resolves: Arc<AtomicUsize>,
    stored: Arc<Mutex<Value>>,
}

impl Worker {
    /// A worker on a fake engine that answers `configuration::get` with
    /// `stored` and `secrets::resolve` with the test service account.
    async fn start(config: Value) -> Self {
        let resolves = Arc::new(AtomicUsize::new(0));
        let stored = Arc::new(Mutex::new(config.clone()));
        let engine = FakeEngine::start({
            let (resolves, stored) = (resolves.clone(), stored.clone());
            move |frame| {
                if frame["type"] != "invokefunction" || frame["invocation_id"].is_null() {
                    return vec![];
                }
                match frame["function_id"].as_str() {
                    Some("configuration::get") => {
                        vec![result_of(
                            frame,
                            json!({"id": "push", "value": stored.lock().unwrap().clone()}),
                        )]
                    }
                    Some("secrets::resolve") if frame["data"]["ref"] == FCM_ACCOUNT_REF => {
                        resolves.fetch_add(1, Ordering::SeqCst);
                        vec![result_of(
                            frame,
                            json!({"name": "FCM_SERVICE_ACCOUNT", "value": service_account().json}),
                        )]
                    }
                    Some("secrets::resolve") => {
                        vec![error_of(frame, "SECRET_NOT_FOUND", "no such secret")]
                    }
                    _ => vec![],
                }
            }
        })
        .await;
        let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
        let push = Arc::new(
            Push::new(
                PushConfig::from_json(&config).unwrap(),
                Arc::new(SecretCache::new(BusResolver::new(iii.clone()))),
                Arc::new(BusSink::new(iii.clone())),
                push::clock::system(),
                TrustAnchors::default(),
            )
            .unwrap(),
        );
        let mock = functions::register(&iii, push.clone());
        mock.reconcile(push.mode());
        functions::observe_secret_changes(&iii, push.clone());
        Self {
            engine,
            iii,
            push,
            mock,
            resolves,
            stored,
        }
    }

    async fn invoke(&self, function_id: &str, data: Value) -> Value {
        self.engine.registered(function_id).await;
        self.engine.invoke(function_id, data).await
    }

    fn registration(&self, function_id: &str) -> Option<Value> {
        self.engine
            .seen()
            .into_iter()
            .rfind(|f| f["type"] == "registerfunction" && f["id"] == function_id)
    }

    async fn stop(self) {
        self.iii.shutdown_async().await;
    }
}

fn apns_send(token: &str) -> Value {
    json!({
        "_caller_worker_id": "relay-worker",
        "token": token,
        "topic": "dev.iii",
        "environment": "sandbox",
        "push_type": "alert",
        "priority": 10,
        "collapse_id": "b7f96b57f1f9d2d39a9de559cbb46444",
        "payload": {"aps": {"alert": {"title": "iii", "body": "Something needs you"}}}
    })
}

fn fcm_send() -> Value {
    json!({
        "_caller_worker_id": "relay-worker",
        "token": "fcm-registration-token:APA91bExample",
        "message": {"data": {"v": "1", "k": "alert"}, "android": {"priority": "HIGH", "collapse_key": "c1"}}
    })
}

#[tokio::test]
async fn registrations_carry_the_contract_flags_and_closed_schemas() {
    let worker = Worker::start(json!({"mode": "live"})).await;

    for (id, observable, private) in [
        ("push::apns::send", false, false),
        ("push::fcm::send", false, false),
        ("push::on-token-dead", true, true),
        ("push::status", true, false),
    ] {
        let frame = worker.engine.registered(id).await;
        assert_eq!(
            frame.get("observable").is_none(),
            observable,
            "{id} observable"
        );
        assert_eq!(frame["private"] == true, private, "{id} private");
        let request = &frame["request_format"];
        assert_eq!(
            request["additionalProperties"], false,
            "{id} request is closed"
        );
        assert!(
            request["properties"].get("_caller_worker_id").is_none(),
            "{id}"
        );
        assert!(
            frame["response_format"].is_object(),
            "{id} has a typed answer"
        );
        assert!(frame["description"].as_str().unwrap().len() > 40, "{id}");
    }
    let apns = worker.registration("push::apns::send").unwrap();
    let required: Vec<&str> = apns["request_format"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for field in [
        "token",
        "topic",
        "environment",
        "push_type",
        "priority",
        "payload",
    ] {
        assert!(required.contains(&field), "{field} is required");
    }
    let internal = worker.engine.registered("push::on-secret-change").await;
    assert_eq!(internal["metadata"]["internal"], true);
    assert_eq!(internal["observable"], false);
    assert_eq!(internal["request_format"]["additionalProperties"], false);
    let observe = worker
        .engine
        .find(|f| f["type"] == "observe" && f.to_string().contains("secrets::on-changed"))
        .await;
    assert!(observe.to_string().contains("push::on-secret-change"));

    let status = worker.invoke("push::status", json!({})).await;
    assert_eq!(status["result"]["mode"], "live");
    assert_eq!(status["result"]["apns"]["configured"], false);
    assert_eq!(status["result"]["fcm"]["configured"], false);
    assert!(
        worker.registration("push::mock::sent").is_none(),
        "no mock functions in live mode"
    );
    assert!(worker.registration("push::mock::script").is_none());

    let unconfigured = worker
        .invoke("push::apns::send", apns_send(APNS_TOKEN))
        .await;
    assert_eq!(unconfigured["error"]["code"], "NOT_CONFIGURED");
    let unconfigured = worker.invoke("push::fcm::send", fcm_send()).await;
    assert_eq!(unconfigured["error"]["code"], "NOT_CONFIGURED");

    let mut unknown = apns_send(APNS_TOKEN);
    unknown["sound"] = json!("default");
    let refused = worker.invoke("push::apns::send", unknown).await;
    assert!(
        refused["result"].is_null() && refused["error"].is_object(),
        "{refused}"
    );
    worker.stop().await;
}

#[tokio::test]
async fn mock_mode_records_scripts_and_announces_dead_tokens() {
    let worker = Worker::start(json!({"mode": "mock"})).await;
    let sent_fn = worker.engine.registered("push::mock::sent").await;
    assert_eq!(sent_fn["observable"], false);
    worker.engine.registered("push::mock::script").await;

    let sent = worker
        .invoke("push::apns::send", apns_send(APNS_TOKEN))
        .await;
    assert_eq!(sent["result"]["outcome"], "sent");
    assert_eq!(sent["result"]["status"], 200);
    assert!(sent["result"]["apns_id"].is_string());

    let scripted = worker
        .invoke(
            "push::mock::script",
            json!({"provider": "apns", "outcomes": [{"outcome": "unregistered"}]}),
        )
        .await;
    assert_eq!(scripted["result"], json!({"apns": 1, "fcm": 0}));
    let dead = worker
        .invoke("push::apns::send", apns_send(APNS_TOKEN))
        .await;
    assert_eq!(dead["result"]["outcome"], "unregistered");
    assert_eq!(dead["result"]["status"], 410);
    assert_eq!(dead["result"]["reason"], "Unregistered");
    let event = worker
        .engine
        .find(|f| f["type"] == "invokefunction" && f["function_id"] == "push::on-token-dead")
        .await;
    assert!(event["invocation_id"].is_null(), "fire and forget");
    assert_eq!(event["data"]["provider"], "apns");
    assert_eq!(event["data"]["token_sha256"], token_sha256(APNS_TOKEN));
    assert_eq!(event["data"]["reason"], "Unregistered");
    assert!(event["data"]["at_ms"].as_u64().unwrap() > 1_700_000_000_000);
    assert!(
        !event.to_string().contains(APNS_TOKEN),
        "the event carries only the hash"
    );

    let malformed = worker
        .invoke("push::apns::send", apns_send("not-hex"))
        .await;
    assert_eq!(malformed["result"]["outcome"], "rejected");
    assert_eq!(malformed["result"]["reason"], "BadDeviceToken");
    assert_eq!(malformed["result"]["status"], 0);

    let fcm = worker.invoke("push::fcm::send", fcm_send()).await;
    assert_eq!(fcm["result"]["outcome"], "sent");
    assert!(
        fcm["result"]["name"]
            .as_str()
            .unwrap()
            .starts_with("projects/mock/messages/")
    );

    let all = worker.invoke("push::mock::sent", json!({})).await;
    let entries = all["result"]["sent"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "the refused send is not recorded");
    assert_eq!(entries[1]["outcome"], "unregistered");
    assert_eq!(entries[1]["apns"]["topic"], "dev.iii");
    assert!(entries[1]["apns"].get("_caller_worker_id").is_none());
    assert!(entries[1]["apns"].get("token").is_none());
    assert_eq!(entries[1]["token_sha256"], token_sha256(APNS_TOKEN));
    assert_eq!(
        entries[1]["token_tail"],
        &APNS_TOKEN[APNS_TOKEN.len() - 6..]
    );
    assert!(
        !all.to_string().contains(APNS_TOKEN),
        "never the whole token"
    );
    let apns_only = worker
        .invoke(
            "push::mock::sent",
            json!({"provider": "apns", "clear": true}),
        )
        .await;
    assert_eq!(apns_only["result"]["sent"].as_array().unwrap().len(), 2);
    let left = worker.invoke("push::mock::sent", json!({})).await;
    assert_eq!(left["result"]["sent"].as_array().unwrap().len(), 1);

    worker.mock.reconcile(push::types::Mode::Live);
    for id in ["push::mock::sent", "push::mock::script"] {
        worker
            .engine
            .find(|f| f["type"] == "unregisterfunction" && f["id"] == id)
            .await;
    }
    assert!(!worker.mock.is_registered());
    worker.stop().await;
}

#[tokio::test]
async fn live_fcm_reads_its_service_account_through_secrets_and_again_after_a_change() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ya29.test-access-token", "expires_in": 3600, "token_type": "Bearer"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/projects/iii-push/messages:send"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"name": "projects/iii-push/messages/1"})),
        )
        .mount(&server)
        .await;
    let worker = Worker::start(json!({
        "mode": "live",
        "fcm": {"project_id": "iii-push", "service_account": FCM_ACCOUNT_REF,
                "base_url": server.uri(), "oauth_url": format!("{}/token", server.uri())}
    }))
    .await;

    let sent = worker.invoke("push::fcm::send", fcm_send()).await;
    assert_eq!(sent["result"]["outcome"], "sent", "{sent}");
    assert_eq!(sent["result"]["name"], "projects/iii-push/messages/1");
    assert_eq!(worker.resolves.load(Ordering::SeqCst), 1);
    let resolve = worker
        .engine
        .seen()
        .into_iter()
        .find(|f| f["function_id"] == "secrets::resolve")
        .unwrap();
    assert_eq!(resolve["data"], json!({"ref": FCM_ACCOUNT_REF}));
    worker.invoke("push::fcm::send", fcm_send()).await;
    assert_eq!(worker.resolves.load(Ordering::SeqCst), 1, "cached");

    let envelope = json!({"observer_id": "obs-1", "activation_id": "act-1", "function_id": "secrets::on-changed",
           "invocation_id": "inv-1", "status": "success", "started_at_ms": 1, "duration_ms": 0.5,
           "namespace": "default", "caller": {"worker_name": "secrets"},
           "output": {"name": "FCM_SERVICE_ACCOUNT", "ref": FCM_ACCOUNT_REF, "action": "rotated",
                      "fingerprint": "00ff", "updated_at": "2026-12-13T19:00:00Z"}});
    let mut unknown = envelope.clone();
    unknown["output"]["value"] = json!("leak");
    let refused = worker.invoke("push::on-secret-change", unknown).await;
    assert!(refused["error"].is_object(), "a closed envelope: {refused}");
    assert_eq!(worker.resolves.load(Ordering::SeqCst), 1, "nothing evicted");
    let changed = worker.invoke("push::on-secret-change", envelope).await;
    assert_eq!(changed["result"]["evicted"], true);
    let sent = worker.invoke("push::fcm::send", fcm_send()).await;
    assert_eq!(sent["result"]["outcome"], "sent");
    assert_eq!(
        worker.resolves.load(Ordering::SeqCst),
        2,
        "read again after the change"
    );

    let status = worker.invoke("push::status", json!({})).await;
    assert_eq!(
        status["result"]["fcm"],
        json!({"configured": true, "token_age_s": 0})
    );
    // Everything the worker put on the bus: no access token, no key.
    let sent_frames = worker
        .engine
        .seen()
        .iter()
        .map(Value::to_string)
        .collect::<String>();
    for secret in [
        "ya29.test-access-token",
        "PRIVATE KEY",
        &service_account().private_pem[40..80],
    ] {
        assert!(
            !sent_frames.contains(secret),
            "{secret} must not reach the bus"
        );
    }
    worker.stop().await;
    server.verify().await;
}

#[tokio::test]
async fn a_configuration_change_switches_modes_and_a_bad_one_is_ignored() {
    let worker = Worker::start(json!({"mode": "live"})).await;
    let reload = configuration::register_config_observer(
        &worker.iii,
        worker.push.clone(),
        worker.mock.clone(),
    );
    reload.run().await;
    assert!(!worker.mock.is_registered());

    *worker.stored.lock().unwrap() = json!({"mode": "mock"});
    let ack = worker
        .invoke("push::on-config-change", json!({"id": "push"}))
        .await;
    assert_eq!(ack["result"]["ok"], true);
    assert_eq!(worker.push.mode(), push::types::Mode::Mock);
    worker.engine.registered("push::mock::sent").await;

    *worker.stored.lock().unwrap() = json!({"mode": "mock", "apns": {"team_id": "T", "key_id": "K",
                                                                    "key": "-----BEGIN PRIVATE KEY-----"}});
    worker
        .invoke("push::on-config-change", json!({"id": "push"}))
        .await;
    assert_eq!(
        worker.push.mode(),
        push::types::Mode::Mock,
        "an invalid value keeps the previous one"
    );
    let status = worker.invoke("push::status", json!({})).await;
    assert_eq!(status["result"]["apns"]["configured"], false);

    *worker.stored.lock().unwrap() = json!({"mode": "live"});
    worker
        .invoke("push::on-config-change", json!({"id": "push"}))
        .await;
    worker
        .engine
        .find(|f| f["type"] == "unregisterfunction" && f["id"] == "push::mock::sent")
        .await;
    assert_eq!(worker.push.mode(), push::types::Mode::Live);
    worker.stop().await;
}
