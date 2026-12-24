//! Phase 2 against a live engine: preview, execute, idempotency, stale
//! previews, the agent's tree and the approval it needs outside it, the audit
//! and the settle of a command the provider does not carry out.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::*;
use iii_activity::testing::FakeProvider;
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, ExecutionContext, Handlers, KindManifest,
    ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, with_context,
};
use iii_sdk::{Error, RegisterFunction};
use serde_json::{Value, json};

#[tokio::test]
async fn projects_read_before_the_harness_is_up_are_named_once_it_answers() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    // At boot the Activity page can ask before the harness is up.
    let early = call(&caller, "control-plane::projects::list", json!({}))
        .await
        .unwrap();
    assert_eq!(early["projects"], json!([]));
    // The harness comes up later and its projects did not change, so it says nothing.
    let harness = connect(&engine.url, "harness-fake").await;
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "projects": [{ "id": "p1", "name": "Loja" }] }))
        }),
    );
    let named = until(10, || async {
        let list = call(&caller, "control-plane::projects::list", json!({}))
            .await
            .ok()?;
        list["projects"]
            .as_array()?
            .iter()
            .any(|p| p["id"] == "p1" && p["name"] == "Loja")
            .then_some(())
    })
    .await;
    assert!(
        named.is_some(),
        "a read that failed is not kept: the next one finds the harness's projects"
    );
}

#[tokio::test]
async fn a_person_previews_executes_and_the_audit_remembers() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 3);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let ids = fake.external_ids();
    let target = id_of("fake", &ids[0]);

    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": target } }),
    )
    .await
    .unwrap();
    assert_eq!(preview["counts"]["will_apply"], 1);
    assert_eq!(preview["requires_approval"], false);
    assert!(preview["memory_in_use_bytes"].is_null());

    let executed = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "k1" }),
    )
    .await
    .unwrap();
    assert_eq!(executed["status"], "completed", "{executed}");
    let again = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "k1" }),
    )
    .await
    .unwrap();
    assert_eq!(
        again["command_id"], executed["command_id"],
        "the same key is the same command"
    );

    // The provider stopped it and said so by event.
    let _stopped = until(5, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": target }),
        )
        .await
        .ok()?;
        (got["activity"]["observed_state"] == "stopped").then_some(got)
    })
    .await
    .expect("the stop arrives as an event");
    assert_eq!(list(&caller, "fake", "active").await.len(), 2);

    // Audit: the command, and a `command` entry in the history of the activity.
    let audit = call(
        &caller,
        "control-plane::commands::list",
        json!({ "origin": "local" }),
    )
    .await
    .unwrap();
    assert_eq!(audit["commands"][0]["command_id"], executed["command_id"]);
    assert_eq!(audit["commands"][0]["results"][0]["status"], "completed");
    let history = call(
        &caller,
        "control-plane::activities::history",
        json!({ "activity_id": target, "types": ["command"] }),
    )
    .await
    .unwrap();
    assert_eq!(history["entries"].as_array().unwrap().len(), 1);

    // A plan that changed between preview and execute is not run.
    let victim = id_of("fake", &ids[1]);
    let user = id_of("fake", &ids[2]);
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": victim } }),
    )
    .await
    .unwrap();
    call(
        &caller,
        "control-plane::relations::add",
        json!({ "source_id": user, "target_id": victim, "relation": "uses" }),
    )
    .await
    .unwrap();
    let stale = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "k2" }),
    )
    .await
    .unwrap();
    assert_eq!(stale["status"], "preview_stale");
    assert_eq!(
        stale["preview"]["counts"]["kept_shared"], 1,
        "now someone outside uses it"
    );
    assert_eq!(stale["preview"]["counts"]["will_apply"], 0);
    assert_eq!(
        list(&caller, "fake", "active").await.len(),
        2,
        "nothing ran"
    );

    // An agent sends the preview alone, and it is still one command (D-220).
    let alone = json!({ "preview_id": stale["preview"]["preview_id"] });
    let first = call(&caller, "control-plane::commands::execute", alone.clone())
        .await
        .unwrap();
    let again = call(&caller, "control-plane::commands::execute", alone)
        .await
        .unwrap();
    assert!(first["command_id"].is_string(), "{first}");
    assert_eq!(again["command_id"], first["command_id"]);

    // Another person's preview and an unknown one are refused.
    let missing = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": "pv_nope", "idempotency_key": "k3" }),
    )
    .await;
    assert!(
        matches!(&missing, Err(Error::Remote { code, .. }) if code == "not_found"),
        "{missing:?}"
    );
}

