//! The kanban as a provider and `delegate`, against a live engine: the
//! control plane's stand-in delegates a ticket, a fake harness sees the
//! session start under the ticket (the baggage it receives), a repeat starts
//! nothing, another caller is refused, and the ticket is published.
//!
//! Like `e2e_events`, it runs only against the throwaway engine
//! `III_ENGINE_WS_URL` names; `III_E2E_REQUIRE=1` makes a missing one fail.

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use iii_activity::{
    Authority, CommandRequest, EventOp, ExecutionContext, ProviderEvent, SnapshotResponse,
    activity_id,
};
use iii_kanban::config::KanbanConfig;
use iii_kanban::dispatch::{DispatchProject, DispatchRule};
use iii_kanban::functions::{self, Ctx};
use iii_kanban::store::BoardStore;
use iii_kanban::{activities, events};
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};

fn ws_url() -> Option<String> {
    std::env::var("III_ENGINE_WS_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
}

async fn connect(name: &str) -> Option<Arc<IIIClient>> {
    let Some(url) = ws_url() else {
        if std::env::var("III_E2E_REQUIRE").is_ok() {
            panic!("III_ENGINE_WS_URL is not set");
        }
        eprintln!("[skip] III_ENGINE_WS_URL is not set");
        return None;
    };
    let iii = Arc::new(register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if call(&iii, "engine::workers::list", json!({})).await.is_ok() {
            return Some(iii);
        }
    }
    if std::env::var("III_E2E_REQUIRE").is_ok() {
        panic!("no iii engine at {url}");
    }
    eprintln!("[skip] no iii engine at {url}");
    None
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(8_000),
    })
    .await
}

fn command(command_id: &str, ticket: &str, args: Value) -> Value {
    serde_json::to_value(CommandRequest {
        command_id: command_id.into(),
        activity_id: "a".into(),
        external_id: ticket.into(),
        kind: "ticket".into(),
        action: "delegate".into(),
        args,
        keep_external_ids: vec![],
        lease_id: None,
        authority: Authority::local_user(),
    })
    .unwrap()
}

/// What the fake harness saw of one `harness::send`.
#[derive(Clone, Debug)]
struct Seen {
    payload: Value,
    context: ExecutionContext,
}

