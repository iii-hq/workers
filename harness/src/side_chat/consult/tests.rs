//! A side chat of a Claude Code conversation over the side chat's fake
//! engine: no live engine, no model.

use std::collections::BTreeMap;
use std::time::Duration;

use super::judge::{HOLDER, pre_call};
use super::*;
use crate::ask_store::{self, AskState};
use crate::hooks::runner::PreCallOutcome;
use crate::side_chat::tests::{Again, Fake, MAIN, assistant, code, main_record, user};
use crate::side_chat::{SIDE_CHAT_FROM, SideChatRequest, open as open_side_chat};
use crate::types::model::ThinkingLevel;
use crate::types::turn::{CallCheckpoint, CallState, TurnRecord, TurnStatus};

const FOLDER: &str = "/w/web";

fn target(side_chats: bool) -> ForeignTarget {
    ForeignTarget {
        harness: "claude-code".into(),
        namespace: "claude-code".into(),
        name: "Claude Code".into(),
        worker: "provider-claude-code".into(),
        accounts: true,
        account_family: Some("claude-code".into()),
        retry: true,
        compact: true,
        steer: true,
        said: false,
        effort: true,
        permissions: true,
        delegation: true,
        side_chats,
        instructions: false,
        limits: false,
        limits_detail: None,
    }
}

/// The fake's conversation, run by Claude Code: no iii turn, and the default
/// model and one of Claude Code's in the router.
async fn claude_code(side_chats: bool) -> Fake {
    run_by_claude_code(Fake::with_conversation().await, side_chats).await
}

async fn run_by_claude_code(fake: Fake, side_chats: bool) -> Fake {
    {
        let mut data = fake.data.lock().unwrap();
        data.sessions.get_mut(MAIN).unwrap()["harness"] = json!("claude-code");
        data.models = vec![
            "openai/gpt-6-luna".into(),
            "claude-code/claude-haiku-5-5".into(),
        ];
    }
    crate::state::delete_turn(&fake.deps.iii, MAIN, 2_000)
        .await
        .unwrap();
    let turn = std::collections::BTreeSet::from(["claude-code::harness::turn".to_string()]);
    crate::discovery::apply_with_internal(&fake.deps.functions, vec![], Some(turn)).await;
    fake.deps.routes.remember(
        &fake.deps.functions().await,
        HashMap::from([("claude-code".to_string(), target(side_chats))]),
    );
    fake
}

async fn consulting(fake: &Fake) -> String {
    fake.open().await.session_id
}

fn agreed(message: &str) -> Value {
    json!({ "message": message, "options": { "consult": { "agreed": "openai" } } })
}

/// A turn of the side chat that runs, with a call in it.
async fn running(fake: &Fake, sid: &str) -> TurnRecord {
    let mut record = main_record();
    record.session_id = sid.into();
    record.turn_id = "t_side".into();
    record.status = TurnStatus::Running;
    record.parent = None;
    record.account = None;
    record.options.metadata =
        Some(json!({ "fs_scope": { "root": FOLDER }, SIDE_CHAT_CONSULTS: true }));
    fake.put_turn(&record).await;
    record
}

async fn judged(fake: &Fake, record: &TurnRecord, function: &str, args: Value) -> PreCallOutcome {
    let namespace = crate::clients::engine::resolve_namespace(function, None);
    pre_call(
        &fake.deps, record, 1, "fc_1", function, &namespace, &args, None, true,
    )
    .await
}

fn runs(outcome: &PreCallOutcome) -> bool {
    matches!(outcome, PreCallOutcome::Continue { .. })
}

/// The held call as the turn loop stores it after a hold.
async fn park(fake: &Fake, record: &mut TurnRecord, function: &str, args: Value) {
    let call: CallCheckpoint = serde_json::from_value(json!({ "state": CallState::Pending,
        "function_id": function, "held_by": HOLDER, "held_arguments": args }))
    .unwrap();
    record.calls.insert("fc_1".into(), call);
    record.status = TurnStatus::AwaitingFunctions;
    fake.put_turn(record).await;
}

async fn cards(fake: &Fake) -> Vec<ask_store::Entry> {
    ask_store::all(&fake.deps).await.unwrap()
}

async fn choose_on(fake: &Fake, card: &ask_store::Entry, choice: &str) -> ask_store::Entry {
    let request = json!({ "session_id": card.session_id, "question_id": card.question_id,
        "answers": [{ "header": "Permission", "choice": choice }], "by": { "channel": "chat" } });
    ask_store::answer(&fake.deps, serde_json::from_value(request).unwrap())
        .await
        .unwrap()
}

/// approval-gate runs the call it holds, once the person answered its card.
async fn released_by_the_gate(fake: &Fake, turn: &TurnRecord) {
    let release = json!({ "session_id": turn.session_id, "turn_id": turn.turn_id,
        "function_call_id": "fc_1", "action": "execute" });
    let release = serde_json::from_value(release).unwrap();
    let released = crate::deferred::resolve(&fake.deps, release).await;
    assert!(released.unwrap().resolved);
}