/// A provider with an agent session, its job, and a job of nobody's.
struct Agents {
    runtime: ProviderRuntime,
    records: Arc<Mutex<BTreeMap<String, ActivityRecord>>>,
}

fn agents(client: &iii_sdk::IIIClient) -> Agents {
    let records: Arc<Mutex<BTreeMap<String, ActivityRecord>>> = Arc::default();
    let slot: Arc<OnceLock<ProviderRuntime>> = Arc::default();
    let manifest = ProviderManifest::new("ag", "1.0.0")
        .kind(KindManifest::new("agent.session", "Agent session").capabilities(["stop"]))
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]))
        .kind(KindManifest::new("schedule", "Scheduled task").capabilities(["stop"]));
    let (snap, cmd) = (records.clone(), (records.clone(), slot.clone()));
    let handlers = Handlers::new(move |_req| {
        let snap = snap.clone();
        async move {
            let activities = snap.lock().unwrap().values().cloned().collect();
            Ok(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(move |req: CommandRequest| {
        let (records, slot) = cmd.clone();
        async move {
            let stopped = {
                let mut records = records.lock().unwrap();
                records.get_mut(&req.external_id).map(|r| {
                    r.observed_state = ObservedState::Stopped;
                    r.capabilities.clear();
                    r.clone()
                })
            };
            if let (Some(record), Some(runtime)) = (stopped, slot.get()) {
                runtime.emit_upsert(record).await;
            }
            Ok::<_, Error>(CommandResponse::completed())
        }
    });
    let runtime = ProviderRuntime::register(client, manifest, handlers);
    let _ = slot.set(runtime.clone());
    Agents { runtime, records }
}

impl Agents {
    async fn add(
        &self,
        kind: &str,
        external_id: &str,
        parent: Option<&str>,
        session: Option<&str>,
    ) {
        let mut record = ActivityRecord::new("default", "ag", kind, external_id, external_id);
        record.capabilities = vec!["stop".into()];
        record.context.project_id = Some("p1".into());
        record.context.session_id = session.map(str::to_owned);
        record.parent_id = parent.map(str::to_owned);
        self.records
            .lock()
            .unwrap()
            .insert(external_id.into(), record.clone());
        self.runtime.emit_upsert(record).await;
    }
}

fn session_context() -> ExecutionContext {
    ExecutionContext {
        session_id: Some("s1".into()),
        project_id: Some("p1".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn an_agent_acts_in_its_tree_and_needs_a_person_outside_it() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "agents-worker").await;
    let ag = agents(&client);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let session_id = iii_activity::activity_id("default", "ag", "agent.session", "s1");
    ag.add("agent.session", "s1", None, Some("s1")).await;
    ag.add("shell.job", "mine", Some(&session_id), None).await;
    ag.add("shell.job", "loose", None, None).await;
    let loose_id = iii_activity::activity_id("default", "ag", "shell.job", "loose");
    let mine_id = iii_activity::activity_id("default", "ag", "shell.job", "mine");
    until(5, || async {
        (list(&caller, "ag", "active").await.len() == 3).then_some(())
    })
    .await
    .expect("indexed");
    // The job under the session is owned by the agent.
    let mine = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": mine_id }),
    )
    .await
    .unwrap();
    assert_eq!(mine["activity"]["owner_type"], "agent");
    assert_eq!(mine["activity"]["project_id"], "p1");

    // As an agent: reads its project and infrastructure.
    let as_agent = |function: &'static str, payload: Value| {
        let caller = caller.clone();
        async move { with_context(&session_context(), call(&caller, function, payload)).await }
    };
    let seen = as_agent(
        "control-plane::activities::list",
        json!({ "filter": { "state": "all" } }),
    )
    .await
    .unwrap();
    let kinds: Vec<&str> = seen["activities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"shell.job") && kinds.contains(&"worker.instance"),
        "{kinds:?}"
    );

    // Inside its own tree: no approval.
    let preview = as_agent(
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": mine_id } }),
    )
    .await
    .unwrap();
    assert_eq!(preview["requires_approval"], false);
    let done = as_agent(
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "a1" }),
    )
    .await
    .unwrap();
    assert_eq!(done["status"], "completed", "{done}");

    // Outside it: awaiting approval, an item for the person, nothing ran.
    let preview = as_agent(
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": loose_id } }),
    )
    .await
    .unwrap();
    assert_eq!(preview["requires_approval"], true);
    let waiting = as_agent(
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "a2" }),
    )
    .await
    .unwrap();
    assert_eq!(waiting["status"], "awaiting_approval");
    let item = waiting["attention_id"].as_str().unwrap().to_owned();
    let open = call(&caller, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    assert_eq!(open["open_count"], 1);
    assert_eq!(open["items"][0]["kind"], "approval");
    // It says what it would stop; the whole list, as the preview had it, comes with the item alone.
    // The activity is what it would stop, and not who asks.
    let asked = &open["items"][0]["call"];
    let name = preview["will_apply"][0]["name"].as_str().unwrap();
    assert_eq!(asked["words"], format!("Stop “{name}”"), "{asked}");
    assert_eq!(asked["asked_by"], Value::Null);
    assert!(asked.get("will_apply").is_none(), "{asked}");
    let one = call(
        &caller,
        "control-plane::attention::get",
        json!({ "item_id": item }),
    )
    .await
    .unwrap();
    assert_eq!(one["call"]["will_apply"], preview["will_apply"]);
    assert_eq!(one["asked"], json!({ "undo": "unknown" }));
    // An agent reads that something waits, and not what a held call does.
    for (function, request) in [
        ("control-plane::attention::list", json!({})),
        ("control-plane::attention::get", json!({ "item_id": item })),
    ] {
        let read = as_agent(function, request).await.unwrap();
        let read = read["items"].get(0).unwrap_or(&read);
        assert_eq!(read["id"], item.as_str(), "{read}");
        assert!(read.get("call").is_none(), "{read}");
        assert!(read.get("asked").is_none(), "{read}");
    }
    // The same key returns the same waiting command.
    let repeat = as_agent(
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "a2" }),
    )
    .await
    .unwrap();
    assert_eq!(repeat["command_id"], waiting["command_id"]);

    // An agent cannot answer; a person can.
    let denied = as_agent(
        "control-plane::attention::respond",
        json!({ "item_id": item, "action_id": "approve" }),
    )
    .await;
    assert!(
        matches!(&denied, Err(Error::Remote { code, .. }) if code == "forbidden"),
        "{denied:?}"
    );
    let approved = call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": item, "action_id": "approve" }),
    )
    .await
    .unwrap();
    assert_eq!(approved["status"], "completed", "{approved}");
    let stopped = until(5, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": loose_id }),
        )
        .await
        .ok()?;
        (got["activity"]["observed_state"] == "stopped").then_some(())
    })
    .await;
    assert!(stopped.is_some());
    let open = call(&caller, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    assert_eq!(open["open_count"], 0);
}

