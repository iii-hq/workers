//! The default of a new chat, from the send to the turn.
use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session};
use crate::functions::send::{handle, handle_call, handle_from_invoke};
use crate::projects::NewProject;

/// `acp-fake` with a model list, and the setting `new_chats`.
async fn stack(new_chats: Value) -> (Stack, tempfile::TempDir) {
    let stack = Stack::new().await.with_fake_worker().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.gone = true;
        data.ensured_harness = json!("acp-fake");
        data.models = models();
        data.describe.insert(
            "acp-fake".into(),
            json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
                "capabilities": { "model": true } }),
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
    cfg.new_chats = NewChats::from_stored(&new_chats);
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    (stack, dir)
}

async fn project(stack: &Stack, folder: &str, default: Value) {
    let path = stack.deps.cfg().await.projects_file_path.clone();
    let new = NewProject {
        name: "own".into(),
        color: "teal".into(),
        folders: vec![folder.into()],
        account: None,
        autocompact: None,
        skip_permissions: None,
        new_chats: Some(json!({ "mode": "set", "default": default })),
    };
    let projects = &stack.deps.projects;
    projects.create(&path, new, None).await.unwrap();
}

/// A call of `worker`: through an observer, stamped for an agent's chat, or
/// neither.
fn from(worker: &str, observer: bool, stamped: bool) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "inv".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some(worker.into()),
            ..Default::default()
        }),
        activation: observer.then(|| iii_sdk::protocol::Activation {
            observer_id: "obs".into(),
            activation_id: None,
        }),
        observe_depth: 0,
        metadata: stamped.then(|| crate::clients::engine::session_stamp("agent")),
        traceparent: None,
        baggage: None,
    }
}

const TURN: &str = "acp-fake::harness::turn";
const SET: &str = "acp-fake::harness::options::set";

// Prevents: a send without a model that fails, or that starts in iii, though
// the person set a default on another harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_without_a_model_starts_on_the_default() {
    let all = json!([{ "id": "effort", "value": "warp" }, { "id": "mode", "value": "plan" }]);
    let (stack, _dir) = stack(json!({ "default": picked("acp-fake", "fake::m", all) })).await;
    let send = json!({ "session_id": "s1", "message": "hello", "idempotency_key": "k" });
    let answer = handle_call(&stack.deps, request(send)).await.unwrap();
    let turn = &stack.calls(TURN)[0];
    assert_eq!(
        (&turn["model"], &turn["provider"]),
        (&json!("m"), &json!("fake"))
    );
    assert_eq!(turn["model_options"], effort("warp"));
    let set = json!({ "session_id": "s1", "id": "mode", "value": "plan", "model": "m" });
    assert_eq!(stack.calls(SET), [set]);

    // The mock's agent has no `options::set`: the turn ran, and both say so.
    let refused = answer.refused_options.unwrap();
    assert_eq!(refused[0].id, "mode");
    let notices = stack.appended("s1");
    let told = |entry: &&Value| entry["custom"]["custom_type"] == "notice";
    assert_eq!(notices.iter().filter(told).count(), 1, "{notices:?}");
}

// Prevents: an agent or a schedule that opens a chat in the mode a person
// picked for their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_nobody_wrote_in_gets_no_mode() {
    let all = json!([{ "id": "effort", "value": "forever" }, { "id": "mode", "value": "all" }]);
    let (stack, _dir) = stack(json!({ "default": picked("acp-fake", "fake::m", all) })).await;
    let shown = read(&stack.deps, Default::default()).await.unwrap();
    assert_eq!(shown.person_only, ["effort", "mode"], "Settings can say so");
    let send = request(json!({ "message": "hello" }));
    let answer = iii_sdk::scope(from("cron", true, false), handle(&stack.deps, send)).await;
    assert!(answer.unwrap().refused_options.is_none());
    assert!(stack.calls(SET).is_empty());
    assert!(stack.calls(TURN)[0]["model_options"].is_null());
}

// Prevents: a schedule that loses the level its person set in it, as only the
// default's is held back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_level_a_schedule_names_itself_stays() {
    let global = json!({ "default": picked("acp-fake", "fake::m", effort("forever")) });
    let (stack, _dir) = stack(global).await;
    let options = json!({ "model_options": effort("forever") });
    let whole = json!({ "message": "hello", "harness": "acp-fake", "model": "m",
        "provider": "fake", "options": options });
    handle(&stack.deps, request(whole)).await.unwrap();
    // It names the level and leaves the model to the default.
    let level = json!({ "message": "hello", "options": options });
    let mut level = request(level);
    fill(&stack.deps, &mut level, Sender::Schedule)
        .await
        .unwrap();
    assert_eq!(level.model.as_deref(), Some("m"));
    let picks = level.options.unwrap().model_options.unwrap();
    assert_eq!(json!(picks), effort("forever"));
    assert_eq!(stack.calls(TURN)[0]["model_options"], effort("forever"));
}

