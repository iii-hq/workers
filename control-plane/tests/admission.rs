//! Phase 6 against a live engine, with a provider shaped like the ide and the
//! harness: the order of the decision, the queue, `admit` when room appears,
//! "allow this time" for the daily cost, and the policies' validation.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, Handlers, KindManifest, ProviderManifest,
    ProviderRuntime, SnapshotPage,
};
use iii_control_plane::config::{PolicyConfig, config_id};
use iii_sdk::{CallRequest, Error, IIIClient};
use serde_json::{Value, json};

async fn set_policy(iii: &IIIClient, mutate: impl FnOnce(&mut Value)) {
    let mut value = PolicyConfig::default().to_json();
    mutate(&mut value);
    iii.call(
        CallRequest {
            function_id: "configuration::set".into(),
            payload: json!({ "id": config_id(), "value": value }),
            action: None,
            timeout_ms: Some(10_000),
        }
        .namespace("default"),
    )
    .await
    .expect("the policy is stored");
}

fn ask(external: &str, kind: &str, command: Option<&str>) -> Value {
    json!({
        "activity": { "provider": "shell", "kind": kind, "external_id": external,
                      "command_name": command, "subcommand": command.map(|_| "build") },
        "context": { "project_id": "p1", "session_id": "agent-1" },
    })
}

/// Asks until the answer is `decision` (the policy is read a moment after it
/// is stored); a lease that was not the one wanted is given back first.
async fn request_until(caller: &IIIClient, payload: Value, decision: &str) -> Value {
    until(10, || async {
        let r = request(caller, payload.clone()).await;
        if r["decision"] == decision {
            return Some(r);
        }
        let _ = call(
            caller,
            "control-plane::resources::release",
            json!({ "lease_id": r["lease_id"] }),
        )
        .await;
        None
    })
    .await
    .unwrap_or_else(|| panic!("never got {decision}"))
}

async fn request(caller: &IIIClient, payload: Value) -> Value {
    call(caller, "control-plane::resources::request", payload)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_queue_admits_in_order_and_a_person_allows_the_cost_once() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let worker = connect(&engine.url, "shell-worker").await;
    let admitted: Arc<Mutex<Vec<CommandRequest>>> = Arc::default();
    let seen = admitted.clone();
    let manifest = ProviderManifest::new("shell", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]))
        .kind(KindManifest::new("agent.session", "Agent session").capabilities(["stop"]));
    let handlers = Handlers::new(|_| async {
        Ok::<_, Error>(SnapshotPage {
            activities: Vec::<ActivityRecord>::new(),
            attention: vec![],
            cursor: None,
        })
    })
    .command(move |req: CommandRequest| {
        seen.lock().unwrap().push(req);
        async { Ok::<_, Error>(CommandResponse::completed()) }
    });
    let _runtime = ProviderRuntime::register(&worker, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;

    // No limits: everything is granted.
    let free = request(&caller, ask("free", "shell.job", Some("cargo"))).await;
    assert_eq!(free["decision"], "granted", "{free}");
    call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": free["lease_id"] }),
    )
    .await
    .unwrap();

    // One build at a time.
    set_policy(&worker, |v| {
        v["budgets"]["machine"]["max_concurrent"] = json!({ "build": 1 });
    })
    .await;
    let first = request_until(&caller, ask("b1", "shell.job", Some("cargo")), "granted").await;
    let second = request_until(&caller, ask("b2", "shell.job", Some("cargo")), "queued").await;
    assert_eq!(second["reason"], "class_limit");
    assert_eq!(second["position"], 1);
    // Asking again returns the same lease: a retry does not queue twice.
    let again = request(&caller, ask("b2", "shell.job", Some("cargo"))).await;
    assert_eq!(again["lease_id"], second["lease_id"]);
    let held = call(&caller, "control-plane::resources::reservations", json!({}))
        .await
        .unwrap();
    assert_eq!(held["leases"].as_array().unwrap().len(), 2);

    // The first one ends: the second is admitted, and its provider is told.
    let released = call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": first["lease_id"] }),
    )
    .await
    .unwrap();
    assert_eq!(released["released"], true);
    let told = until(10, || async {
        admitted
            .lock()
            .unwrap()
            .iter()
            .find(|c| c.action == "admit")
            .cloned()
    })
    .await
    .expect("the provider is told to admit");
    assert_eq!(
        told.lease_id,
        second["lease_id"].as_str().map(str::to_owned)
    );
    assert_eq!(told.activity_id, "default:shell:shell.job:b2");
    // Releasing twice is harmless.
    let twice = call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": first["lease_id"] }),
    )
    .await
    .unwrap();
    assert_eq!(twice["released"], false);
    call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": second["lease_id"] }),
    )
    .await
    .unwrap();

    // A sub-agent against the project's limit; no command name needed.
    set_policy(&worker, |v| {
        v["budgets"]["projects"] = json!({ "p1": { "max_concurrent_agents": 0 } });
    })
    .await;
    let spawn = request_until(&caller, ask("spawn-1", "agent.session", None), "queued").await;
    assert_eq!(spawn["reason"], "project_limit");
    call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": spawn["lease_id"] }),
    )
    .await
    .unwrap();

    // The daily cost: a person decides. The harness gives the lease back at
    // once; the answer is for its next try.
    set_policy(&worker, |v| {
        v["budgets"]["projects"] = json!({ "p1": { "daily_cost_usd": 0.0 } });
    })
    .await;
    let held = request_until(
        &caller,
        ask("spawn-2", "agent.session", None),
        "requires_approval",
    )
    .await;
    assert_eq!(held["reason"], "daily_cost");
    let item = held["attention_id"].as_str().unwrap().to_owned();
    call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": held["lease_id"] }),
    )
    .await
    .unwrap();
    let shown = call(
        &caller,
        "control-plane::attention::get",
        json!({ "item_id": item }),
    )
    .await
    .unwrap();
    assert_eq!(shown["kind"], "approval");
    assert_eq!(shown["state"], "open");
    let answered = call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": item, "action_id": "approve" }),
    )
    .await
    .unwrap();
    assert_eq!(answered["status"], "completed", "{answered}");
    let next = request(&caller, ask("spawn-3", "agent.session", None)).await;
    assert_eq!(
        next["decision"], "granted",
        "once, after it was allowed: {next}"
    );
    let after = request(&caller, ask("spawn-4", "agent.session", None)).await;
    assert_eq!(
        after["decision"], "requires_approval",
        "it was allowed only once"
    );
    // The machine's own limit holds work of no project too, and is allowed the same way (D-334).
    set_policy(&worker, |v| {
        v["budgets"]["projects"] = json!({});
        v["budgets"]["machine"]["daily_cost_usd"] = json!(0.0);
    })
    .await;
    let none = |id: &str| {
        let mut wanted = ask(id, "agent.session", None);
        wanted["context"]["project_id"] = Value::Null;
        wanted
    };
    let held = request_until(&caller, none("spawn-5"), "requires_approval").await;
    assert_eq!(held["reason"], "machine_daily_cost");
    call(
        &caller,
        "control-plane::resources::release",
        json!({ "lease_id": held["lease_id"] }),
    )
    .await
    .unwrap();
    let shown = call(
        &caller,
        "control-plane::attention::get",
        json!({ "item_id": held["attention_id"] }),
    )
    .await
    .unwrap();
    assert_eq!(shown["title"], "The machine reached its daily cost limit");
    call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": held["attention_id"], "action_id": "approve" }),
    )
    .await
    .unwrap();
    let next = request(&caller, none("spawn-6")).await;
    assert_eq!(next["decision"], "granted", "{next}");
    let after = request(&caller, none("spawn-7")).await;
    assert_eq!(after["decision"], "requires_approval", "{after}");
    let summary = call(&caller, "control-plane::resources::summary", json!({}))
        .await
        .unwrap();
    assert_eq!(summary["cost_today"]["limit_usd"], 0.0, "{summary}");
    // A person at the keyboard is never held.
    let person = request(
        &caller,
        json!({ "activity": { "provider": "shell", "kind": "shell.job", "external_id": "me",
                              "command_name": "cargo", "subcommand": "build" },
                "context": { "project_id": "p1" } }),
    )
    .await;
    assert_eq!(person["decision"], "granted");
}

