//! The real control plane (`CONTROL_PLANE_BIN`: `cargo build` in `../control-plane`) and this worker on a real engine
//! (`III_ENGINE_BIN`); skipped when either is unset. It asks this worker for what is the person's, and this worker goes by
//! where a call comes from: a press gets through, whatever the person presses it on, and so do their words to the agent
//! of a conversation they opened. No other agent gets anything by it.

mod support;

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{
    ActivityRecord, ExecutionContext, Handlers, KindManifest, ObservedState, ProviderManifest,
    ProviderRuntime, SnapshotPage,
};
use iii_cloud::types::{AgentPhase, HandoffKind};
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};
use support::fixes::*;
use support::live::*;
use support::real_engine::{RealEngine, call};
use support::screens::register;

/// Killed by its handle when the test ends.
struct Plane(Child, #[allow(dead_code)] tempfile::TempDir);

impl Drop for Plane {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn control_plane(engine: &RealEngine) -> Option<Plane> {
    let binary = PathBuf::from(std::env::var_os("CONTROL_PLANE_BIN")?);
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(binary)
        .args(["--url", &engine.url])
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    Some(Plane(child, dir))
}

/// The conversation the person opened in the Console.
const THEIRS: &str = "s-theirs";

/// The harness as the control plane knows it: the project of this folder, the person's conversation, and the chats of
/// the fixes, which it keeps as opened in the same way.
async fn harness(
    engine: &RealEngine,
    s: &Setup,
    fixes: &[&str],
) -> (Arc<IIIClient>, ProviderRuntime) {
    let iii = engine.client("harness").await;
    let folder = s.checkout.to_string_lossy().into_owned();
    iii.register_function(
        "harness::projects::list",
        RegisterFunction::new(move |_: Value| {
            let courier = json!({ "id": "proj_1", "name": "courier", "folders": [folder] });
            Ok::<_, Error>(json!({ "projects": [courier] }))
        }),
    );
    let from_chat = json!({ "activity_context": { "started_from": "chat" } });
    iii.register_function(
        "session::get",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(json!({ "meta": { "metadata": from_chat, "status": "working" } }))
        }),
    );
    let chats = fixes.iter().chain(&[THEIRS]).map(|chat| {
        let mut record = ActivityRecord::new("default", "harness", "agent.session", chat, "A chat");
        record.observed_state = ObservedState::Running;
        record.context.project_id = Some("proj_1".into());
        record.context.session_id = Some(chat.to_string());
        record.context.started_from = Some("chat".into());
        record
    });
    let held: Vec<ActivityRecord> = chats.collect();
    let handlers = Handlers::new(move |_| {
        let activities = held.clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                ..Default::default()
            })
        }
    });
    let manifest = ProviderManifest::new("harness", "1.0.0")
        .kind(KindManifest::new("agent.session", "Agent session"));
    let runtime = ProviderRuntime::register(&iii, manifest, handlers);
    (iii, runtime)
}

const RESPOND: &str = "control-plane::attention::respond";

/// What it was refused with, or `done`.
fn said(answer: Result<Value, Error>) -> String {
    match answer {
        Ok(answer) => answer["reason"].as_str().unwrap_or("done").to_owned(),
        Err(Error::Remote { code, .. }) => code,
        Err(error) => error.to_string(),
    }
}

/// As the harness makes an agent's call in a turn that the person's words began.
async fn marked(iii: &IIIClient, chat: &str, function: &str, payload: Value) -> String {
    in_a_turn(iii, chat, "person", function, payload).await
}

/// With its marks, one of them whose words the turn goes by, and the session in the baggage.
async fn in_a_turn(
    iii: &IIIClient,
    chat: &str,
    whose: &str,
    function: &str,
    payload: Value,
) -> String {
    let request = iii_sdk::CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(20_000),
    };
    let marked = request.metadata(json!({ "__harness_session": chat, "__harness_turn": whose }));
    let turn = ExecutionContext {
        session_id: Some(chat.into()),
        ..ExecutionContext::default()
    };
    said(iii_activity::with_context(&turn, iii.call(marked)).await)
}