/// D-77: the schedule a chat made exists only for its session, and goes with it, last. One that
/// was saved does not.
#[tokio::test]
async fn stopping_a_session_takes_its_own_schedule_along_and_no_saved_one() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "agents-worker").await;
    let ag = agents(&client);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let id =
        |kind: &str, external: &str| iii_activity::activity_id("default", "ag", kind, external);
    let session = id("agent.session", "s1");
    ag.add("agent.session", "s1", None, Some("s1")).await;
    ag.add("shell.job", "tests", Some(&session), None).await;
    ag.add("schedule", "poll", Some(&session), Some("s1")).await;
    ag.add("schedule", "backup", None, None).await;
    until(5, || async {
        (list(&caller, "ag", "active").await.len() == 4).then_some(())
    })
    .await
    .expect("indexed");

    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": session } }),
    )
    .await
    .unwrap();
    assert_eq!(preview["counts"]["will_apply"], 3, "{preview}");
    let done = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "s1" }),
    )
    .await
    .unwrap();
    let stopped: Vec<&str> = done["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["activity_id"].as_str().unwrap())
        .collect();
    let expected = [
        id("shell.job", "tests"),
        session.clone(),
        id("schedule", "poll"),
    ];
    assert_eq!(stopped, expected, "the schedule goes after its session");
    // The provider's own word that each one stopped comes after the answer.
    let left = until(5, || async {
        let left = list(&caller, "ag", "active").await;
        (left.len() == 1).then_some(left)
    })
    .await
    .expect("only the saved one is left");
    assert_eq!(left[0]["id"], id("schedule", "backup"));
}