/// The machine reads its providers again all the time: that is no use of a tab.
#[tokio::test]
async fn a_tab_nobody_uses_is_told_of_and_one_in_use_is_not() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let worker = connect(&engine.url, "browser-worker").await;
    let manifest = ProviderManifest::new("browser", "1.0.0")
        .kind(KindManifest::new("browser.session", "Browser tab").capabilities(["close"]));
    let tab = |id: &str, used: i64| {
        let mut tab = ActivityRecord::new("default", "browser", "browser.session", id, id);
        tab.last_seen_at = used;
        tab
    };
    let handlers = Handlers::new(move |_| async move {
        let now = iii_activity::now_ms();
        Ok::<_, Error>(SnapshotPage {
            activities: vec![tab("left", now - 3_600_000), tab("used", now)],
            ..SnapshotPage::default()
        })
    });
    let _tabs = ProviderRuntime::register(&worker, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let mut plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    set_policy(&worker, |v| {
        v["reconcile"]["safety_interval_s"] = json!(1);
        v["budgets"]["kinds"]["browser.session"] = json!({ "idle_timeout_s": 1800 });
    })
    .await;
    plane.restart();
    wait_ready(&caller).await;
    let said = || async {
        let list = call(&caller, "control-plane::attention::list", json!({})).await;
        let items = list.unwrap()["items"].as_array().cloned();
        items.filter(|items| !items.is_empty())
    };
    let items = until(10, said).await.expect("the person is asked");
    let of: Vec<_> = items.iter().map(|i| &i["activity_id"]).collect();
    assert_eq!(of, ["default:browser:browser.session:left"], "{items:?}");
}

#[tokio::test]
async fn a_policy_that_could_never_work_is_not_applied() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let worker = connect(&engine.url, "cfg-worker").await;
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    set_policy(&worker, |v| {
        v["policies"] = json!([{ "when": "failed", "kinds": ["workflow.run"], "do": "stop" }]);
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let policies = call(&caller, "control-plane::policies::get", json!({}))
        .await
        .unwrap();
    let rules = policies["effective"]["policies"].as_array().unwrap();
    assert!(
        rules.iter().all(|r| r["do"] != "stop"),
        "the refused rule is not in force: {policies}"
    );
}