// Prevents: a default that changes the model of a chat that has one, of a
// send that names one, or of a side chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_default_is_for_new_chats_only() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    foreign_session(&stack);
    stack.data.lock().unwrap().gone = false;
    let named = json!({ "session_id": "s1", "message": "one", "model": "x", "provider": "fake" });
    handle(&stack.deps, request(named)).await.unwrap();
    assert_eq!(stack.calls(TURN)[0]["model"], "x");
    let mut next = request(json!({ "session_id": "s1", "message": "two" }));
    fill(&stack.deps, &mut next, Sender::Person).await.unwrap();
    assert_eq!(next.model, None, "it goes on with its own");

    stack.data.lock().unwrap().metadata = json!({ "side_chat_of": "s1" });
    let mut side = request(json!({ "session_id": "s2", "message": "aside" }));
    fill(&stack.deps, &mut side, Sender::Person).await.unwrap();
    assert_eq!(side.model, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_has_its_own_default() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    project(
        &stack,
        "/own",
        picked("acp-fake", "fake::m", effort("warp")),
    )
    .await;
    let ask = |root: &str| NewChatModelRequest {
        root: Some(root.into()),
        ..Default::default()
    };
    let own = read(&stack.deps, ask("/own/src")).await.unwrap();
    assert_eq!(own.source, Some(Source::Project));
    assert_eq!(json!(own.selection.unwrap().options), effort("warp"));
    let other = read(&stack.deps, ask("/else")).await.unwrap();
    assert_eq!(other.source, Some(Source::Global));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_projects_default_that_cannot_run_gives_way() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    project(&stack, "/own", picked("acp-gone", "x::y", json!([]))).await;
    let ask = |harness: Option<&str>| NewChatModelRequest {
        root: Some("/own".into()),
        harness: harness.map(str::to_string),
        ..Default::default()
    };
    let answer = read(&stack.deps, ask(None)).await.unwrap();
    assert_eq!(answer.source, Some(Source::Global));
    assert_eq!(answer.skipped[0].why, Why::NoHarness);
    let answer = read(&stack.deps, ask(Some("iii"))).await.unwrap();
    assert_eq!(answer.selection, None);
    let why: Vec<Why> = answer.skipped.iter().map(|skipped| skipped.why).collect();
    assert_eq!(why, [Why::OtherHarness, Why::OtherHarness]);
}

// Prevents: a project's new chats that quietly start on the global default, as
// this harness cannot read the project's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_projects_default_that_cannot_be_read_is_not_passed_over() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    project(&stack, "/own", picked("acp-fake", "fake::m", json!([]))).await;
    let path = stack.deps.cfg().await.projects_file_path.clone();
    let text = std::fs::read_to_string(&path).unwrap();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    file["projects"][0]["new_chats"] = json!({ "mode": "later" });
    std::fs::write(&path, file.to_string()).unwrap();

    let ask = NewChatModelRequest {
        root: Some("/own".into()),
        ..Default::default()
    };
    let answer = read(&stack.deps, ask).await.unwrap();
    assert_eq!((answer.selection, answer.source), (None, None));
    let unread = Skipped {
        selection: None,
        source: Source::Project,
        why: Why::Unreadable,
    };
    assert_eq!(answer.skipped, [unread]);

    let options = json!({ "metadata": { "fs_scope": { "root": "/own" } } });
    let mut send = request(json!({ "message": "hi", "options": options }));
    let sent = fill(&stack.deps, &mut send, Sender::Person).await;
    let error = sent.unwrap_err().to_string();
    assert!(error.contains("default_model_unavailable"), "{error}");
    assert!(error.contains("cannot be read"), "{error}");
    let mut elsewhere = request(json!({ "message": "hi" }));
    fill(&stack.deps, &mut elsewhere, Sender::Person)
        .await
        .unwrap();
    assert_eq!(elsewhere.model.as_deref(), Some("m"));
}

// Prevents: a send whose restrictions another harness does not keep moving
// there, and a default that is gone failing without its name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restricted_send_stays_in_iii_and_a_missing_model_is_named() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let options = json!({ "max_turns": 2 });
    let mut held = request(json!({ "message": "hi", "options": options }));
    fill(&stack.deps, &mut held, Sender::Person).await.unwrap();
    assert_eq!((held.model, held.harness), (None, None));

    let mut cfg = (*stack.deps.cfg().await).clone();
    let gone = json!({ "default": picked("acp-fake", "fake::old", json!([])) });
    cfg.new_chats = NewChats::from_stored(&gone);
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    let mut send = request(json!({ "message": "hi" }));
    let error = fill(&stack.deps, &mut send, Sender::Person)
        .await
        .unwrap_err();
    let error = error.to_string();
    assert!(error.contains("default_model_unavailable"), "{error}");
    assert!(error.contains("fake::old"), "{error}");
}

