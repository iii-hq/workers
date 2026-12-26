//! The attention channel through an isolated real engine (`III_ENGINE_BIN`, on
//! an ephemeral 127.0.0.1 port; the test skips when it is not set): both
//! `email::attention::*` functions answer only the control plane (the worker
//! that registers `control-plane::status`), and the configured address and an
//! answer reach `control-plane::channels::pair` and `reply` in the documented shapes.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use email::attention;
use email::config::{AccountConfig, ImapConfig, Provider, SmtpConfig, WorkerConfig};
use email::events::Event;
use email::events::auth::Authentication;
use iii_activity::channel::PairedBy;
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

struct RealEngine {
    child: Child,
    url: String,
    _root: tempfile::TempDir,
}

impl RealEngine {
    async fn start() -> Option<Self> {
        let binary = PathBuf::from(std::env::var_os("III_ENGINE_BIN")?);
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("engine.yaml");
        std::fs::write(
            &config,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        let child = Command::new(binary)
            .args(["--no-update-check", "--config"])
            .arg(&config)
            .current_dir(root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            url: format!("ws://127.0.0.1:{port}"),
            _root: root,
        };
        let probe = engine.client("engine-probe").await;
        tokio::time::timeout(Duration::from_secs(30), async {
            while call(&probe, "engine::functions::list", json!({}))
                .await
                .is_err()
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the engine answers");
        probe.shutdown_async().await;
        Some(engine)
    }

    async fn client(&self, name: &str) -> Arc<IIIClient> {
        let iii = register_worker(
            &self.url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: name.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            while iii.get_connection_state() != IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("connected to the engine");
        Arc::new(iii)
    }
}

impl Drop for RealEngine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, iii_sdk::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

fn config() -> email::configuration::ConfigCell {
    let mut cfg = WorkerConfig::default();
    cfg.accounts.insert(
        "notify".into(),
        AccountConfig {
            provider: Provider::Imap,
            from: "iii <iii@mail.example.com>".into(),
            smtp: Some(SmtpConfig {
                host: "127.0.0.1".into(),
                port: 1,
                starttls: false,
                username: Some("u".into()),
                password: Some("p".into()),
            }),
            imap: Some(ImapConfig {
                host: "127.0.0.1".into(),
                port: 1,
                tls: false,
                folders: vec!["INBOX".into()],
                sent_folder: None,
                username: Some("u".into()),
                password: Some("p".into()),
            }),
        },
    );
    Arc::new(RwLock::new(Arc::new(cfg)))
}

fn deliver_payload() -> Value {
    json!({
        "item": {
            "contract": 1, "item_ref": "r_abc123", "machine": "Work laptop", "project": null,
            "kind": "approval", "severity": "warning", "who": "Agent session",
            "function_id": "github::pr::create",
            "actions": [{"id": "approve", "label": "Approve"}, {"id": "deny", "label": "Deny"}],
            "created_at": 1
        },
        "to": {"sender_id": "ana@example.org"}
    })
}

fn is_forbidden(result: Result<Value, iii_sdk::Error>) -> bool {
    matches!(&result, Err(error) if error.to_string().contains("FORBIDDEN"))
}

fn pass(domain: &str) -> Authentication {
    Authentication {
        dkim: "pass".into(),
        domain: Some(domain.into()),
        aligned: true,
    }
}

fn mail(in_reply_to: &[&str], body: &str, authentication: Authentication) -> Event {
    Event {
        account: "notify".into(),
        folder: "INBOX".into(),
        uid: 1,
        message_id: Some("<m1@client.example.org>".into()),
        from: Some("Ana@Example.org".into()),
        subject: Some("hello".into()),
        snippet: None,
        ts: None,
        authentication,
        in_reply_to: in_reply_to.iter().map(|s| s.to_string()).collect(),
        body_head: body.into(),
        envelope: Default::default(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_control_plane_may_deliver_or_withdraw() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("III_ENGINE_BIN is not set; skipping");
        return;
    };
    let email_worker = engine.client("email").await;
    let cell = config();
    let _attention = attention::register(&email_worker, &cell);

    let stranger = engine.client("stranger").await;
    let withdraw = json!({"item_ref": "r_abc123", "outcome": "closed", "where": "console"});
    assert!(is_forbidden(
        call(&stranger, "email::attention::deliver", deliver_payload()).await
    ));
    assert!(is_forbidden(
        call(&stranger, "email::attention::withdraw", withdraw.clone()).await
    ));

    // A worker that only borrows the name is not the control plane.
    let impostor = engine.client("control-plane").await;
    assert!(is_forbidden(
        call(&impostor, "email::attention::deliver", deliver_payload()).await
    ));
    impostor.shutdown_async().await;

    let control_plane = engine.client("control-plane").await;
    control_plane.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({"ok": true}))),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = call(
        &control_plane,
        "email::attention::deliver",
        deliver_payload(),
    )
    .await
    .expect("the control plane may deliver");
    assert_eq!(
        answer["delivered"], false,
        "nothing listens on the SMTP port"
    );
    assert_eq!(answer["reason"], "send_failed");
    call(&control_plane, "email::attention::withdraw", withdraw)
        .await
        .expect("the control plane may withdraw");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_configured_address_and_an_answer_reach_the_control_plane_in_the_documented_shapes() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("III_ENGINE_BIN is not set; skipping");
        return;
    };
    let email_worker = engine.client("email").await;
    let cell = config();
    let attention = attention::register(&email_worker, &cell);

    let control_plane = engine.client("control-plane").await;
    let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    for (id, answer) in [
        (
            "control-plane::channels::pair",
            json!({"paired": true, "machine_name": "Work laptop"}),
        ),
        (
            "control-plane::channels::reply",
            json!({"result": "refused", "reason": "not_open"}),
        ),
    ] {
        let seen = seen.clone();
        control_plane.register_function(
            id,
            RegisterFunction::new(move |input: Value| {
                seen.lock().unwrap().push((id.to_owned(), input));
                Ok::<_, iii_sdk::Error>(answer.clone())
            }),
        );
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert!(attention.announce(PairedBy::Config).await);
    attention
        .on_mail(&mail(
            &["r_abc123.iii@mail.example.com"],
            "deny",
            pass("example.org"),
        ))
        .await
        .unwrap();
    attention
        .on_mail(&mail(
            &["r_abc123.iii@mail.example.com"],
            "approve",
            Authentication::default(),
        ))
        .await
        .unwrap();

    let calls = seen;
    let mut seen = calls.lock().unwrap().clone();
    for (_, input) in seen.iter_mut() {
        // The engine stamps the caller's id on a payload.
        input.as_object_mut().unwrap().remove("_caller_worker_id");
    }
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].0, "control-plane::channels::pair");
    assert_eq!(
        seen[0].1,
        json!({"channel": "email",
               "sender": {"id": "iii@mail.example.com", "label": "iii (iii@mail.example.com)"},
               "by": "config"})
    );
    assert_eq!(
        seen[1].1,
        json!({"channel": "email", "item_ref": "r_abc123", "action_id": "deny",
               "sender": {"id": "ana@example.org", "verified": true, "label": "ana@example.org"},
               "given_in": "ana@example.org"})
    );
    assert_eq!(seen[2].1["sender"]["verified"], false);
    assert_eq!(seen[2].1["sender"]["label"], "ana@example.org");
    drop(seen);

    // The person connects it again in the Console: it says where it sends.
    control_plane.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({"ok": true}))),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let connect = "email::attention::connect";
    call(&control_plane, connect, json!({"connected": false}))
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), 3);
    call(&control_plane, connect, json!({"connected": true}))
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap()[3].1["by"], "request");
}