/// A browser as the `browser` worker is: a tab only closes, and any other word is refused. The tab
/// `stuck` doesn't close.
fn tabs(client: &iii_sdk::IIIClient, parents: &[(&str, &str)]) -> ProviderRuntime {
    let tabs: Vec<ActivityRecord> = parents
        .iter()
        .map(|(tab, parent)| {
            let mut r = ActivityRecord::new("default", "browser", "browser.session", tab, *tab);
            r.capabilities = vec!["close".into()];
            r.context.project_id = Some("p1".into());
            r.parent_id = Some((*parent).to_owned());
            r
        })
        .collect();
    let slot: Arc<OnceLock<ProviderRuntime>> = Arc::default();
    let (snap, cmd) = (tabs.clone(), (tabs, slot.clone()));
    let manifest = ProviderManifest::new("browser", "1.0.0")
        .kind(KindManifest::new("browser.session", "Browser session").capabilities(["close"]));
    let handlers = Handlers::new(move |_req| {
        let activities = snap.clone();
        async move {
            Ok(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(move |req: CommandRequest| {
        let (tabs, slot) = cmd.clone();
        async move {
            if req.action != "close" {
                return Ok::<_, Error>(CommandResponse::refused(
                    "unsupported_action",
                    "a browser session can only be closed",
                ));
            }
            if req.external_id == "stuck" {
                return Ok(CommandResponse::refused("page_busy", "the page is busy"));
            }
            let tab = tabs.iter().find(|t| t.external_id == req.external_id);
            if let (Some(tab), Some(runtime)) = (tab, slot.get()) {
                let mut closed = tab.clone();
                closed.observed_state = ObservedState::Stopped;
                closed.capabilities.clear();
                runtime.emit_upsert(closed).await;
            }
            Ok(CommandResponse::completed())
        }
    });
    let runtime = ProviderRuntime::register(client, manifest, handlers);
    let _ = slot.set(runtime.clone());
    runtime
}

/// D-97: the preview counted the browser session in "will stop", the browser refused the word
/// `stop`, and nothing said which one went on.
#[tokio::test]
async fn stopping_a_session_closes_its_browser_and_what_goes_on_is_named() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let session = |s: &str| iii_activity::activity_id("default", "ag", "agent.session", s);
    let client = connect(&engine.url, "agents-worker").await;
    let ag = agents(&client);
    let browser = connect(&engine.url, "browser-worker").await;
    let _tabs = tabs(
        &browser,
        &[("loja-api", &session("s1")), ("stuck", &session("s2"))],
    );
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    ag.add("agent.session", "s1", None, Some("s1")).await;
    ag.add("agent.session", "s2", None, Some("s2")).await;
    until(10, || async {
        let held = list(&caller, "ag", "active").await.len()
            + list(&caller, "browser", "active").await.len();
        (held == 4).then_some(())
    })
    .await
    .expect("indexed");
    let stop = async |s: &str| {
        let preview = call(
            &caller,
            "control-plane::commands::preview",
            json!({ "action": "stop", "target": { "activity_id": session(s) } }),
        )
        .await
        .unwrap();
        assert_eq!(preview["counts"]["will_apply"], 2, "{preview}");
        call(
            &caller,
            "control-plane::commands::execute",
            json!({ "preview_id": preview["preview_id"], "idempotency_key": s }),
        )
        .await
        .unwrap()
    };
    let done = stop("s1").await;
    assert_eq!(done["status"], "completed", "{done}");
    until(5, || async {
        let open = list(&caller, "browser", "active").await;
        (open.len() == 1 && open[0]["name"] == "stuck").then_some(())
    })
    .await
    .expect("the browser closed with the session that opened it");

    let done = stop("s2").await;
    assert_eq!(done["status"], "partial", "{done}");
    let went_on = done["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["status"] == "refused")
        .unwrap();
    assert_eq!(went_on["reason"], "page_busy", "{done}");
    assert_eq!(went_on["name"], "stuck", "{done}");
}

#[tokio::test]
async fn a_command_the_provider_does_not_carry_out_is_flagged_after_the_settle_time() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "stubborn-worker").await;
    let manifest = ProviderManifest::new("stub", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]));
    let record = {
        let mut r = ActivityRecord::new("default", "stub", "shell.job", "j1", "j1");
        r.capabilities = vec!["stop".into()];
        r
    };
    let snapshot = record.clone();
    let handlers = Handlers::new(move |_req| {
        let snapshot = snapshot.clone();
        async move {
            Ok(SnapshotPage {
                activities: vec![snapshot],
                attention: vec![],
                cursor: None,
            })
        }
    })
    // It says completed and does nothing.
    .command(|_req: CommandRequest| async { Ok::<_, Error>(CommandResponse::completed()) });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    // A short settle time through the configuration entry's defaults is not
    // reachable here; the default is 30 s, so the check runs for that long.
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let id = iii_activity::activity_id("default", "stub", "shell.job", "j1");
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": id } }),
    )
    .await
    .unwrap();
    call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "s1" }),
    )
    .await
    .unwrap();
    let flagged = until(45, || async {
        let items = call(&caller, "control-plane::attention::list", json!({}))
            .await
            .ok()?;
        items["items"]
            .as_array()?
            .iter()
            .find(|i| i["kind"] == "failure")
            .cloned()
    })
    .await
    .expect("a failure item after the settle time");
    assert!(flagged["title"].as_str().unwrap().ends_with("did not stop"));
    let got = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    assert_eq!(got["activity"]["health"], "degraded");
    let did_not = &got["activity"]["did_not"];
    assert_eq!(
        (&did_not["action"], &did_not["item_id"]),
        (&json!("stop"), &flagged["id"]),
        "{got}"
    );
    assert_eq!(
        got["activity"]["observed_state"], "running",
        "nothing retried, nothing invented"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// D-116: the event that said it stopped was lost. The control plane asks the provider before it
/// says that it did not.
#[tokio::test]
async fn a_stop_whose_event_was_lost_is_found_by_asking_the_provider() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "quiet-worker").await;
    let manifest = ProviderManifest::new("stub", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]));
    let record = |external_id: &str| {
        let mut r = ActivityRecord::new("default", "stub", "shell.job", external_id, external_id);
        r.capabilities = vec!["stop".into()];
        r
    };
    let held = Arc::new(Mutex::new(vec![record("j1"), record("j2")]));
    let handlers = Handlers::new({
        let held = held.clone();
        move |request: iii_activity::SnapshotRequest| {
            // As the contract says: what ended is listed only when asked since before it did.
            let mut activities = held.lock().unwrap().clone();
            activities.retain(|r| {
                r.finished_at
                    .is_none_or(|at| request.since_ms.is_some_and(|since| at > since))
            });
            async move {
                Ok(SnapshotPage {
                    activities,
                    attention: vec![],
                    cursor: None,
                })
            }
        }
    })
    // j1 stops and its event never leaves; j2 says it will and goes on.
    .command(move |request: CommandRequest| {
        let mut held = held.lock().unwrap();
        for record in held.iter_mut().filter(|r| r.external_id == "j1") {
            if request.external_id == "j1" {
                record.observed_state = ObservedState::Stopped;
                record.finished_at = Some(iii_activity::now_ms() + 1);
            }
        }
        async { Ok::<_, Error>(CommandResponse::accepted()) }
    });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    // The settle time is the default, 30 s: the check runs for that long.
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let id =
        |external_id: &str| iii_activity::activity_id("default", "stub", "shell.job", external_id);
    let stop = async |external_id: &str| {
        let preview = call(
            &caller,
            "control-plane::commands::preview",
            json!({ "action": "stop", "target": { "activity_id": id(external_id) } }),
        )
        .await
        .unwrap();
        call(
            &caller,
            "control-plane::commands::execute",
            json!({ "preview_id": preview["preview_id"], "idempotency_key": external_id }),
        )
        .await
        .unwrap();
    };
    stop("j1").await;
    stop("j2").await;
    let failures = until(45, || async {
        let items = call(&caller, "control-plane::attention::list", json!({}))
            .await
            .ok()?;
        let failures: Vec<Value> = items["items"]
            .as_array()?
            .iter()
            .filter(|i| i["kind"] == "failure")
            .cloned()
            .collect();
        (!failures.is_empty()).then_some(failures)
    })
    .await
    .expect("j2 did not stop");
    let titles: Vec<&str> = failures
        .iter()
        .map(|i| i["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["j2 did not stop"]);
    let got = async |external_id: &str| {
        call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id(external_id) }),
        )
        .await
        .unwrap()["activity"]
            .clone()
    };
    let (stopped, went_on) = (got("j1").await, got("j2").await);
    assert_eq!(stopped["observed_state"], "stopped", "{stopped}");
    assert_ne!(stopped["health"], "degraded", "{stopped}");
    assert_eq!(went_on["observed_state"], "running", "{went_on}");
    assert_eq!(went_on["health"], "degraded", "{went_on}");
}