#[tokio::test]
async fn delegating_a_ticket_starts_a_session_under_it() {
    let (Some(owner), Some(harness), Some(cp), Some(intruder)) = (
        connect("kanban-delegate-owner").await,
        connect("kanban-delegate-harness").await,
        connect("kanban-delegate-cp").await,
        connect("kanban-delegate-intruder").await,
    ) else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let config = KanbanConfig {
        data_path: folder.path().join("data").to_string_lossy().into_owned(),
        agents_path: folder.path().join("agents").to_string_lossy().into_owned(),
        dispatch: vec![DispatchRule {
            assignee: "deepwork".into(),
            agent: None,
            model: "m/x".into(),
            args: String::new(),
            actors: vec!["user".into()],
            max_total_tokens: None,
            projects: vec![DispatchProject {
                project: "App".into(),
                root: "/work/app".into(),
                max_running: 1,
            }],
        }],
        ..KanbanConfig::default()
    };
    let config = Arc::new(RwLock::new(config));
    events::register(&owner);
    let ctx = Arc::new(Ctx {
        iii: owner.clone(),
        store: BoardStore::new(config.clone()),
        config,
        dispatch: Default::default(),
        activities: Default::default(),
        working: Default::default(),
    });
    functions::register_functions(&ctx);
    iii_kanban::dispatch::register(&ctx);
    activities::register(&ctx);

    // The control plane's stand-in, and the fake harness.
    cp.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "ok": true }))),
    );
    let sends: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let sink = sends.clone();
    harness.register_function(
        "harness::send",
        RegisterFunction::new_async(move |payload: Value| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(Seen {
                    payload,
                    context: ExecutionContext::current(),
                });
                Ok::<_, Error>(json!({ "ok": true }))
            }
        }),
    );
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({
                "version": 2, "revision": 1,
                "projects": [{ "id": "prj_1", "folders": ["/work"] }]
            }))
        }),
    );
    harness.register_function(
        "harness::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "status": "running" }))),
    );
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Observe the events first, as the control plane does.
    let received: Arc<Mutex<Vec<ProviderEvent>>> = Arc::default();
    let sink = received.clone();
    cp.register_function(
        "control-plane::ingest",
        RegisterFunction::new(move |observed: Value| {
            if let Ok(event) = serde_json::from_value(observed["input"].clone()) {
                sink.lock().unwrap().push(event);
            }
            Ok::<_, Error>(json!({}))
        }),
    );
    let handle = cp.observe(
        Source::function(activities::ON_CHANGED_FN).capture([Capture::Input]),
        "control-plane::ingest",
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer ready")
        .expect("observer accepted");

    call(&owner, "kanban::project::create", json!({ "name": "App" }))
        .await
        .unwrap();
    let with_folder = call(
        &owner,
        "kanban::ticket::create",
        json!({ "title": "Ship it", "status": "todo", "project": "App" }),
    )
    .await
    .unwrap();
    let id = with_folder["id"].as_str().unwrap().to_string();
    let without_folder = call(
        &owner,
        "kanban::ticket::create",
        json!({ "title": "No folder", "status": "todo" }),
    )
    .await
    .unwrap();
    let loose = without_folder["id"].as_str().unwrap().to_string();
    let manifest_fn = "kanban::activities::command";

    // Only the control plane may command.
    let denied = call(&intruder, manifest_fn, command("c0", &id, json!({}))).await;
    assert!(
        matches!(&denied, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"),
        "{denied:?}"
    );
    assert!(sends.lock().unwrap().is_empty());

    // No folder: refused with the sentence that says where to choose one.
    let refused = call(&cp, manifest_fn, command("c1", &loose, json!({})))
        .await
        .unwrap();
    assert_eq!(refused["status"], "refused");
    assert_eq!(refused["reason"], "no_folder");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("dispatch rule")
    );
    assert!(sends.lock().unwrap().is_empty());

    // Delegate.
    let args = json!({ "agent": "reviewer", "message": "focus on the tests" });
    let accepted = call(&cp, manifest_fn, command("c2", &id, args.clone()))
        .await
        .unwrap();
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    let again = call(&cp, manifest_fn, command("c2", &id, args))
        .await
        .unwrap();
    assert_eq!(again["status"], "accepted");
    let seen = sends.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "a repeat of the command starts nothing new");
    let namespace = owner.namespace().unwrap_or_else(|| "default".into());
    let ticket_activity = activity_id(&namespace, "kanban", "ticket", &id);
    let context = &seen[0].context;
    assert_eq!(
        context.activity_id.as_deref(),
        Some(ticket_activity.as_str())
    );
    assert_eq!(
        context.root_activity_id.as_deref(),
        Some(ticket_activity.as_str())
    );
    assert_eq!(context.project_id.as_deref(), Some("prj_1"));
    assert_eq!(context.started_from.as_deref(), Some("kanban"));
    assert_eq!(
        context.started_from_ref.as_deref(),
        Some(ticket_activity.as_str())
    );
    let payload = &seen[0].payload;
    assert_eq!(payload["options"]["agent"], "reviewer");
    assert_eq!(
        payload["options"]["metadata"]["fs_scope"]["root"],
        "/work/app"
    );
    assert!(
        payload["message"]
            .as_str()
            .unwrap()
            .ends_with("focus on the tests")
    );

    // The ticket was claimed for the agent, and the second delegation of a
    // ticket already running is refused.
    let ticket = call(&owner, "kanban::ticket::get", json!({ "id": id }))
        .await
        .unwrap();
    assert_eq!(ticket["status"], "in_progress");
    assert_eq!(ticket["assignee"], "reviewer");
    let running = call(&cp, manifest_fn, command("c3", &id, json!({})))
        .await
        .unwrap();
    assert_eq!(running["status"], "refused");
    assert_eq!(running["reason"], "has_agent");
    assert!(
        running["message"]
            .as_str()
            .unwrap()
            .contains("already has an agent")
    );
    assert_eq!(sends.lock().unwrap().len(), 1, "nothing started");

    // A ticket created by work that came from the chat shows that origin;
    // one made on the board shows the console.
    let chat = ExecutionContext::default().started_from("chat", None);
    let by_chat = iii_activity::with_context(
        &chat,
        call(
            &harness,
            "kanban::ticket::create",
            json!({ "title": "From chat", "status": "todo" }),
        ),
    )
    .await
    .unwrap();
    let chat_activity = activity_id(
        &namespace,
        "kanban",
        "ticket",
        by_chat["id"].as_str().unwrap(),
    );
    let todo = call(&owner, "kanban::activities::snapshot", json!({}))
        .await
        .unwrap();
    let todo: SnapshotResponse = serde_json::from_value(todo).unwrap();
    let origin = |id: &str| {
        todo.activities
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id} is published"))
    };
    assert_eq!(
        origin(&chat_activity).context.started_from.as_deref(),
        Some("chat")
    );
    assert_eq!(
        origin(&chat_activity).observed_state,
        iii_activity::ObservedState::Pending
    );
    let by_person = activity_id(&namespace, "kanban", "ticket", &loose);
    assert_eq!(
        origin(&by_person).context.started_from.as_deref(),
        Some("console")
    );

    // It is published: in the snapshot and as an upsert event.
    let snapshot: SnapshotResponse = serde_json::from_value(
        call(&cp, "kanban::activities::snapshot", json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    let published = snapshot
        .activities
        .iter()
        .find(|record| record.id == ticket_activity)
        .expect("the delegated ticket is published");
    assert_eq!(
        published.observed_state,
        iii_activity::ObservedState::Running
    );
    assert_eq!(published.context.project_id.as_deref(), Some("prj_1"));
    let pending = snapshot.activities.iter().find(|r| r.external_id == loose);
    assert_eq!(
        pending.map(|r| (r.observed_state, r.reason.as_deref())),
        Some((iii_activity::ObservedState::Pending, Some("to_do"))),
        "a ticket in To do is published, pending"
    );
    let mut upsert = None;
    for _ in 0..40 {
        upsert = received
            .lock()
            .unwrap()
            .iter()
            .find(|event| {
                event.op == EventOp::Upsert
                    && event
                        .activity
                        .as_ref()
                        .is_some_and(|a| a.id == ticket_activity)
            })
            .cloned();
        if upsert.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(upsert.is_some(), "an upsert followed the claim");

    let _ = handle.dispose().await;
    for client in [&owner, &harness, &cp, &intruder] {
        client.shutdown_async().await;
    }
}