// Prevents: an agent that starts a chat with another harness's agent, which
// works with its own permissions, by naming no harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_person_or_a_schedule_starts_another_harness() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let send = || request(json!({ "message": "hi" }));
    let refused = |sent: Result<_, HarnessError>| {
        let error = sent.map(|_| ()).unwrap_err().to_string();
        assert!(error.contains("`model`"), "{error}");
    };
    refused(handle_from_invoke(&stack.deps, send(), "caller", false, None).await);
    refused(handle(&stack.deps, send()).await);
    for ctx in [
        from("mcp-server", false, false),
        from("workflow", true, false),
        from("harness", true, true),
    ] {
        refused(iii_sdk::scope(ctx, handle(&stack.deps, send())).await);
    }
    assert!(stack.calls(TURN).is_empty());

    let cron = from("cron", true, false);
    iii_sdk::scope(cron, handle(&stack.deps, send()))
        .await
        .unwrap();
    assert_eq!(stack.calls(TURN).len(), 1);
}

// Prevents: a chat that quietly starts on the global default, in another
// harness, while its project's is slow to answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_does_not_answer_is_not_passed_over() {
    let global = json!({ "default": picked("iii", "p::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let own = picked("acp-fake", "fake::m", effort("warp"));
    project(&stack, "/own", own).await;
    let broken = json!({ "name": "no id" });
    let describe = |answer: Value| {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert("acp-fake".into(), answer);
    };
    let soon = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "soon" });
    for answer in [broken, soon] {
        describe(answer);
        let ask = NewChatModelRequest {
            root: Some("/own".into()),
            ..Default::default()
        };
        let answer = read(&stack.deps, ask).await.unwrap();
        assert_eq!(answer.source, Some(Source::Project));
        assert!(answer.skipped.is_empty());
        assert_eq!(answer.person_only, ["effort"], "any can be a mode");
    }
}

// Prevents: a repeat that fails, or starts a second chat, as the default is
// another by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeat_gets_the_first_answer() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let send = || request(json!({ "message": "hello", "idempotency_key": "k" }));
    let cron = || from("cron", true, false);
    let first = iii_sdk::scope(cron(), handle(&stack.deps, send()));
    let first = first.await.unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    let gone = json!({ "default": picked("acp-fake", "fake::old", json!([])) });
    cfg.new_chats = NewChats::from_stored(&gone);
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    let again = iii_sdk::scope(cron(), handle(&stack.deps, send()));
    let again = again.await.unwrap();
    assert_eq!(again.turn_id, first.turn_id);
    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(stack.calls(TURN).len(), 1);
}

// Prevents: a fork, or a chat with messages, that counts as new as it had no
// turn here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_with_messages_or_a_fork_gets_no_default() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    stack.data.lock().unwrap().gone = false;
    let filled = async |meta: Value| {
        let id = "s1".to_string();
        stack.data.lock().unwrap().sessions.insert(id, meta);
        let mut send = request(json!({ "session_id": "s1", "message": "hi" }));
        fill(&stack.deps, &mut send, Sender::Person).await.unwrap();
        send.model.is_some()
    };
    let meta = |own: Value| {
        let mut meta = json!({ "session_id": "s1", "harness": "acp-fake", "metadata": {} });
        meta.as_object_mut()
            .unwrap()
            .extend(own.as_object().cloned().unwrap());
        meta
    };
    assert!(filled(meta(json!({ "message_count": 0 }))).await);
    assert!(!filled(meta(json!({ "message_count": 2 }))).await);
    assert!(!filled(meta(json!({ "forked_from": "s0" }))).await);
}

// Prevents: a chat that asks less than the person picked, without a word, as
// the agent's list could not be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn options_nobody_can_check_go_to_the_agent_itself() {
    let all = json!([{ "id": "effort", "value": "warp" }, { "id": "mode", "value": "plan" }]);
    let (stack, _dir) = stack(json!({ "default": picked("acp-fake", "fake::m", all) })).await;
    stack.data.lock().unwrap().models = Value::Null;
    let send = json!({ "session_id": "s1", "message": "hello", "idempotency_key": "k" });
    let answer = handle_call(&stack.deps, request(send)).await.unwrap();
    assert!(stack.calls(TURN)[0]["model_options"].is_null());
    assert_eq!(stack.calls(SET).len(), 2);
    assert_eq!(answer.refused_options.unwrap().len(), 2, "it takes none");
    let notices = json!(stack.appended("s1")).to_string();
    assert!(notices.contains("effort (") && notices.contains("mode ("));

    // What the send names itself is not joined by the default's.
    let own = json!({ "message": "hello", "options": { "model_options": effort("low") } });
    let mut own = request(own);
    let modes = fill(&stack.deps, &mut own, Sender::Person).await.unwrap();
    assert!(modes.is_empty());
    let picks = own.options.unwrap().model_options.unwrap();
    assert_eq!(json!(picks), effort("low"));
}
