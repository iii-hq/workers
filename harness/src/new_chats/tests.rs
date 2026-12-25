//! `warp` and `forever` are levels nobody knows: what a model lists decides,
//! no name does here.
use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session, request};
use crate::functions::harnesses::HarnessModelsResponse;
use crate::functions::send::{handle, handle_call, handle_from_invoke};
use crate::projects::NewProject;
use setting::{merge, validate, validate_project_setting};

fn picked(harness: &str, model: &str, options: Value) -> Value {
    json!({ "harness": harness, "model": model, "options": options })
}

fn selection(value: Value) -> Selection {
    validate(&value).unwrap()
}

fn effort(level: &str) -> Value {
    json!([{ "id": "effort", "value": level }])
}

/// A model that has the effort `warp`, a fast mode and an agent's mode.
fn models() -> Value {
    json!({
        "providers": [{ "id": "fake", "name": "Fake", "configured": true }],
        "models": [{ "id": "m", "provider": "fake", "display_name": "M", "option_descriptors": [
            { "id": "effort", "type": "select", "role": "reasoning",
              "options": [{ "id": "warp" }, { "id": "forever", "keeps_going": true }] },
            { "id": "fastMode", "type": "boolean" },
            { "id": "mode", "type": "select", "role": "mode",
              "options": [{ "id": "plan" }, { "id": "all" }] },
        ]}],
    })
}

fn list() -> HarnessModelsResponse {
    let all = models();
    harnesses::model_list(
        "acp-fake".into(),
        all.get("providers"),
        all.get("models"),
        "t",
    )
}

#[test]
fn a_selection_of_the_wrong_shape_is_refused_with_its_field() {
    for wrong in [
        json!("m"),
        json!({ "harness": "iii" }),
        picked("I I I", "p::m", json!([])),
        picked("iii", "m", json!([])),
        picked("iii", "::m", json!([])),
        picked("iii", "p::m::x", json!([])),
        picked("iii", "p::m", json!([{ "id": "effort", "value": 3 }])),
        picked("iii", "p::m", json!([{ "id": " ", "value": "warp" }])),
        picked(
            "iii",
            "p::m",
            json!([{ "id": "effort", "value": "a" }, { "id": "effort", "value": "b" }]),
        ),
    ] {
        let error = validate(&wrong).unwrap_err().to_string();
        assert!(error.contains("bad_setting"), "{wrong}: {error}");
        assert!(error.contains("new_chats.default"), "{wrong}: {error}");
    }
    let bare = json!({ "harness": "iii", "model": "p::m" });
    assert!(selection(bare).options.is_empty());
}

#[test]
fn a_patch_changes_what_it_names_and_null_clears() {
    let mut chat = serde_json::Map::new();
    let one = picked("iii", "p::one", effort("warp"));
    let two = json!({ "harness": "acp-fake", "model": "fake::m" });
    merge(&mut chat, &json!({ "default": one })).unwrap();
    assert_eq!(chat["new_chats"], json!({ "default": one }));
    merge(&mut chat, &json!({ "default": two })).unwrap();
    assert!(merge(&mut chat, &json!({ "other": one })).is_err());
    assert!(merge(&mut chat, &json!(null)).is_err());
    merge(&mut chat, &json!({})).unwrap();
    assert_eq!(chat["new_chats"], json!({ "default": two }), "kept");
    merge(&mut chat, &json!({ "default": null })).unwrap();
    assert!(chat.is_empty());
}

#[test]
fn what_cannot_be_read_is_left_unset() {
    let read = |default: Value| NewChats::from_stored(&json!({ "default": default }));
    let own = read(picked("iii", "p::m", json!([]))).default;
    assert_eq!(own.unwrap().model, "p::m");
    assert!(read(json!({ "harness": 1 })).is_default());
    assert!(read(Value::Null).is_default());
    assert!(NewChats::from_stored(&json!("x")).is_default());
}