/// D-75: a stop of a chat and what it started counts the ones that were not running as stopped.
#[tokio::test]
async fn what_was_not_running_counts_as_stopped() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "idle-worker").await;
    let manifest = ProviderManifest::new("stub", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]));
    let record = |external_id: &str, parent: Option<&str>| {
        let mut r = ActivityRecord::new("default", "stub", "shell.job", external_id, external_id);
        r.capabilities = vec!["stop".into()];
        r.parent_id = parent.map(|p| iii_activity::activity_id("default", "stub", "shell.job", p));
        r
    };
    let records = vec![
        record("chat", None),
        record("job", Some("chat")),
        record("odd", Some("chat")),
    ];
    let handlers = Handlers::new(move |_req| {
        let activities = records.clone();
        async move {
            Ok(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(|request: CommandRequest| async move {
        Ok::<_, Error>(match request.external_id.as_str() {
            "chat" => CommandResponse::refused("not_running", "the session has no turn to stop"),
            "odd" => CommandResponse::refused("busy", "not now"),
            _ => CommandResponse::completed(),
        })
    });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let id =
        |external_id: &str| iii_activity::activity_id("default", "stub", "shell.job", external_id);
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "root_id": id("chat") } }),
    )
    .await
    .unwrap();
    assert_eq!(preview["counts"]["will_apply"], 3, "{preview}");
    let done = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "s1" }),
    )
    .await
    .unwrap();
    let said = |external_id: &str| {
        let results = done["results"].as_array().unwrap();
        let one = results.iter().find(|r| r["activity_id"] == id(external_id));
        let one = one.unwrap();
        (one["status"].clone(), one["reason"].clone())
    };
    assert_eq!(
        said("chat"),
        (json!("completed"), json!("not_running")),
        "{done}"
    );
    assert_eq!(said("job"), (json!("completed"), Value::Null));
    // What did not stop for another reason still says so.
    assert_eq!(said("odd"), (json!("refused"), json!("busy")));
    // Nothing waits for it to end: it goes on as it was.
    let chat = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": id("chat") }),
    )
    .await
    .unwrap();
    assert_ne!(chat["activity"]["desired_state"], "stopped", "{chat}");
}

