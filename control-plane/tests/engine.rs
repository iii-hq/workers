//! A machine that just started, against a live engine: what each read answers before there is
//! anything to show, the Console page and the configuration identity. Commands, admission and the
//! remote path have suites of their own.

mod common;

use common::*;
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
async fn a_new_machine_answers_its_reads_with_nothing_to_show() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, &root.path().join("data"));
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let read = async |function: &str, payload: Value| {
        call(&caller, &format!("control-plane::{function}"), payload)
            .await
            .unwrap_or_else(|error| panic!("{function}: {error}"))
    };

    let status = read("status", json!({})).await;
    assert_eq!(status["machine_id"].as_str().unwrap().len(), 36);
    assert!(status["schema_version"].as_u64().unwrap() >= 1, "{status}");
    // The only activities are the workers the engine runs (internal provider).
    assert!(status["activities_active"].as_u64().unwrap() >= 1);
    let list = read("activities::list", json!({})).await;
    assert!(
        list["activities"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["kind"] == "worker.instance"),
        "only the engine's workers: {list}"
    );
    assert_eq!(
        (&list["cursor"], &list["status"]),
        (&Value::Null, &json!("ready"))
    );

    // The Console page and the configuration identity.
    let page = read("ui-content", json!({ "path": "control-plane/page.js" })).await;
    assert!(page["content"].as_str().unwrap().contains("export"));
    let kind = page["content_type"].as_str().unwrap();
    assert!(kind.starts_with("text/javascript"), "{kind}");
    let identity = read("configuration-id", json!({})).await;
    assert_eq!(identity["id"], "control-plane");

    // The defaults: no limit, nothing leaves this machine, nothing waits.
    let policies = read("policies::get", json!({})).await;
    assert_eq!(policies["effective"]["contract"], 1);
    assert_eq!(policies["effective"]["budgets"]["projects"], json!({}));
    let federation = read("federation::get", json!({})).await;
    assert_eq!(federation["sharing"], false);
    assert_eq!(federation["remote_commands"], "off");
    let attention = read("attention::list", json!({})).await;
    assert_eq!(attention["open_count"], 0);
    let providers = read("providers::list", json!({})).await;
    let names: Vec<&Value> = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["provider"])
        .collect();
    assert_eq!(names, ["engine", "messages"], "only its own two");
}