#[test]
fn a_project_inherits_or_sets_its_own() {
    let one = json!({ "harness": "iii", "model": "p::one" });
    let set = json!({ "mode": "set", "default": one });
    assert_eq!(validate_project_setting(&set).unwrap(), set);
    let inherit = json!({ "mode": "inherit" });
    let reset = json!({ "mode": "inherit", "default": one });
    assert_eq!(validate_project_setting(&reset).unwrap(), inherit);
    for wrong in [
        json!({}),
        json!({ "mode": "set" }),
        json!({ "mode": "off" }),
    ] {
        assert!(validate_project_setting(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_default_keeps_what_its_model_has() {
    let all = json!([
        { "id": "effort", "value": "warp" }, { "id": "fastMode", "value": true },
        { "id": "mode", "value": "plan" }, { "id": "gone", "value": true },
    ]);
    let fitted = fit(&selection(picked("acp-fake", "fake::m", all)), &list()).unwrap();
    let ids: Vec<&str> = fitted
        .selection
        .options
        .iter()
        .map(|o| o.id.as_str())
        .collect();
    assert_eq!(ids, ["effort", "fastMode", "mode"]);
    assert_eq!(fitted.modes.unwrap(), ["mode"]);

    let unknown = selection(picked("acp-fake", "fake::m", effort("high")));
    let fitted = fit(&unknown, &list()).unwrap();
    assert!(fitted.selection.options.is_empty(), "the model's own level");
}

#[test]
fn a_default_that_cannot_run_says_why() {
    let gone = selection(picked("acp-fake", "fake::old", json!([])));
    assert_eq!(fit(&gone, &list()), Err(Why::NoModel));
    let mut out = list();
    out.providers[0].configured = Some(false);
    let own = selection(picked("acp-fake", "fake::m", json!([])));
    assert_eq!(fit(&own, &out), Err(Why::SignedOut));
    out.providers[0].configured = None;
    out.providers[0].available = Some(false);
    assert_eq!(fit(&own, &out), Err(Why::NoModel));
    out.models.clear();
    assert!(fit(&own, &out).is_ok(), "an empty list says nothing");
}

#[test]
fn what_nobody_should_find_running_counts_only_where_a_person_writes() {
    let all = json!([
        { "id": "effort", "value": "forever" }, { "id": "fastMode", "value": true },
        { "id": "mode", "value": "all" },
    ]);
    let own = selection(picked("acp-fake", "fake::m", all));
    let left = |fitted: &Fitted, person: bool| {
        let mut own = fitted.selection.clone();
        let modes = take_modes(
            &mut own,
            fitted.modes.as_deref(),
            &fitted.person_only,
            person,
        );
        (modes.len(), own.options.len())
    };
    let fitted = fit(&own, &list()).unwrap();
    assert_eq!(fitted.person_only, ["effort", "mode"]);
    assert_eq!(left(&fitted, true), (1, 2));
    assert_eq!(left(&fitted, false), (0, 1), "Fast stays");

    let other = selection(picked("acp-fake", "fake::m", effort("warp")));
    assert!(fit(&other, &list()).unwrap().person_only.is_empty());

    // An agent whose list cannot be read: any of its options can be a mode,
    // which it refuses in a turn.
    assert_eq!(left(&Fitted::unread(&own), true), (0, 0));
    assert_eq!(left(&Fitted::unread(&own), false), (0, 0));
    let mut iii = own.clone();
    iii.harness = III.into();
    assert_eq!(left(&Fitted::unread(&iii), false), (0, 3));
}

#[test]
fn an_effort_the_send_names_stays() {
    let own = || selection(picked("iii", "p::m", effort("warp")));
    let mut req = request(json!({ "message": "hi" }));
    write(&mut req, own());
    assert_eq!(req.model.as_deref(), Some("m"));
    assert_eq!(req.provider.as_deref(), Some("p"));
    assert_eq!(req.harness, None);
    let picks = req.options.unwrap().model_options.unwrap();
    assert_eq!(json!(picks), effort("warp"));

    let options = json!({ "thinking_level": "low" });
    let mut req = request(json!({ "message": "hi", "options": options }));
    write(&mut req, own());
    assert_eq!(req.options.unwrap().model_options, None);
}

#[test]
fn a_chat_is_in_the_project_it_names_else_in_its_folders() {
    let project = |id: &str, folder: &str| -> Project {
        serde_json::from_value(json!({
            "id": id, "name": id, "color": "teal", "folders": [folder],
            "created_at_ms": 1, "updated_at_ms": 1
        }))
        .unwrap()
    };
    let projects = [project("a", "/a"), project("b", "/b")];
    let of = |id, root| project_of(id, root, &projects).map(|p| p.id.as_str());
    assert_eq!(of(Some("b"), Some("/a")), Some("b"));
    assert_eq!(of(None, Some("/a/src")), Some("a"));
    assert_eq!(of(Some("none"), Some("/a")), None);
    assert_eq!(of(None, None), None);
    assert!(
        own_default(&projects[0]).is_none(),
        "an older record inherits"
    );
}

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
    let answer = handle(&stack.deps, request(json!({ "message": "hello" }))).await;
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
    fill(&stack.deps, &mut level, Sender::Client).await.unwrap();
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
async fn an_agents_send_stays_in_iii() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let own = request(json!({ "message": "hi" }));
    let sent = handle_from_invoke(&stack.deps, own, "caller", false).await;
    let error = sent.unwrap_err().to_string();
    assert!(error.contains("`model`"), "{error}");
    assert!(stack.calls(TURN).is_empty());

    let mut client = request(json!({ "message": "hi" }));
    fill(&stack.deps, &mut client, Sender::Client)
        .await
        .unwrap();
    assert_eq!(client.harness.as_deref(), Some("acp-fake"));
}

// Prevents: an imported chat, a fork or one with messages that goes on with
// a model nobody picked for it.
#[test]
fn a_chat_with_a_past_is_no_new_one() {
    let chat = |metadata: Value, has_history: bool| StoredSession {
        metadata: metadata.as_object().cloned().unwrap(),
        has_history,
        ..Default::default()
    };
    assert!(!has_a_past(&chat(json!({ "title": "new" }), false)));
    assert!(has_a_past(&chat(json!({}), true)));
    for metadata in [
        json!({ "external_source": { "id": "x" } }),
        json!({ "parent_session_id": "s1" }),
        json!({ "side_chat_of": "s1" }),
    ] {
        assert!(has_a_past(&chat(metadata, false)));
    }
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
    }
}

// Prevents: a repeat that fails, or starts a second chat, as the default is
// another by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeat_gets_the_first_answer() {
    let global = json!({ "default": picked("acp-fake", "fake::m", json!([])) });
    let (stack, _dir) = stack(global).await;
    let send = || request(json!({ "message": "hello", "idempotency_key": "k" }));
    let first = handle(&stack.deps, send()).await.unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    let gone = json!({ "default": picked("acp-fake", "fake::old", json!([])) });
    cfg.new_chats = NewChats::from_stored(&gone);
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    let again = handle(&stack.deps, send()).await.unwrap();
    assert_eq!(again.turn_id, first.turn_id);
    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(stack.calls(TURN).len(), 1);
}