#[tokio::test]
async fn a_process_stopped_through_system_ends_though_no_provider_reports_it() {
    let Some(engine) = Engine::start() else {
        return;
    };
    // The `system` worker: it stops the process it is asked to.
    let system = connect(&engine.url, "system").await;
    let stops = Arc::new(Mutex::new(Vec::<Value>::new()));
    let asked = stops.clone();
    system.register_function(
        "system::processes::stop",
        RegisterFunction::new(move |request: Value| {
            asked.lock().unwrap().push(request);
            Ok::<_, Error>(json!({ "stopped": true }))
        }),
    );
    let client = connect(&engine.url, "proc-worker").await;
    let manifest = ProviderManifest::new("proc", "1.0.0").kind(
        KindManifest::new("shell.job", "Shell job")
            .capabilities(["stop"])
            .with_process(),
    );
    let record = {
        let mut r = ActivityRecord::new("default", "proc", "shell.job", "j1", "j1");
        r.capabilities = vec!["stop".into()];
        r.observed_state = ObservedState::Running;
        r.process = Some(iii_activity::ProcessIdentity {
            pid: 4242,
            start_time: 7,
            pgid: None,
        });
        r
    };
    let handlers = Handlers::new(move |_req| {
        let record = record.clone();
        async move {
            Ok(SnapshotPage {
                activities: vec![record],
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(|_req: CommandRequest| async { Ok::<_, Error>(CommandResponse::completed()) });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let id = iii_activity::activity_id("default", "proc", "shell.job", "j1");
    let state = |caller: Arc<iii_sdk::IIIClient>, id: String| async move {
        call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await
        .ok()
        .map(|got| got["activity"].clone())
    };
    until(10, || async {
        state(caller.clone(), id.clone())
            .await
            .filter(|a| a["observed_state"] == "running")
    })
    .await
    .expect("the job is seen running");
    // Its worker goes away; the process is left to `system`.
    client.shutdown_async().await;
    until(30, || async {
        state(caller.clone(), id.clone())
            .await
            .filter(|a| a["reason"] == "provider_disconnected")
    })
    .await
    .expect("the job is left without its worker");
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": id } }),
    )
    .await
    .unwrap();
    let done = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "sys1" }),
    )
    .await
    .unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(
        stops.lock().unwrap().first().map(|s| s["pid"].clone()),
        Some(json!(4242))
    );
    let ended = until(5, || async {
        state(caller.clone(), id.clone())
            .await
            .filter(|a| a["observed_state"] == "stopped")
    })
    .await
    .expect(
        "the stopped process ends in the control plane, or the settle wait says it did not stop",
    );
    assert_eq!(ended["reason"], "stopped_through_system");
}
