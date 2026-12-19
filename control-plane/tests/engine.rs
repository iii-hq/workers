//! The worker against a live engine: `status`, `activities::list`,
//! `ui-content`, the configuration identity, and the answers a later phase
//! has not built yet. Connect-or-skip like the other workers' e2e tests: set
//! `III_ENGINE_WS_URL` (default `ws://127.0.0.1:49134`); `III_E2E_REQUIRE=1`
//! makes a missing engine a failure.

use std::sync::Arc;
use std::time::Duration;

use iii_activity::admission::{
    AdmissionActivity, AdmissionRequest, Decision, request_with_timeout,
};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

fn url() -> String {
    std::env::var("III_ENGINE_WS_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into())
}

async fn connect(name: &str) -> Option<Arc<IIIClient>> {
    let iii = Arc::new(register_worker(
        &url(),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let probe = CallRequest {
            function_id: "engine::workers::list".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(800),
        };
        if iii.call(probe).await.is_ok() {
            return Some(iii);
        }
    }
    if std::env::var("III_E2E_REQUIRE").is_ok() {
        panic!("no iii engine at {}", url());
    }
    eprintln!("[skip] no iii engine at {}", url());
    None
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(5000),
    })
    .await
}

#[tokio::test]
async fn the_skeleton_answers_status_list_ui_and_refuses_what_is_not_built() {
    let Some(iii) = connect("control-plane").await else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let _booted = iii_control_plane::boot::start(iii.clone(), data.path())
        .await
        .expect("the worker starts");
    let caller = connect("test-caller").await.expect("second connection");

    // status: the reference function of the callers' checks.
    let status = call(&caller, "control-plane::status", json!({}))
        .await
        .unwrap();
    assert_eq!(status["state"], "ready");
    assert_eq!(status["machine_id"].as_str().unwrap().len(), 36);
    assert_eq!(status["schema_version"], 1);
    // The only activities are the workers the engine runs (internal provider).
    assert!(status["activities_active"].as_u64().unwrap() >= 1);

    // The inventory is empty and says it is ready.
    let list = call(&caller, "control-plane::activities::list", json!({}))
        .await
        .unwrap();
    assert!(
        list["activities"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["kind"] == "worker.instance"),
        "only the engine's workers: {list}"
    );
    assert_eq!(list["cursor"], Value::Null);
    assert_eq!(list["status"], "ready");

    // The console page and the configuration identity.
    let page = call(
        &caller,
        "control-plane::ui-content",
        json!({ "path": "control-plane/page.js" }),
    )
    .await
    .unwrap();
    assert!(page["content"].as_str().unwrap().contains("export"));
    assert!(
        page["content_type"]
            .as_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    let identity = call(&caller, "control-plane::configuration-id", json!({}))
        .await
        .unwrap();
    assert_eq!(identity["id"], "control-plane");

    // Policies are the defaults: no limit, notify only.
    let policies = call(&caller, "control-plane::policies::get", json!({}))
        .await
        .unwrap();
    assert_eq!(policies["effective"]["contract"], 1);
    assert_eq!(policies["effective"]["budgets"]["projects"], json!({}));

    // Read functions of later phases answer a correct empty shape.
    let attention = call(&caller, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    assert_eq!(attention["open_count"], 0);
    let providers = call(&caller, "control-plane::providers::list", json!({}))
        .await
        .unwrap();
    let names: Vec<&str> = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["provider"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["engine"]);
    let federation = call(&caller, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    assert_eq!(federation["sharing"], false);
    assert_eq!(federation["remote_commands"], "off");

    // Command and remote paths refuse with not_ready.
    let refused = call(
        &caller,
        "control-plane::remote::execute",
        json!({ "command": {} }),
    )
    .await;
    assert!(
        matches!(&refused, Err(Error::Remote { code, .. }) if code == "not_ready"),
        "{refused:?}"
    );

    // Admission is not built: a provider's client reads that as `unavailable`.
    let decision = request_with_timeout(
        &caller,
        AdmissionRequest::new(AdmissionActivity {
            provider: "shell".into(),
            kind: "shell.job".into(),
            external_id: "job-1".into(),
            command_name: Some("cargo".into()),
            subcommand: Some("build".into()),
        }),
        Duration::from_secs(2),
    )
    .await;
    assert_eq!(decision.decision, Decision::Unavailable);

    iii.shutdown_async().await;
    caller.shutdown_async().await;
}
