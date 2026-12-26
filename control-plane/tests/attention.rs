//! Phase 5 against a live engine: what the control plane derives (a failed
//! run, two sessions in one place), what a provider raises, and who answers.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::testing::FakeProvider;
use iii_activity::{
    ActivityRecord, AttentionAction, AttentionRecord, AttentionSeverity, AttentionState, Handlers,
    KindManifest, ObservedState, ProviderManifest, ProviderRuntime, RespondRequest,
    RespondResponse, SnapshotPage,
};
use iii_sdk::Error;
use serde_json::{Value, json};

/// D-65: the Console's count, the projects' and iii cloud's were three sums. What waits for the
/// person is one rule, said of each item; work without an owner and a failure are stuck.
#[tokio::test]
async fn what_waits_for_the_person_is_one_number_and_an_orphan_is_stuck() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 1);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let on = id_of("fake", &fake.external_ids()[0]);
    let kinds = [
        ("approval", true),
        ("question", true),
        ("action_required", true),
        ("orphan", false),
        ("failure", false),
        ("resource_warning", false),
    ];
    for (kind, _) in kinds {
        fake.ask(AttentionRecord {
            id: format!("fake:{kind}"),
            activity_id: Some(on.clone()),
            project_id: None,
            source: "fake".into(),
            kind: kind.into(),
            severity: AttentionSeverity::Warning,
            title: kind.into(),
            description: String::new(),
            subject: None,
            actions: vec![],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
    }
    let read = async |function: &str, request: Value| {
        call(&caller, &format!("control-plane::{function}"), request)
            .await
            .unwrap()
    };
    let listed = until(10, || async {
        let listed = read("attention::list", json!({})).await;
        (listed["items"].as_array()?.len() == kinds.len()).then_some(listed)
    })
    .await
    .expect("the list brings every open item, stuck ones too");
    for (kind, waits) in kinds {
        let mut rows = listed["items"].as_array().unwrap().iter();
        let row = rows.find(|i| i["kind"] == kind).unwrap();
        assert_eq!(row["waits"], waits, "{row}");
        let one = read("attention::get", json!({ "item_id": row["id"] })).await;
        assert_eq!(one["waits"], waits, "{one}");
    }
    let summary = read("summary::get", json!({})).await;
    assert_eq!(listed["open_count"], 3, "{listed}");
    assert_eq!(summary["machine"]["waiting_on_you"], 3, "{summary}");
    let stuck = &summary["other_work"]["stuck"];
    assert_eq!((&stuck["orphan"], &stuck["failed"]), (&json!(1), &json!(1)));
    let resolved = read("attention::list", json!({ "state": "resolved" })).await;
    assert_eq!(resolved["open_count"], 0);
}

fn session(external: &str, key: &str, ancestors: &str) -> ActivityRecord {
    let mut r = ActivityRecord::new("default", "ag", "agent.session", external, external);
    r.label = "Agent session".into();
    r.observed_state = ObservedState::Running;
    r.capabilities = vec!["stop".into()];
    r.attributes.insert("workspace_key".into(), key.into());
    r.attributes
        .insert("workspace_ancestors".into(), ancestors.into());
    r
}

/// Who closed the item `id`: the control plane closing what ended on its own
/// is `system`, never the person.
async fn closed_by(caller: &iii_sdk::IIIClient, id: &Value) -> Value {
    let all = call(
        caller,
        "control-plane::attention::list",
        json!({ "state": "all" }),
    )
    .await
    .unwrap();
    all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == *id)
        .map(|i| i["resolved_by"]["actor"]["type"].clone())
        .unwrap_or(Value::Null)
}

async fn items(caller: &iii_sdk::IIIClient, kind: &str) -> Vec<Value> {
    call(caller, "control-plane::attention::list", json!({}))
        .await
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == kind)
        .cloned()
        .collect()
}