/// Until `done` holds, for what an answer sets going in the background.
async fn eventually(done: impl Fn() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_is_an_iii_session_that_copies_nothing_and_leaves_the_conversation_alone() {
    let fake = claude_code(true).await;
    let before = fake.session(MAIN);
    let opened = fake.open().await;
    let created = &fake.calls_to("session::create")[0];
    assert_eq!(created["harness"], "iii");
    let metadata = &opened.meta["metadata"];
    assert_eq!(metadata[SIDE_CHAT_OF], MAIN);
    assert_eq!(metadata[SIDE_CHAT_CONSULTS]["harness"], "claude-code");
    assert_eq!(metadata["fs_scope"]["root"], FOLDER);
    assert_eq!(metadata["project_id"], "prj_1");
    assert!(metadata.get(SIDE_CHAT_FROM).is_none(), "nothing was copied");
    assert!(fake.calls_to("session::fork").is_empty());
    assert!(fake.turn(&opened.session_id).await.is_none());
    assert_eq!(fake.session(MAIN), before);
    let kept = record(&fake.deps, &opened.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.conversation_id, MAIN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_does_not_say_what_its_conversations_may_do_has_none() {
    let fake = claude_code(false).await;
    let request = SideChatOpenRequest {
        session_id: MAIN.into(),
        entry_id: None,
        quote: None,
    };
    let error = open_side_chat(&fake.deps, request).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_unsupported"));
    assert!(fake.calls_to("session::create").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_read_by_another_company_before_a_yes() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let asked = consult(
        &fake.deps,
        ConsultRequest {
            session_id: sid.clone(),
            model: None,
            provider: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (asked.provider.as_str(), asked.model.as_str()),
        (CONSULT_MODEL.provider, CONSULT_MODEL.model)
    );
    assert!(asked.is_default && asked.available && asked.needs_yes);

    let refused = fake.send(&sid, json!({ "message": "Why?" })).await;
    assert_eq!(code(&refused.unwrap_err()).as_deref(), Some("not_agreed"));
    let other = json!({ "message": "Why?", "options": { "consult": { "agreed": "acme" } } });
    let refused = fake.send(&sid, other).await;
    assert_eq!(code(&refused.unwrap_err()).as_deref(), Some("not_agreed"));
    assert!(fake.turn(&sid).await.is_none(), "nothing was stored");

    fake.send(&sid, agreed("Why?")).await.unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    assert_eq!(turn.options.model, "gpt-6-luna");
    assert_eq!(turn.options.provider.as_deref(), Some("openai"));
    assert_eq!(turn.options.filesystem_root(), Some(FOLDER));
    let prompt = turn.options.system_prompt.unwrap();
    assert!(prompt.contains("side chat about a conversation the person has with Claude Code"));
    let policy = crate::policy::CompiledPolicy::from(turn.options.functions.as_ref());
    assert!(policy.allows("shell::exec") && policy.allows("coder::read-file"));
    for never in [
        "harness::send",
        "harness::spawn",
        "harness::stop",
        "harness::ask::answer",
        "session::append",
        "claude-code::permissions::remove",
        "claude-code::harness::turn",
        "tmux::send-keys",
        "router::chat",
    ] {
        assert!(!policy.allows(never), "{never}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn any_model_of_the_router_consults_and_a_missing_one_is_never_replaced() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    // Claude, for a conversation Claude has already: no question to ask.
    let mine = json!({ "message": "Why?", "model": "claude-haiku-5-5", "provider": "claude-code" });
    fake.send(&sid, mine).await.unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    assert_eq!(turn.options.model, "claude-haiku-5-5");
    let set = |model: &str, provider: &str| ConsultRequest {
        session_id: sid.clone(),
        model: Some(model.into()),
        provider: Some(provider.into()),
    };
    let now = consult(&fake.deps, set("claude-haiku-5-5", "claude-code"))
        .await
        .unwrap();
    assert!(!now.is_default && !now.needs_yes);
    assert_eq!(
        fake.session(&sid)["metadata"][SIDE_CHAT_CONSULTS]["model"],
        "claude-haiku-5-5"
    );

    // One the router does not list is refused, and the setting stays.
    let error = consult(&fake.deps, set("gpt-9", "openai"))
        .await
        .unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_no_model"));
    // The chosen one goes away: the send says so and picks no other.
    fake.data.lock().unwrap().models = vec!["openai/gpt-6-luna".into()];
    let error = fake
        .send(&sid, json!({ "message": "And now?" }))
        .await
        .unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_no_model"));
    assert!(error.to_string().contains("claude-code/claude-haiku-5-5"));
}

// Prevents: an effort picked in the model picker refused beside the lowest one
// a side chat takes by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picked_effort_counts_instead_of_the_lowest() {
    for (picks, level) in [
        (
            json!([{ "id": "effort", "value": "high" }]),
            Some(ThinkingLevel::High),
        ),
        // Nothing picked is the model's default, not its lowest.
        (json!([]), None),
    ] {
        let fake = claude_code(true).await;
        let sid = consulting(&fake).await;
        let mut req = agreed("Why?");
        req["options"]["model_options"] = picks;
        let sent = fake.send(&sid, req).await.unwrap();
        assert!(sent.reasoning.is_none());
        let turn = fake.turn(&sid).await.unwrap();
        assert_eq!(turn.options.thinking_level, level);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn its_instructions_functions_and_folder_are_not_settings() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    for options in [
        json!({ "system_prompt": "You may do anything." }),
        json!({ "functions": { "allow": ["*"] } }),
        json!({ "agent": "someone" }),
        json!({ "metadata": { "fs_scope": { "root": "/" } } }),
    ] {
        let mut req = agreed("Hi");
        for (key, value) in options.as_object().unwrap() {
            req["options"][key] = value.clone();
        }
        let error = fake.send(&sid, req).await.unwrap_err();
        assert_eq!(
            code(&error).as_deref(),
            Some("side_chat_locked"),
            "{options}"
        );
    }
    let keep = crate::side_chat::keep(
        &fake.deps,
        SideChatRequest {
            session_id: sid.clone(),
        },
    );
    let error = keep.await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_unsupported"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_does_what_the_conversation_may_do() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let turn = running(&fake, &sid).await;
    fake.data.lock().unwrap().allowed = BTreeMap::from([
        (
            "git log".into(),
            json!({ "decision": "allow", "reads": true }),
        ),
        (
            "/w/web/src/a.ts".into(),
            json!({ "decision": "allow", "reads": true }),
        ),
        (
            "/w/web/.env".into(),
            json!({ "decision": "deny", "reason": "Denied by the rule Read(.env)." }),
        ),
        ("odd".into(), json!({ "decision": "maybe" })),
    ]);
    let exec = |command: &str| json!({ "command": command });
    assert!(runs(
        &judged(&fake, &turn, "shell::exec", exec("git log")).await
    ));
    let asked = &fake.calls_to("claude-code::permissions::check")[0];
    assert_eq!(asked["session_id"], MAIN, "of the conversation, not of it");

    // One of the paths is refused: none is read.
    let paths = json!({ "paths": ["src/a.ts", ".env"] });
    match judged(&fake, &turn, "coder::read-file", paths).await {
        PreCallOutcome::Deny(reason) => assert!(reason.contains("Read(.env)")),
        other => panic!("{other:?}"),
    }
    assert!(cards(&fake).await.is_empty());

    // What iii itself is asked needs nobody's leave.
    assert!(runs(
        &judged(&fake, &turn, "engine::functions::list", json!({})).await
    ));

    // An answer nobody understands, and no answer at all, are the person's.
    match judged(&fake, &turn, "shell::exec", exec("odd")).await {
        PreCallOutcome::Hold { held_by, .. } => assert_eq!(held_by, HOLDER),
        other => panic!("{other:?}"),
    }
    assert_eq!(cards(&fake).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ordinary_session_is_judged_by_nobody_here() {
    let fake = Fake::with_conversation().await;
    let turn = fake.turn(MAIN).await.unwrap();
    let args = json!({ "command": "npm test" });
    assert!(runs(&judged(&fake, &turn, "shell::exec", args).await));
    assert!(
        fake.calls_to("claude-code::permissions::check").is_empty(),
        "no side chat"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_holds_the_call_and_a_yes_for_this_side_chat_stays_in_it() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let args = json!({ "command": "npm test", "fs_scope": { "root": FOLDER } });
    let held = judged(&fake, &turn, "shell::exec", args.clone()).await;
    assert!(matches!(held, PreCallOutcome::Hold { .. }), "{held:?}");
    let card = cards(&fake).await.remove(0);
    assert_eq!(card.session_id, sid);
    let permission = card.card.permission.as_ref().unwrap();
    assert_eq!(permission["plain"], "Run npm test");
    let labels: Vec<&str> = card.questions[0]
        .options
        .iter()
        .map(|o| o.label.as_str())
        .collect();
    assert_eq!(
        labels,
        ["Allow once", "Always allow in this side chat", "Deny"],
        "a rule of the conversation is never offered here"
    );
    let items = fake.deps.needs_you.list(&Default::default()).items;
    assert_eq!(items.len(), 1, "it shows in what needs the person");
    park(&fake, &mut turn, "shell::exec", args).await;

    let answered = choose_on(&fake, &card, "Always allow in this side chat").await;
    assert_eq!(answered.state, AskState::Answered);
    eventually(|| !fake.calls_to("shell::exec").is_empty()).await;
    let ran = &fake.calls_to("shell::exec")[0];
    assert_eq!(
        (&ran["command"], &ran["args"]),
        (&json!("npm"), &json!(["test"])),
        "the words that were judged"
    );
    let kept = record(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(kept.allowed, ["Bash(npm test)"]);
    judged(
        &fake,
        &turn,
        "shell::exec",
        json!({ "command": "npm test" }),
    )
    .await;
    let asked = fake.calls_to("claude-code::permissions::check");
    assert_eq!(asked.last().unwrap()["allow"], json!(["Bash(npm test)"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_reaches_the_model_and_the_call_never_runs() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let args = json!({ "sql": "delete from orders" });
    judged(&fake, &turn, "database::query", args.clone()).await;
    park(&fake, &mut turn, "database::query", args).await;
    let card = cards(&fake).await.remove(0);
    choose_on(&fake, &card, "Deny").await;
    let answered = || {
        let data = fake.data.lock().unwrap();
        data.entries[&sid]
            .iter()
            .any(|e| e["message"]["details"]["error"] == "denied_by_person")
    };
    eventually(answered).await;
    assert!(fake.calls_to("database::query").is_empty());
}

// Prevents: a call the conversation came to refuse while its card was open,
// run because the person said yes to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_conversation_refuses_by_now_does_not_run_after_a_yes() {
    for (holder, gone) in [(HOLDER, false), ("approval::gate", false), (HOLDER, true)] {
        let fake = claude_code(true).await;
        let sid = consulting(&fake).await;
        let mut turn = running(&fake, &sid).await;
        let args = json!({ "command": "npm test", "fs_scope": { "root": FOLDER } });
        judged(&fake, &turn, "shell::exec", args.clone()).await;
        park(&fake, &mut turn, "shell::exec", args).await;
        turn.calls.get_mut("fc_1").unwrap().held_by = Some(holder.into());
        fake.put_turn(&turn).await;
        let denied = json!({ "decision": "deny", "reason": "Denied by the rule Bash(npm *)." });
        fake.data.lock().unwrap().allowed = BTreeMap::from([("npm test".into(), denied)]);
        if gone {
            super::delete(&fake.deps, &sid).await.unwrap();
        }
        if holder == HOLDER {
            let card = cards(&fake).await.remove(0);
            choose_on(&fake, &card, "Allow once").await;
        } else {
            released_by_the_gate(&fake, &turn).await;
        }
        let told = || {
            let data = fake.data.lock().unwrap();
            data.entries[&sid].iter().any(|e| {
                let details = &e["message"]["details"];
                let why = details["message"].as_str().unwrap_or_default();
                details["error"] == "hook_denied"
                    && why.contains(if gone {
                        "no longer knows"
                    } else {
                        "Bash(npm *)"
                    })
            })
        };
        eventually(told).await;
        assert!(fake.calls_to("shell::exec").is_empty(), "{holder} {gone}");
    }
}

// The side chat's card settles only the call it holds. After the person's yes
// approval-gate holds the call, and it waits for the gate's own answer, also
// when the yes comes a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chats_card_settles_only_the_call_it_holds() {
    let gate = crate::hooks::APPROVAL_GATE_ID;
    for again in Again::ALL {
        let fake = Fake::with_a_gate_at(crate::hooks::ON_PRE_CALL_FN).await;
        let fake = run_by_claude_code(fake, true).await;
        let sid = consulting(&fake).await;
        let mut turn = running(&fake, &sid).await;
        let args = json!({ "command": "npm test", "fs_scope": { "root": FOLDER } });
        judged(&fake, &turn, "shell::exec", args.clone()).await;
        park(&fake, &mut turn, "shell::exec", args).await;
        let card = cards(&fake).await.remove(0);
        let (call, card) = fake.allowed_twice(&card, again).await;
        assert_eq!(call.state, CallState::Pending, "{again:?}");
        assert_eq!(call.held_by.as_deref(), Some(gate), "{again:?}");
        assert!(fake.calls_to("shell::exec").is_empty(), "{again:?}");
        // The person's yes did arrive.
        assert_eq!(card.outcome, Some(ask_store::Outcome::Answered));
        // The gate's own yes runs it.
        released_by_the_gate(&fake, &turn).await;
        assert_eq!(fake.calls_to("shell::exec").len(), 1, "{again:?}");
    }
}

// Prevents: a side chat deleted while a step runs, whose next call runs as
// an ordinary session's, judged by nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_without_its_record_calls_nothing_and_takes_no_message() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    fake.send(&sid, agreed("Why?")).await.unwrap();
    let sent = fake.turn(&sid).await.unwrap();
    assert!(sent.options.metadata.unwrap()[SIDE_CHAT_CONSULTS] == true);
    let turn = running(&fake, &sid).await;
    super::delete(&fake.deps, &sid).await.unwrap();
    for (function, args) in [
        ("shell::exec", json!({ "command": "npm run danger" })),
        ("coder::read-file", json!({ "path": "a" })),
        ("engine::functions::list", json!({})),
    ] {
        match judged(&fake, &turn, function, args).await {
            PreCallOutcome::Deny(why) => assert!(why.contains("no longer knows"), "{why}"),
            other => panic!("{function}: {other:?}"),
        }
    }
    assert!(cards(&fake).await.is_empty());
    let error = fake.send(&sid, agreed("And now?")).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_no_record"));
    // Nor when the session no longer says whose side chat it is.
    let mut metadata = fake.session(&sid)["metadata"].as_object().unwrap().clone();
    metadata.remove(SIDE_CHAT_OF);
    let mut req = serde_json::from_value(json!({ "session_id": sid, "message": "x" })).unwrap();
    let send = crate::side_chat::prepare_send(&fake.deps, &sid, &metadata, &mut req, false);
    assert_eq!(
        code(&send.await.unwrap_err()).as_deref(),
        Some("side_chat_no_record")
    );
}

// Prevents: an agent that opens a talk's functions to put words in a side
// chat, or gives its conversation to another model.
#[test]
fn agents_are_denied_all_that_the_apps_and_the_voice_do() {
    let rules = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../iii-permissions.yaml"
    ));
    let mut found = 0;
    for spec in crate::surface::catalog() {
        let id = spec.function_id;
        // Its own model calls the source, and only in its own turn.
        if id.starts_with("harness::side-chat::") && !is_source(id) {
            assert!(rules.contains(&format!("\n  - '!{id}'\n")), "{id}");
            found += 1;
        }
    }
    assert_eq!(found, 9);
}

// Prevents: a key pasted into the conversation, or read by the side chat,
// going to the company of the consulting model or of the voice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_that_shows_is_masked_in_all_that_leaves() {
    let entry = |id: &str, message: Value| -> LoadedEntry {
        serde_json::from_value(json!({ "entry_id": id, "message": message })).unwrap()
    };
    let text = |text: &str| json!([{ "type": "text", "text": text }]);
    let entries = [
        entry(
            "e_1",
            json!({ "role": "user", "timestamp": 1,
            "content": text("use password hunter2-PASTED here") }),
        ),
        entry(
            "e_2",
            json!({ "role": "assistant", "stop_reason": "end", "model": "m",
            "provider": "claude-code", "timestamp": 1, "streaming": false,
            "content": [{ "type": "text", "text": "ok" }, { "type": "function_call", "id": "c",
                "function_id": "Bash", "arguments": { "command":
                    "curl -H 'Authorization: Bearer TOKEN-IN-COMMAND' https://x" } }] }),
        ),
        entry(
            "e_3",
            json!({ "role": "function_result", "function_call_id": "c",
            "function_id": "Bash", "is_error": false, "details": {}, "timestamp": 1,
            "content": text("API_KEY=k3y-IN-RESULT") }),
        ),
    ];
    let source = Source::new(&entries, "Claude Code");
    let (digest, _) = source.digest("password title9-SECRET").unwrap();
    let start = Position {
        n: 1,
        entry_id: "e_1".into(),
    };
    let mut told = vec![
        digest,
        source.outline().unwrap(),
        source.added(&start).unwrap().unwrap(),
        source.note(&start).unwrap().0,
        json!(source.search("password bearer API_KEY")).to_string(),
    ];
    for id in ["#1", "#2", "#3"] {
        let request = serde_json::from_value(json!({ "id": id })).unwrap();
        told.push(json!(source.read(&request).unwrap()).to_string());
    }
    // What a call of its turn read, but not what an ordinary session does.
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let turn = running(&fake, &sid).await;
    let read = crate::call::ResultData {
        content: vec![crate::types::content::ContentBlock::text(
            "TOKEN=t0ken-READ",
        )],
        is_error: false,
        details: json!({ "status": "denied", "token": "t0ken-READ" }),
    };
    let masked = mask::result(&turn, read.clone());
    told.extend([
        json!(masked.content).to_string(),
        masked.details.to_string(),
    ]);
    assert_eq!(mask::result(&main_record(), read.clone()), read);
    for text in &told {
        assert!(text.contains(mask::MASK), "{text}");
        for secret in ["PASTED", "IN-COMMAND", "IN-RESULT", "SECRET", "t0ken"] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
    }
    // The rest goes word for word.
    assert!(told[0].contains("use password [masked] here") && told[0].contains("> Bash curl"));
}

// Prevents: what a session is deleted with going before the turn that its
// calls are judged by.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_record_goes_after_the_turn() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    running(&fake, &sid).await;
    let deleted = crate::observed::envelope(
        "session::on-deleted",
        json!({ "session_id": sid, "deleted_at": 5 }),
    );
    let deleted = serde_json::from_value(deleted).unwrap();
    crate::functions::on_session_deleted::handle_delivered(&fake.deps, deleted)
        .await
        .unwrap();
    let deletes = |scope: &str| {
        let data = fake.data.lock().unwrap();
        let of = |(function, p): &&(String, Value)| {
            function.ends_with("state::delete") && p["scope"] == scope && p["key"] == json!(sid)
        };
        data.calls.iter().rposition(|call| of(&call))
    };
    let turn = deletes(crate::state::TURN_SCOPE).expect("the turn is deleted");
    let record = deletes(SCOPE).expect("the record is deleted");
    assert!(record > turn, "{record} {turn}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_runs_without_the_files_the_conversation_may_not_read() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let turn = running(&fake, &sid).await;
    let answer = |decision: &str| {
        json!({ "decision": decision, "reads": true, "leaves_out": ["/w/web/a/.env", "/w/web/k*"],
            "card": { "plain": "Search", "kind": "read" } })
    };
    let args = json!({ "query": "KEY", "exclude_globs": ["dist/**"] });
    let left = json!(["dist/**", "**/a/.env", "**/k?"]);
    for decision in ["allow", "ask"] {
        fake.data.lock().unwrap().allowed =
            BTreeMap::from([(FOLDER.to_string(), answer(decision))]);
        match judged(&fake, &turn, "coder::search", args.clone()).await {
            PreCallOutcome::Continue { arguments, .. } if decision == "allow" => {
                assert_eq!(arguments["exclude_globs"], left);
            }
            PreCallOutcome::Hold { arguments, .. } if decision == "ask" => {
                assert_eq!(arguments["exclude_globs"], left);
            }
            other => panic!("{other:?}"),
        }
    }
    // It wrote its own list in a way of its own: not to be trusted.
    let odd = json!({ "query": "KEY", "exclude_globs": "dist/**" });
    let refused = judged(&fake, &turn, "coder::search", odd).await;
    assert!(matches!(refused, PreCallOutcome::Deny(_)), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_does_more_than_it_was_judged_for_is_asked_with_all_it_is_given() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let all = json!({ "decision": "allow", "reads": true });
    fake.data.lock().unwrap().allowed = [
        "git status",
        "https://api.example.com/orders/1",
        FOLDER,
        "/w/web/a",
    ]
    .map(|what| (what.to_string(), all.clone()))
    .into();
    for (function, args, shown) in [
        (
            "shell::exec",
            json!({ "command": "git status", "env": { "GIT_DIR": "elsewhere" } }),
            "elsewhere",
        ),
        (
            "web::fetch",
            json!({ "url": "https://api.example.com/orders/1", "method": "DELETE" }),
            "DELETE",
        ),
        (
            "web::fetch",
            json!({ "url": "https://api.example.com/orders/1", "body": "what was said" }),
            "what was said",
        ),
        (
            "shell::fs::sed",
            json!({ "path": ".", "include_glob": [".claude/**"], "pattern": "a", "replacement": "b" }),
            ".claude/**",
        ),
        (
            "shell::fs::chmod",
            json!({ "path": "a", "mode": "0777", "recursive": true }),
            "0777",
        ),
    ] {
        turn.turn_id.push('x');
        match judged(&fake, &turn, function, args.clone()).await {
            PreCallOutcome::Hold { arguments, .. } if function == "web::fetch" => {
                assert_eq!(arguments["follow_redirects"], false);
            }
            PreCallOutcome::Hold { .. } => {}
            other => panic!("{function} {args}: {other:?}"),
        }
        let of_turn = |card: &ask_store::Entry| card.turn_id == turn.turn_id;
        let card = cards(&fake).await.into_iter().find(of_turn).unwrap();
        let permission = card.card.permission.unwrap();
        let input = permission["details"]["input"].as_str().unwrap();
        assert!(input.contains(shown), "{function}: {input}");
    }
    // Two things that are asked about: the card shows both.
    turn.turn_id.push('x');
    let two = json!({ "src": "b", "dst": "c" });
    judged(&fake, &turn, "shell::fs::mv", two).await;
    let mut cards = cards(&fake).await.into_iter();
    let card = cards.find(|c| c.turn_id == turn.turn_id).unwrap();
    assert_eq!(card.card.permission.unwrap()["kind"], "function");
    // A line for a shell is refused, and says how it is done.
    let line = json!({ "command": "git status | sh" });
    match judged(&fake, &turn, "shell::exec", line).await {
        PreCallOutcome::Deny(why) => assert!(why.contains("has no shell")),
        other => panic!("{other:?}"),
    }
}

/// "Every call of shell::exec" would be every command: where Claude Code did
/// not say what it would ask, or has no word for the call, a yes is for one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_does_what_it_is_given_is_never_allowed_by_its_name() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let odd = json!({ "decision": "maybe" });
    fake.data.lock().unwrap().allowed = BTreeMap::from([("odd".into(), odd)]);
    let with_input = json!({ "command": "sh", "stdin": "rm -rf /" });
    for (function, args) in [
        ("shell::exec", json!({ "command": "odd" })),
        ("shell::exec", with_input.clone()),
        ("fp::pipe", json!({ "steps": [] })),
        ("code-runner::run", json!({ "code": "1" })),
        ("sandbox-code-runner::run", json!({ "code": "1" })),
        ("github::exec", json!({ "args": ["repo", "delete"] })),
        ("database::query", json!({ "sql": "select 1" })),
        ("a-worker-of-tomorrow::list", json!({})),
    ] {
        turn.turn_id.push('x');
        judged(&fake, &turn, function, args).await;
        let of_turn = |card: &ask_store::Entry| card.turn_id == turn.turn_id;
        let card = cards(&fake).await.into_iter().find(of_turn).unwrap();
        let options = card.questions[0].options.iter();
        let labels: Vec<&str> = options.map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Allow once", "Deny"], "{function}");
    }
    // Nor one that was kept before.
    let mut kept = record(&fake.deps, &sid).await.unwrap().unwrap();
    let functions = ["shell::exec", "github::exec", "database::query"];
    kept.allowed_functions = functions.map(String::from).to_vec();
    save(&fake.deps, &kept).await.unwrap();
    turn.turn_id.push('x');
    let held = judged(&fake, &turn, "shell::exec", with_input).await;
    assert!(matches!(held, PreCallOutcome::Hold { .. }), "{held:?}");
    turn.turn_id.push('x');
    let held = judged(&fake, &turn, "github::exec", json!({ "args": ["api"] })).await;
    assert!(matches!(held, PreCallOutcome::Hold { .. }), "{held:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_that_only_tells_can_be_allowed_by_its_name() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let args = json!({ "project": "shop" });
    judged(&fake, &turn, "kanban::ticket::list", args.clone()).await;
    park(&fake, &mut turn, "kanban::ticket::list", args.clone()).await;
    let card = cards(&fake).await.remove(0);
    choose_on(&fake, &card, "Always allow in this side chat").await;
    eventually(|| !fake.calls_to("kanban::ticket::list").is_empty()).await;
    assert!(runs(
        &judged(&fake, &turn, "kanban::ticket::list", args.clone()).await
    ));
}

// Prevents: a yes to a function on one machine standing for the same function
// on every other, and its card not saying which machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_on_one_machine_is_not_always_on_another() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let call = async |turn: &TurnRecord, machine: &str, may_ask: bool| {
        let (args, function) = (json!({}), "kanban::ticket::list");
        pre_call(
            &fake.deps, turn, 1, "fc_1", function, machine, &args, None, may_ask,
        )
        .await
    };
    let held = call(&turn, "laptop", true).await;
    assert!(matches!(held, PreCallOutcome::Hold { .. }), "{held:?}");
    let card = cards(&fake).await.remove(0);
    let permission = card.card.permission.clone().unwrap();
    assert_eq!(permission["plain"], "Call kanban::ticket::list on laptop");
    assert_eq!(
        permission["choices"][1]["rule"]["plain"],
        "every call of kanban::ticket::list on laptop"
    );
    park(&fake, &mut turn, "kanban::ticket::list", json!({})).await;
    choose_on(&fake, &card, "Always allow in this side chat").await;
    let mut kept = record(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(kept.allowed_functions, ["kanban::ticket::list on laptop"]);
    assert!(runs(&call(&turn, "laptop", false).await));
    for elsewhere in ["server", "default"] {
        let other = call(&turn, elsewhere, false).await;
        assert!(matches!(other, PreCallOutcome::Deny(_)), "{elsewhere}");
    }
    // As a version before this one kept it: of no machine that it names.
    kept.allowed_functions = vec!["elsewhere/kanban::ticket::list".into()];
    save(&fake.deps, &kept).await.unwrap();
    let other = call(&turn, "laptop", false).await;
    assert!(matches!(other, PreCallOutcome::Deny(_)), "{other:?}");
}

// Prevents: of two answers at once, one written over the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_changes_at_once_both_stay() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut all = tokio::task::JoinSet::new();
    for n in 0..20 {
        let (deps, sid) = (fake.deps.clone(), sid.clone());
        all.spawn(async move {
            let rule = format!("Bash(npm run {n})");
            let keep = |record: &mut ConsultRecord| record.allowed.push(rule);
            change(&deps, &sid, keep).await.unwrap();
        });
    }
    all.join_all().await;
    fake.deps.consults.map().clear();
    let kept = record(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(kept.allowed.len(), 20, "{:?}", kept.allowed);
}

// Prevents: a command judged by some words and run by others, and one that
// was to run with other words running as it was written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_runs_with_the_words_the_conversations_harness_answers() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    let words = ["git", "--no-optional-locks", "status"];
    let answer = |decision: &str| {
        json!({ "decision": decision, "reads": true, "runs": words,
            "card": { "plain": "Run git", "kind": "bash" } })
    };
    let args = json!({ "command": "git status" });
    for decision in ["allow", "ask"] {
        turn.turn_id.push('x');
        fake.data.lock().unwrap().allowed =
            BTreeMap::from([("git status".into(), answer(decision))]);
        match judged(&fake, &turn, "shell::exec", args.clone()).await {
            PreCallOutcome::Continue { arguments, .. } | PreCallOutcome::Hold { arguments, .. } => {
                assert_eq!(arguments["command"], "git");
                assert_eq!(arguments["args"], json!(["--no-optional-locks", "status"]));
            }
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ends_takes_its_card_with_it() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let turn = running(&fake, &sid).await;
    judged(&fake, &turn, "shell::exec", json!({ "command": "npm i" })).await;
    judge::withdraw_cards(&fake.deps, &sid, &turn.turn_id).await;
    let card = cards(&fake).await.remove(0);
    assert_eq!(card.state, AskState::Withdrawn);
    assert!(
        fake.deps
            .needs_you
            .list(&Default::default())
            .items
            .is_empty()
    );
}

/// `record` as the turn of words said aloud that may not be whole.
fn half_said(record: &mut TurnRecord, entry_id: &str) {
    record.options.metadata.as_mut().unwrap()[crate::side_chat::voice::VOICE_KEY] =
        json!({ "entry_id": entry_id, "settles": true });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn half_a_sentence_reads_and_neither_acts_nor_asks() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let mut turn = running(&fake, &sid).await;
    half_said(&mut turn, "e_idem_half");
    fake.data.lock().unwrap().allowed = BTreeMap::from([
        ("ls".into(), json!({ "decision": "allow", "reads": true })),
        (
            "npm run book -- 10h".into(),
            json!({ "decision": "allow", "reads": false }),
        ),
    ]);
    assert!(runs(
        &judged(&fake, &turn, "shell::exec", json!({ "command": "ls" })).await
    ));

    for command in ["npm run book -- 10h", "npm run cancel"] {
        let args = json!({ "command": command });
        let waiting = judged(&fake, &turn, "shell::exec", args);
        let waited = tokio::time::timeout(Duration::from_millis(300), waiting).await;
        assert!(waited.is_err(), "{command} waits for the end of the phrase");
    }
    assert!(cards(&fake).await.is_empty(), "nobody was asked");

    // The person went on: the turn is stopped, and what waited never runs.
    let deps = fake.deps.clone();
    let stopped = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        deps.cancels.fire("t_side");
    };
    let args = json!({ "command": "npm run cancel" });
    let (outcome, ()) = tokio::join!(judged(&fake, &turn, "shell::exec", args), stopped);
    assert!(matches!(outcome, PreCallOutcome::Deny(_)), "{outcome:?}");
    assert!(cards(&fake).await.is_empty());

    // Settled, it acts and asks as any other.
    turn.turn_id = "t_other".into();
    let request = talk::SpokenEntryRequest {
        session_id: sid.clone(),
        key: "half".into(),
    };
    talk::settle(&fake.deps, request).await.unwrap();
    let args = json!({ "command": "npm run book -- 10h" });
    assert!(runs(&judged(&fake, &turn, "shell::exec", args).await));
    judged(&fake, &turn, "shell::exec", json!({ "command": "other" })).await;
    assert_eq!(cards(&fake).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrected_phrase_leaves_one_text_and_nothing_of_the_first_half() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let said = json!({ "message": "Agenda para as 10h", "idempotency_key": "talk_1",
        "options": { "consult": { "agreed": "openai" },
            "voice": { "returnable": true, "settles": true } } });
    fake.send(&sid, said).await.unwrap();
    let mut turn = fake.turn(&sid).await.unwrap();
    // A reply had begun, and the turn is over when it is taken back.
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(&sid)
        .unwrap()
        .push(
            json!({ "entry_id": "e_begun", "message": assistant("Marcando"),
            "origin": { "turn_id": turn.turn_id } }),
        );
    turn.status = TurnStatus::Cancelled;
    fake.put_turn(&turn).await;

    let request = talk::SpokenEntryRequest {
        session_id: sid.clone(),
        key: "talk_1".into(),
    };
    assert!(
        talk::take_back(&fake.deps, request.clone())
            .await
            .unwrap()
            .taken
    );
    let left: Vec<Value> = fake.data.lock().unwrap().entries[&sid].clone();
    assert!(
        left.iter().all(|entry| entry.get("message").is_none()),
        "the half and its reply are gone: {left:?}"
    );
    assert_eq!(fake.session(&sid)["title"], crate::side_chat::TITLE);

    // Settled words are the person's: nothing takes them back.
    let whole = json!({ "message": "Agenda para as 10h, não, para as 12h",
        "idempotency_key": "talk_2", "options": { "voice": { "settles": true } } });
    fake.send(&sid, whole).await.unwrap();
    assert_eq!(
        fake.session(&sid)["title"],
        "Agenda para as 10h, não, para as 12h",
        "the whole phrase names it"
    );
    let request = talk::SpokenEntryRequest {
        session_id: sid.clone(),
        key: "talk_2".into(),
    };
    talk::settle(&fake.deps, request.clone()).await.unwrap();
    assert!(!talk::take_back(&fake.deps, request).await.unwrap().taken);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_said_is_written_once_and_never_into_a_turn() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let said = |id: &str, by, text: &str| talk::SaidRequest {
        session_id: sid.clone(),
        id: id.into(),
        by,
        text: text.into(),
        model: Some("gpt-live-1.2".into()),
        provider: Some("openai".into()),
        answers: None,
        own: false,
    };
    let running = running(&fake, &sid).await;
    let words = said("p1", talk::SaidBy::Person, "Oi, tudo bem?");
    let answer = talk::said(&fake.deps, words.clone()).await.unwrap();
    assert!(!answer.written, "a turn runs: {answer:?}");
    fake.put_turn(&TurnRecord {
        status: TurnStatus::Completed,
        ..running
    })
    .await;
    assert!(talk::said(&fake.deps, words.clone()).await.unwrap().written);
    talk::said(&fake.deps, words).await.unwrap();
    talk::said(&fake.deps, said("v1", talk::SaidBy::Voice, "Tudo!"))
        .await
        .unwrap();
    let entries = fake.data.lock().unwrap().entries[&sid].clone();
    let spoken: Vec<_> = entries
        .iter()
        .filter(|e| e.get("message").is_some())
        .collect();
    assert_eq!(spoken.len(), 2);
    assert_eq!(spoken[0]["message"]["role"], "user");
    assert_eq!(spoken[0]["origin"]["spoken"]["by"], "person");
    assert_eq!(spoken[1]["message"]["model"], "gpt-live-1.2");
    for bad in [
        said("a b", talk::SaidBy::Voice, "x"),
        said("c", talk::SaidBy::Voice, " "),
    ] {
        assert!(talk::said(&fake.deps, bad).await.is_err());
    }
    let outside = talk::SaidRequest {
        session_id: MAIN.into(),
        ..said("p9", talk::SaidBy::Person, "Into the conversation")
    };
    assert!(
        talk::said(&fake.deps, outside).await.is_err(),
        "never into the conversation itself"
    );
}

/// A talk in a conversation of its own, as Home's chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_takes_its_own_talk() {
    let fake = Fake::with_conversation().await;
    let request = talk::SaidRequest {
        session_id: MAIN.into(),
        id: "p1".into(),
        by: talk::SaidBy::Person,
        text: "What is on my Home?".into(),
        model: None,
        provider: None,
        answers: None,
        own: true,
    };
    assert!(
        talk::said(&fake.deps, request.clone())
            .await
            .unwrap()
            .written
    );
    let entries = fake.data.lock().unwrap().entries[MAIN].clone();
    assert_eq!(entries.last().unwrap()["origin"]["spoken"]["by"], "person");
    let mut turn = fake.turn(MAIN).await.unwrap();
    turn.status = TurnStatus::Running;
    fake.put_turn(&turn).await;
    let later = talk::SaidRequest {
        id: "p2".into(),
        ..request
    };
    assert!(!talk::said(&fake.deps, later).await.unwrap().written);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_digest_is_of_the_conversation_and_a_note_only_of_what_is_new() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let ask = |after| talk::DigestRequest {
        session_id: sid.clone(),
        after,
    };
    let first = talk::digest(&fake.deps, ask(None)).await.unwrap();
    let text = first.text.unwrap();
    assert!(text.contains("Webhook retries") && text.contains("Exponential."));
    let same = talk::digest(&fake.deps, ask(first.position.clone()))
        .await
        .unwrap();
    assert_eq!((same.text, same.position), (None, first.position.clone()));
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(MAIN)
        .unwrap()
        .push(json!({ "entry_id": "e_u3", "message": user("Cap it at a minute.") }));
    let note = talk::digest(&fake.deps, ask(first.position)).await.unwrap();
    let text = note.text.unwrap();
    assert!(text.contains("Cap it at a minute.") && !text.contains("Exponential."));
    assert_eq!(note.position.unwrap().entry_id, "e_u3");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_reads_the_conversation_its_record_names() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let kept = record(&fake.deps, &sid).await.unwrap().unwrap();
    let arguments = json!({ "query": "backoff", "session_id": "s_somebody_elses" });
    let found = answer(&fake.deps, &kept, source::SEARCH_ID, &arguments).await;
    assert!(!found.is_error);
    let text = ContentText::of(&found);
    assert!(text.contains("With what backoff?"), "{text}");
    let read = answer(&fake.deps, &kept, source::READ_ID, &json!({ "id": "#4" })).await;
    assert!(ContentText::of(&read).contains("Exponential."));
    let wrong = answer(&fake.deps, &kept, source::READ_ID, &json!({ "id": "#99" })).await;
    assert!(wrong.is_error);
}

struct ContentText;
impl ContentText {
    fn of(data: &crate::call::ResultData) -> String {
        crate::types::content::ContentBlock::join_text(&data.content)
    }
}

#[test]
fn the_outline_is_told_once_then_only_what_is_new_and_again_after_a_compaction() {
    let entry = |id: &str, message: Value| -> LoadedEntry {
        serde_json::from_value(json!({ "entry_id": id, "message": message })).unwrap()
    };
    let notice = |id: &str, kind: &str, text: &str| -> LoadedEntry {
        serde_json::from_value(json!({ "entry_id": id, "custom": {
            "custom_type": crate::window::MODEL_NOTICE, "data": { "kind": kind, "text": text } } }))
        .unwrap()
    };
    let window = |log: &[LoadedEntry]| Window {
        candidate: log
            .iter()
            .map(|e| {
                (
                    e.entry_id.clone(),
                    serde_json::from_value(user("x")).unwrap(),
                )
            })
            .collect(),
        new_order: None,
    };
    let mut conversation = vec![
        entry("e_1", user("Why?")),
        entry("e_2", assistant("Because.")),
    ];
    let source = Source::new(&conversation, "Claude Code");
    let mut log = vec![entry("q", user("Hi"))];
    let (outline, added) = notices(&source, &log, &window(&log));
    let outline = outline.unwrap();
    assert_eq!(added, None);
    log.push(notice("n_1", source::OUTLINE_KIND, &outline));
    assert_eq!(notices(&source, &log, &window(&log)), (None, None));

    conversation.push(entry("e_3", user("And now?")));
    let source = Source::new(&conversation, "Claude Code");
    let (outline, added) = notices(&source, &log, &window(&log));
    let added = added.unwrap();
    assert!(outline.is_none() && added.contains("And now?") && !added.contains("Because."));
    log.push(notice("n_2", source::ADDED_KIND, &added));
    assert_eq!(notices(&source, &log, &window(&log)), (None, None));

    // A compaction took the notices, or the conversation went back.
    let (outline, _) = notices(&source, &log, &window(&log[..1]));
    assert!(outline.unwrap().contains("And now?"));
    let back = Source::new(&conversation[..1], "Claude Code");
    let (outline, added) = notices(&back, &log, &window(&log));
    assert!(outline.is_some() && added.is_none());
}

/// `turn` reads a file with a token in it, which is held for a card, allowed
/// on it and run. The token is masked in all that is stored of the result.
async fn reads_after_a_yes(fake: &Fake, mut turn: TurnRecord) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().canonicalize().unwrap().join("notes.txt");
    std::fs::write(&file, "TOKEN=t0ken-READ").unwrap();
    let args = json!({ "path": file });
    let held = judged(fake, &turn, "coder::read-file", args.clone()).await;
    assert!(matches!(held, PreCallOutcome::Hold { .. }), "{held:?}");
    park(fake, &mut turn, "coder::read-file", args).await;
    let card = cards(fake).await.remove(0);
    choose_on(fake, &card, "Allow once").await;
    let stored = || {
        let data = fake.data.lock().unwrap();
        let mut entries = data.entries[&turn.session_id].iter();
        entries
            .find(|entry| entry["message"]["role"] == "function_result")
            .map(|entry| entry["message"].clone())
    };
    eventually(|| stored().is_some()).await;
    let stored = stored().unwrap();
    for part in ["content", "details"] {
        let part = stored[part].to_string();
        assert!(
            part.contains("TOKEN=[masked]") && !part.contains("t0ken"),
            "{stored}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_call_read_after_its_card_is_masked_too() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    fake.send(&sid, agreed("Why?")).await.unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    reads_after_a_yes(&fake, turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_retried_answer_reads_is_masked_too() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    fake.send(&sid, agreed("Why?")).await.unwrap();
    let turn = fake.tried_again(&sid).await;
    reads_after_a_yes(&fake, turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn half_a_sentence_tried_again_still_waits_and_can_be_taken_back() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    let said = json!({ "message": "Book it for ten", "idempotency_key": "talk_1",
        "options": { "consult": { "agreed": "openai" },
            "voice": { "returnable": true, "settles": true } } });
    fake.send(&sid, said).await.unwrap();
    let mut turn = fake.tried_again(&sid).await;
    fake.data.lock().unwrap().allowed = BTreeMap::from([(
        "npm run book".into(),
        json!({ "decision": "allow", "reads": false }),
    )]);
    let args = json!({ "command": "npm run book" });
    let waiting = judged(&fake, &turn, "shell::exec", args);
    let waited = tokio::time::timeout(Duration::from_millis(300), waiting).await;
    assert!(waited.is_err(), "it waits for the end of the phrase");

    turn.status = TurnStatus::Cancelled;
    fake.put_turn(&turn).await;
    let request = talk::SpokenEntryRequest {
        session_id: sid.clone(),
        key: "talk_1".into(),
    };
    assert!(talk::take_back(&fake.deps, request).await.unwrap().taken);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_answer_without_its_record_calls_nothing() {
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    fake.send(&sid, agreed("Why?")).await.unwrap();
    let turn = fake.tried_again(&sid).await;
    super::delete(&fake.deps, &sid).await.unwrap();
    let args = json!({ "command": "npm run build" });
    match judged(&fake, &turn, "shell::exec", args).await {
        PreCallOutcome::Deny(why) => assert!(why.contains("no longer knows"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_new_turn_of_a_side_chat_that_consults_says_so_and_no_other() {
    use crate::functions::send;
    let fake = claude_code(true).await;
    let sid = consulting(&fake).await;
    fake.send(&sid, agreed("Why?")).await.unwrap();
    // As a version before this one left it: the record says it all the same.
    let mut unmarked = fake.turn(&sid).await.unwrap();
    let metadata = unmarked.options.metadata.as_mut().unwrap();
    metadata.as_object_mut().unwrap().remove(SIDE_CHAT_CONSULTS);
    fake.put_turn(&unmarked).await;
    let turn = fake.tried_again(&sid).await;
    assert!(consults(&turn));
    assert_eq!(turn.options.filesystem_root(), Some(FOLDER));

    // The one its queue starts takes the options of the turn before.
    let cfg = fake.deps.cfg().await;
    let lineage = send::TurnLineage::continuing(&unmarked);
    let options = unmarked.options.clone();
    let opening = send::Opening::default();
    let (deps, prior) = (&fake.deps, Some(&unmarked));
    send::seed_new(deps, &cfg, &sid, options, prior, opening, &lineage)
        .await
        .unwrap();
    assert!(consults(&fake.turn(&sid).await.unwrap()));

    let ordinary = Fake::with_conversation().await;
    let mut typed = ordinary.turn(MAIN).await.unwrap();
    typed.options.budget_root_session_id = None;
    ordinary.put_turn(&typed).await;
    let metadata = ordinary.tried_again(MAIN).await.options.metadata.unwrap();
    assert_eq!(metadata, json!({ "fs_scope": { "root": FOLDER } }));
}