/// "Fix ready", as the person's screen lists it: with its button.
async fn waits(person: &IIIClient, iii: &IIIClient) -> Value {
    for _ in 0..240 {
        // As this worker tells of any change of a hand-off.
        let changed = json!({ "kind": "agent" });
        let _ = call(iii, "iii-cloud::on-change", changed).await;
        let list = call(person, "control-plane::attention::list", json!({})).await;
        let items = list.unwrap_or_default();
        let deploys = |item: &&Value| {
            let actions = item["actions"].as_array();
            actions.is_some_and(|all| all.iter().any(|a| a["id"] == "deploy"))
        };
        if let Some(item) = items["items"]
            .as_array()
            .and_then(|all| all.iter().find(deploys))
        {
            return item.clone();
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the fix never waited for the person");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_control_plane_puts_a_fix_live_for_the_person_and_the_agent_of_their_conversation() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let Some(_plane) = control_plane(&engine) else {
        eprintln!("skipped: CONTROL_PLANE_BIN unset (the real control plane did not run)");
        return;
    };
    let s = world().await;
    let made = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let (id, chat) = (made.id, made.session_id.unwrap());
    is_ready(&s, &id).await;
    // Beside it, a live fix of the app: its chat is nobody's way to this press either.
    let live = s.start(fix()).await;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    let live = live.session_id.unwrap();
    let (harness, _runtime) = harness(&engine, &s, &[&chat, &live]).await;
    let person = engine.client("browser:1a2b").await;
    for f in ["iii-cloud::deploy", RESPOND] {
        engine.function(&person, f).await;
    }
    let item = waits(&person, &iii).await;
    let press = json!({ "item_id": item["id"], "action_id": "deploy" });
    let deploy = json!({ "handoff_id": id });

    // An agent straight to this worker, the one of their conversation too.
    for chat in [&chat, &live, THEIRS] {
        let straight = marked(&harness, chat, "iii-cloud::deploy", deploy.clone()).await;
        assert_eq!(straight, "PERSON_ONLY");
    }
    // The agent of a fix, through the control plane: this worker says whose chat it is.
    for chat in [&chat, &live] {
        let through = marked(&harness, chat, RESPOND, press.clone()).await;
        assert_eq!(through, "forbidden");
    }
    // The agent of their conversation too, when somebody else wrote there.
    let others = in_a_turn(&harness, THEIRS, "other", RESPOND, press.clone()).await;
    assert_eq!(others, "forbidden");
    // Through a worker that calls what it is told, in its own name.
    for relay in ["queue", "code-runner", "cron"] {
        let by = engine.client(relay).await;
        engine.function(&by, RESPOND).await;
        assert_eq!(
            said(call(&by, "iii-cloud::deploy", deploy.clone()).await),
            "PERSON_ONLY"
        );
        assert_eq!(
            said(call(&by, RESPOND, press.clone()).await),
            "forbidden",
            "{relay}"
        );
    }
    let kept = s.handoff(&id);
    assert_eq!(
        (kept.kind, kept.agent.state),
        (HandoffKind::DeployFix, AgentPhase::Done)
    );
    assert_eq!(waits(&person, &iii).await["id"], item["id"]);
    assert!(s.writes().is_empty(), "{:?}", s.writes());

    // The agent of the person's conversation, and the person on the Console: this worker takes the press from the
    // control plane, as far as this machine's `gh`, which has no account here.
    let theirs = marked(&harness, THEIRS, RESPOND, press.clone()).await;
    assert_eq!(theirs, "gh_failed");
    assert_eq!(waits(&person, &iii).await["id"], item["id"]);
    let answer = said(call(&person, RESPOND, press).await);
    assert_eq!(answer, "gh_failed");
}