#[tokio::test]
async fn derived_items_open_and_close_and_provider_items_are_answered_by_their_provider() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "ag-worker").await;
    let manifest = ProviderManifest::new("ag", "1.0.0")
        .kind(KindManifest::new("agent.session", "Agent session").capabilities(["stop"]))
        .kind(KindManifest::new("workflow.run", "Workflow run").capabilities(["restart"]));
    let answers: Arc<Mutex<Vec<RespondRequest>>> = Arc::default();
    let seen = answers.clone();
    // What the provider holds: the snapshot always says what the events did.
    let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
    let snapshot = held.clone();
    let handlers = Handlers::new(move |_req| {
        let activities = snapshot.lock().unwrap().clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .respond(move |req: RespondRequest| {
        seen.lock().unwrap().push(req);
        async { Ok::<_, Error>(RespondResponse::completed()) }
    });
    let runtime = ProviderRuntime::register(&client, manifest, handlers);
    let put = |record: ActivityRecord| {
        let mut list = held.lock().unwrap();
        list.retain(|r| r.id != record.id);
        list.push(record.clone());
        runtime.emit_upsert(record)
    };
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;

    // Two independent root sessions, one folder inside the other.
    put(session("a", "k1", "")).await;
    put(session("b", "k2", "k1,k0")).await;
    let found = until(5, || async {
        items(&caller, "conflict").await.first().cloned()
    })
    .await;
    if found.is_none() {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": iii_activity::activity_id("default", "ag", "agent.session", "a") }),
        )
        .await;
        let att = call(
            &caller,
            "control-plane::attention::list",
            json!({"state":"all"}),
        )
        .await;
        panic!("no conflict item; att = {att:?}; get = {got:?}");
    }
    let conflict = found.unwrap();
    assert_eq!(conflict["source"], "control-plane");
    // D-78: it tells, and asks nothing: it is not in "Needs you".
    assert_eq!(conflict["waits"], false, "{conflict}");
    let summary = call(&caller, "control-plane::summary::get", json!({}))
        .await
        .unwrap();
    assert_eq!(summary["machine"]["waiting_on_you"], 0, "{summary}");
    let id = |external| iii_activity::activity_id("default", "ag", "agent.session", external);
    assert_eq!(
        conflict["id"],
        format!("control-plane:conflict:{}|{}", id("a"), id("b"))
    );
    let listed = call(&caller, "control-plane::activities::list", json!({}))
        .await
        .unwrap();
    let counted = listed["activities"].as_array().unwrap().iter();
    assert!(
        counted.clone().all(|a| a["attention_count"] == 0),
        "{listed}"
    );
    // D-184: a third one at work there is in the same item, and one that is idle is in none.
    put(session("c3", "k2", "k1,k0")).await;
    let mut idle = session("d4", "k1", "");
    idle.observed_state = ObservedState::Completed;
    idle.reason = Some("idle".into());
    put(idle).await;
    until(5, || async {
        let all = items(&caller, "conflict").await;
        let of = format!(
            "control-plane:conflict:{}|{}|{}",
            id("a"),
            id("b"),
            id("c3")
        );
        (all.len() == 1 && all[0]["id"] == of).then_some(())
    })
    .await
    .expect("one item for the place");
    let mut waits = session("c3", "k2", "k1,k0");
    waits.observed_state = ObservedState::Waiting;
    waits.revision = 2;
    put(waits).await;
    // The two go on, and are told again as before.
    until(5, || async {
        let all = items(&caller, "conflict").await;
        (all.len() == 1 && all[0]["id"] == conflict["id"]).then_some(())
    })
    .await
    .expect("the one that waits for the person is not in it");
    // One of them ends: the item closes by itself.
    let mut ended = session("b", "k2", "k1,k0");
    ended.observed_state = ObservedState::Stopped;
    ended.revision = 2;
    put(ended).await;
    until(5, || async {
        items(&caller, "conflict").await.is_empty().then_some(())
    })
    .await
    .expect("the conflict closes");
    assert_eq!(
        closed_by(&caller, &conflict["id"]).await,
        "system",
        "a conflict that ended is closed by the control plane, not signed by the person"
    );
    // Sessions in different places never conflict.
    put(session("c", "k9", "k8")).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(items(&caller, "conflict").await.is_empty());

    // A failed run raises a failure item with Restart; running again closes it.
    let mut run = ActivityRecord::new("default", "ag", "workflow.run", "r1", "Release");
    run.capabilities = vec!["restart".into()];
    run.observed_state = ObservedState::Failed;
    run.finished_at = Some(1);
    put(run.clone()).await;
    let failure = until(5, || async {
        items(&caller, "failure").await.first().cloned()
    })
    .await
    .expect("a failure item");
    let actions: Vec<&str> = failure["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["inspect", "restart", "dismiss"]);
    let preview = call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": failure["id"], "action_id": "restart" }),
    )
    .await
    .unwrap();
    assert_eq!(preview["status"], "preview");
    assert_eq!(preview["preview"]["action"], "restart");
    run.observed_state = ObservedState::Running;
    run.finished_at = None;
    run.revision = 2;
    put(run).await;
    until(5, || async {
        items(&caller, "failure").await.is_empty().then_some(())
    })
    .await
    .expect("the failure closes when the run runs again");
    assert_eq!(closed_by(&caller, &failure["id"]).await, "system");

    // Every failed run has its own item: a second one, and one after the first
    // was dismissed (§6.3: one item per activity and episode).
    let fail = |external: &str, at: i64| {
        let mut record = ActivityRecord::new("default", "ag", "workflow.run", external, "Release");
        record.observed_state = ObservedState::Failed;
        record.finished_at = Some(at);
        record
    };
    put(fail("r2", 10)).await;
    put(fail("r3", 11)).await;
    let both = until(5, || async {
        let list = items(&caller, "failure").await;
        (list.len() == 2).then_some(list)
    })
    .await
    .expect("one failure item for each failed run");
    call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": both[0]["id"], "action_id": "dismiss" }),
    )
    .await
    .unwrap();
    put(fail("r4", 12)).await;
    until(5, || async {
        (items(&caller, "failure").await.len() == 2).then_some(())
    })
    .await
    .expect("a third failed run raises its own item after one was dismissed");
    let failure = items(&caller, "failure").await.remove(0);
    let inspected = call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": failure["id"], "action_id": "inspect" }),
    )
    .await
    .unwrap();
    assert_eq!(inspected["status"], "inspect");
    assert!(inspected["explain"]["activity"]["id"].is_string());

    // The same run failing again with the same `finished_at` is a new episode.
    let mut again = fail("r1", 1);
    again.capabilities = vec!["restart".into()];
    again.revision = 3;
    put(again).await;
    until(5, || async {
        let list = items(&caller, "failure").await;
        list.iter()
            .any(|i| {
                i["activity_id"]
                    .as_str()
                    .is_some_and(|a| a.ends_with(":r1"))
            })
            .then_some(())
    })
    .await
    .expect("a run that fails a second time raises a second item");

    // An item the provider cleared while the control plane was not told: the next
    // complete snapshot no longer lists it, and it closes.
    let lost = AttentionRecord {
        id: "default:ag:attention:ask:a:lost".into(),
        activity_id: None,
        project_id: None,
        source: "ag".into(),
        kind: "question".into(),
        severity: AttentionSeverity::Info,
        title: "Lost clear".into(),
        description: String::new(),
        subject: None,
        actions: vec![],
        state: iii_activity::AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    };
    runtime.emit_attention_set(lost).await;
    until(5, || async {
        items(&caller, "question")
            .await
            .iter()
            .any(|i| i["id"] == "default:ag:attention:ask:a:lost")
            .then_some(())
    })
    .await
    .expect("the item arrives");
    // The provider's snapshot does not list it (its clear was lost).
    let resynced = call(
        &caller,
        "control-plane::providers::snapshot",
        json!({ "provider": "ag" }),
    )
    .await;
    assert!(resynced.is_ok(), "{resynced:?}");
    until(10, || async {
        (!items(&caller, "question")
            .await
            .iter()
            .any(|i| i["id"] == "default:ag:attention:ask:a:lost"))
        .then_some(())
    })
    .await
    .expect("a complete snapshot closes the item the provider no longer lists");

    // A provider's own item is answered by the provider, with who answered.
    let id = "default:ag:attention:ask:a:q1";
    runtime
        .emit_attention_set(AttentionRecord {
            id: id.into(),
            activity_id: Some(iii_activity::activity_id(
                "default",
                "ag",
                "agent.session",
                "a",
            )),
            project_id: None,
            source: "ag".into(),
            kind: "question".into(),
            severity: AttentionSeverity::Info,
            title: "Which branch?".into(),
            description: String::new(),
            subject: None,
            actions: vec![AttentionAction {
                id: "answer".into(),
                label: "Answer".into(),
                style: None,
                input: None,
                open: None,
            }],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
    until(5, || async {
        items(&caller, "question").await.first().cloned()
    })
    .await
    .expect("the question is stored");
    let done = call(
        &caller,
        "control-plane::attention::respond",
        json!({ "item_id": id, "action_id": "answer", "input": { "text": "main" } }),
    )
    .await
    .unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    let got = answers.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].attention_id, id);
    assert_eq!(got[0].external_id.as_deref(), Some("a"));
    assert_eq!(got[0].action_id, "answer");
    assert_eq!(got[0].input, Some(json!({ "text": "main" })));
    assert_eq!(got[0].by.origin, iii_activity::Origin::Local);
}

#[tokio::test]
async fn an_answer_reaches_a_provider_whose_engine_namespace_is_not_default() {
    let Some(engine) = Engine::start() else {
        return;
    };
    // A machine's compose runs every worker in its own namespace.
    let client = connect_in(&engine.url, "ag-worker", Some("maquina-x")).await;
    let manifest = ProviderManifest::new("ag", "1.0.0")
        .kind(KindManifest::new("agent.session", "Agent session").capabilities(["stop"]));
    let answers: Arc<Mutex<Vec<RespondRequest>>> = Arc::default();
    let seen = answers.clone();
    let held = vec![ActivityRecord::new(
        "maquina-x",
        "ag",
        "agent.session",
        "a",
        "Review",
    )];
    let handlers = Handlers::new(move |_req| {
        let activities = held.clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .respond(move |req: RespondRequest| {
        seen.lock().unwrap().push(req);
        async { Ok::<_, Error>(RespondResponse::completed()) }
    });
    let runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start_in(&engine.url, data.path(), "maquina-x");
    let caller = connect_in(&engine.url, "test-caller", Some("maquina-x")).await;
    wait_ready(&caller).await;

    // One question on a session and one with no activity: both reach the provider.
    let question = |id: &str, activity: Option<String>| AttentionRecord {
        id: id.into(),
        activity_id: activity,
        project_id: None,
        source: "ag".into(),
        kind: "question".into(),
        severity: AttentionSeverity::Info,
        title: "Which language?".into(),
        description: String::new(),
        subject: None,
        actions: vec![AttentionAction {
            id: "answer".into(),
            label: "Answer".into(),
            style: None,
            input: None,
            open: None,
        }],
        state: AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    };
    let on_session = "maquina-x:ag:attention:ask:a:q1";
    let loose = "maquina-x:ag:attention:ask:none:q2";
    let session = iii_activity::activity_id("maquina-x", "ag", "agent.session", "a");
    until(10, || async {
        call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": session }),
        )
        .await
        .ok()
    })
    .await
    .expect("the session is in the inventory");
    runtime
        .emit_attention_set(question(on_session, Some(session.clone())))
        .await;
    runtime.emit_attention_set(question(loose, None)).await;
    until(5, || async {
        (items(&caller, "question").await.len() == 2).then_some(())
    })
    .await
    .expect("both questions are stored");
    for id in [on_session, loose] {
        let done = call(
            &caller,
            "control-plane::attention::respond",
            json!({ "item_id": id, "action_id": "answer", "input": { "text": "pt" } }),
        )
        .await
        .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_eq!(done["status"], "completed", "{id}: {done}");
    }
    let got: Vec<String> = answers
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.attention_id.clone())
        .collect();
    assert_eq!(got, vec![on_session, loose]);
}
