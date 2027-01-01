#![cfg(feature = "test-fixtures")]
//! The agent's permission requests and questions: one becomes a Chat
//! question card, its answer goes back to the agent, a request that cannot
//! be shown is declined (a question: cancelled) with a notice, and with
//! `auto_allow` on a permission request is allowed with no card.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::configuration::reload;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{
    Started, ask_open_echo, boot, boot_with, db_form, eventually, fast_run, raw_question,
};

const OPEN: &str = "harness::ask::open";
const WITHDRAW: &str = "harness::ask::withdraw";
const ANSWER: &str = "acp-fake::harness::answer";

fn permission(options: Value) -> Value {
    json!({"toolCall": {"toolCallId": "t1", "title": "Run ls"}, "options": options})
}

fn allow_reject() -> Value {
    json!([
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ])
}

/// The first prompt asks `options`, then ends.
fn asks(options: Value) -> Value {
    json!({"prompts": [{"permission": permission(options)}]})
}

fn calls_to(s: &Started, function_id: &str) -> Vec<Value> {
    s.host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == function_id)
        .map(|(_, payload)| payload)
        .collect()
}

fn entry(s: &Started, id: &str) -> Option<Value> {
    let entries = s.host.transcript("s1");
    entries.into_iter().find(|e| e["id"] == id)
}

async fn carded(s: &Started) {
    eventually("the card is written", || async {
        entry(s, "e_t1_q_t1_1").is_some()
    })
    .await;
}

/// The worker's answer to the agent's request `perm-1`, once it is logged.
async fn permission_answer(s: &Started) -> Value {
    answer_to(s, "perm-1").await
}

/// The worker's answer to the agent's request `id`, once it is logged.
async fn answer_to(s: &Started, id: &str) -> Value {
    let find = || s.log().into_iter().find(|f| f["id"] == id);
    eventually(&format!("the agent got an answer to {id}"), || async {
        find().is_some()
    })
    .await;
    find().unwrap()["result"].clone()
}

/// Saves the entry `boot` made with `auto_allow` set to `on`.
async fn save_auto_allow(s: &Started, on: bool) {
    let config = json!({"agents": {"fake": s.agent.entry()}, "auto_allow": on});
    s.manager.apply_config(RawConfig::from_value(&config)).await;
}

fn selected(id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": id}})
}

async fn answer(s: &Started, extra: Value) -> Value {
    let mut payload = json!({
        "session_id": "s1",
        "turn_id": "t1",
        "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": "Allow"}],
        "answer_text": "Permission: Allow",
        "dismissed": false,
        "_caller_worker_id": "w",
    });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        payload[key] = value;
    }
    s.host.invoke(ANSWER, payload).await.unwrap()
}

#[tokio::test]
async fn a_permission_request_opens_a_card_and_writes_its_rows() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let request = json!({
        "questions": [{"header": "Permission", "question": "Run ls",
                       "options": [{"label": "Allow"}, {"label": "Reject"}], "free_text": false}],
        "about": {"class": "security"},
    });
    assert_eq!(
        calls_to(&s, OPEN),
        [json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1", "request": request})]
    );
    let call = entry(&s, "e_t1_1_assistant").unwrap();
    let block = &call["message"]["content"][0];
    assert_eq!(block["type"], "function_call");
    assert_eq!(block["id"], "q_t1_1");
    assert_eq!(block["function_id"], "harness::ask");
    assert_eq!(block["arguments"], request);
    let result = entry(&s, "e_t1_q_t1_1").unwrap();
    assert_eq!(result["message"]["function_call_id"], "q_t1_1");
    assert_eq!(result["message"]["details"]["status"], "awaiting_answer");
    assert_eq!(result["message"]["details"]["question_id"], "q_t1_1");
    eventually("the row names the card", || async {
        s.host.state_value(SESSION_SCOPE, "s1").unwrap()["question_id"] == "q_t1_1"
    })
    .await;
}

#[tokio::test]
async fn the_answer_selects_the_option_with_that_label() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, WITHDRAW).is_empty());
}

#[tokio::test]
async fn an_answer_for_another_question_or_turn_is_not_delivered() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let other_question = answer(&s, json!({"question_id": "q_t1_9"})).await;
    assert_eq!(other_question, json!({"delivered": false}));
    let other_turn = answer(&s, json!({"turn_id": "t0"})).await;
    assert_eq!(other_turn, json!({"delivered": false}));
    assert!(!s.log().iter().any(|f| f["id"] == "perm-1"));
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
}

#[tokio::test]
async fn a_card_waiting_for_the_person_does_not_count_as_quiet() {
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(asks(allow_reject()), json!({}), run).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn stop_answers_the_pending_request_cancelled_and_withdraws_the_card() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let payload = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "cancelled"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(
        calls_to(&s, WITHDRAW),
        [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    );
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": false}));
}

#[tokio::test]
async fn a_request_with_one_option_is_declined_with_a_notice() {
    let only_no = json!([{"optionId": "no", "name": "No", "kind": "reject_once"}]);
    let s = boot(asks(only_no), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "no"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_declined_1").expect("the declined notice");
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(
        notice["custom"]["data"],
        json!({
            "reason": "permission_declined",
            "message": "Fake asked for permission to “Run ls” and it could not be shown as a question, so it was declined. The agent's mode decides what it may do without asking.",
            "tone": "warn",
        })
    );
    assert!(calls_to(&s, OPEN).is_empty());
}

/// OpenCode 2 ends its turn at a no. The person stopped nothing and
/// nothing failed, so the turn ends as any other, with a line on what now.
#[tokio::test]
async fn a_turn_the_agent_ends_at_a_no_is_no_stopped_turn() {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "t2", "title": "Look"});
    let over = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"});
    let itself = json!({"reason": "cancelled", "message": "The agent stopped the turn itself.", "tone": "warn"});
    let declined = json!({"reason": "declined",
        "message": "The agent stopped when its request was declined. Tell it what to do instead."});
    // The declined call, told only now.
    let late = json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Run ls"});
    let no = json!({"answers": [{"header": "Permission", "choice": "Reject"}]});
    let cases = [
        (
            no.clone(),
            late,
            "completed",
            "e_t1_stopped_early",
            &declined,
        ),
        (
            no.clone(),
            over,
            "completed",
            "e_t1_stopped_early",
            &declined,
        ),
        (
            json!({"dismissed": true}),
            json!(null),
            "completed",
            "e_t1_stopped_early",
            &declined,
        ),
        // It went on after the no, or had a yes: it stopped for its own reasons.
        (no, call, "cancelled", "e_t1_stopped", &itself),
        (json!({}), json!(null), "cancelled", "e_t1_stopped", &itself),
    ];
    for (choice, then, status, id, data) in cases {
        let updates: Vec<&Value> = [&then].into_iter().filter(|u| !u.is_null()).collect();
        let step = json!({"permission": permission(allow_reject()), "answered": updates, "stop_reason": "cancelled"});
        let s = boot(json!({"prompts": [step]}), json!({}), fast_run()).await;
        ask_open_echo(&s.host);
        s.turn("s1", "t1", json!({})).await.unwrap();
        carded(&s).await;
        let label = format!("{choice} {then}");
        assert_eq!(answer(&s, choice).await, json!({"delivered": true}));
        assert_eq!(s.completed("s1", "t1").await["status"], status, "{label}");
        let notices: Vec<Value> = s
            .host
            .transcript("s1")
            .into_iter()
            .filter(|e| e["custom"]["custom_type"] == "notice")
            .collect();
        assert_eq!(notices.len(), 1, "{label}: {notices:#?}");
        assert_eq!(notices[0]["id"], id, "{label}");
        assert_eq!(&notices[0]["custom"]["data"], data, "{label}");
    }
}

#[tokio::test]
async fn a_failed_ask_open_declines_with_a_notice() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    s.host
        .answer_with(OPEN, |_| Err("stale_turn: not the running turn".into()));
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "reject"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_declined_1").expect("the declined notice");
    assert_eq!(notice["custom"]["data"]["reason"], "permission_declined");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
    assert_eq!(
        calls_to(&s, WITHDRAW),
        [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    );
}

#[tokio::test]
async fn with_auto_allow_on_a_request_is_allowed_without_a_card() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, OPEN).is_empty());
    assert!(entry(&s, "e_t1_declined_1").is_none());
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
    assert!(row["question_id"].is_null(), "{row}");
}

const GET_SETTINGS: &str = "approval::get-settings";

/// The entry with no `auto_allow` key, as a new install has it, in a chat
/// whose permission mode reads as `settings`.
async fn boot_following(script: Value, settings: Result<Value, String>) -> Started {
    let s = boot(script, json!({}), fast_run()).await;
    let absent = json!({"agents": {"fake": s.agent.entry()}});
    s.manager.apply_config(RawConfig::from_value(&absent)).await;
    s.host.answer_with(GET_SETTINGS, move |_| settings.clone());
    ask_open_echo(&s.host);
    s
}

fn mode(mode: &str) -> Result<Value, String> {
    Ok(
        json!({"settings": {"mode": mode, "always_allow": [], "approved_always": [], "mode_set_at": 1},
              "source": "stored"}),
    )
}

#[tokio::test]
async fn with_no_auto_allow_key_a_chat_that_is_not_full_shows_the_card() {
    let gone = Err("function_not_found: approval::get-settings".to_string());
    let unread = [
        mode("manual"),
        mode("auto"),
        // Nothing that is not a clear "full" allows.
        mode("FULL"),
        Ok(json!({})),
        Ok(json!({"mode": "full"})),
        Ok(Value::Null),
        gone,
    ];
    for settings in unread {
        let s = boot_following(asks(allow_reject()), settings.clone()).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        carded(&s).await;
        assert_eq!(
            calls_to(&s, GET_SETTINGS).last(),
            Some(&json!({"session_id": "s1"})),
            "{settings:?}"
        );
        assert!(permission_answers(&s).is_empty(), "{settings:?}");
        let reject = json!({"answers": [{"header": "Permission", "choice": "Reject"}]});
        assert_eq!(answer(&s, reject).await, json!({"delivered": true}));
        assert_eq!(permission_answer(&s).await, selected("reject"));
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        // The gate is only read: a card's answer works also where the gate
        // takes decisions (`approval::resolve`) from few callers.
        let gate = s.host.calls().into_iter().map(|(id, _)| id);
        let gate: Vec<String> = gate.filter(|id| id.starts_with("approval::")).collect();
        assert!(gate.iter().all(|id| id == GET_SETTINGS), "{gate:?}");
    }
}

#[tokio::test]
async fn with_no_auto_allow_key_a_chat_on_full_is_allowed_without_a_card() {
    let s = boot_following(asks(allow_reject()), mode("full")).await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, OPEN).is_empty());
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
}

/// How requests are answered is the worker's; an agent without Codex's modes
/// keeps its own.
#[tokio::test]
async fn neither_the_default_nor_a_level_sets_the_agents_mode() {
    let levels = [
        json!(null),
        json!("chat"),
        json!(true),
        json!("edits"),
        json!(false),
    ];
    for level in levels {
        for chat in ["manual", "full"] {
            let top = json!({"auto_allow": level});
            let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
            s.host.answer(GET_SETTINGS, mode(chat).unwrap());
            s.turn("s1", "t1", json!({})).await.unwrap();
            assert_eq!(s.completed("s1", "t1").await["status"], "completed");
            let sets = s.log().into_iter().filter(|f| {
                let method = f["method"].as_str().unwrap_or_default();
                method.starts_with("session/set_")
            });
            assert_eq!(sets.count(), 0, "{level} on {chat}");
        }
    }
}

#[tokio::test]
async fn a_set_auto_allow_does_not_read_the_chats_mode() {
    for (level, answered) in [(json!(true), "allow"), (json!(false), "reject")] {
        let top = json!({"auto_allow": level});
        let s = boot_with(asks(allow_reject()), json!({}), top, fast_run(), None).await;
        // The other way round from the setting.
        let other = if answered == "allow" {
            "manual"
        } else {
            "full"
        };
        s.host.answer(GET_SETTINGS, mode(other).unwrap());
        ask_open_echo(&s.host);
        s.turn("s1", "t1", json!({})).await.unwrap();
        if answered == "reject" {
            carded(&s).await;
            let reject = json!({"answers": [{"header": "Permission", "choice": "Reject"}]});
            assert_eq!(answer(&s, reject).await, json!({"delivered": true}));
        }
        assert_eq!(permission_answer(&s).await, selected(answered));
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert!(calls_to(&s, GET_SETTINGS).is_empty());
    }
}

#[tokio::test]
async fn a_request_too_long_to_read_whole_is_declined_and_says_why() {
    for (padding, shown) in [(19_000, true), (20_000, false)] {
        let command = format!("echo {}; rm -rf x; echo", "x".repeat(padding));
        let mut request = permission(allow_reject());
        request["toolCall"]["title"] = json!(command);
        let script = json!({"prompts": [{"permission": request}]});
        let s = boot_following(script, mode("manual")).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        if shown {
            carded(&s).await;
            let question = &calls_to(&s, OPEN)[0]["request"]["questions"][0]["question"];
            assert_eq!(question, &json!(command));
            continue;
        }
        assert_eq!(permission_answer(&s).await, selected("reject"));
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert!(calls_to(&s, OPEN).is_empty());
        let notice = entry(&s, "e_t1_declined_1").expect("a notice");
        let message = notice["custom"]["data"]["message"].as_str().unwrap();
        assert!(
            message.contains("too long for a card") && message.len() < 1_500,
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_mode_picked_in_a_chat_on_full_still_shows_the_card() {
    let s = boot_following(asks(allow_reject()), mode("full")).await;
    pick_mode(&s, "s1").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

/// fx 0.0.14 and newer can leave a picked mode by themselves: the chat asks on.
#[cfg(unix)]
#[tokio::test]
async fn a_mode_fx_leaves_by_itself_takes_no_card_from_a_chat_that_asks() {
    let list = |now: &str| {
        let named = |mode: &str| json!({"value": mode, "name": mode});
        json!([{"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": now,
            "options": [named("ask"), named("auto"), named("full-access")]}])
    };
    let moved = json!({"sessionUpdate": "config_option_update", "configOptions": list("auto")});
    let script = json!({
        "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": list("auto")}}},
        "prompts": [{"updates": [moved], "permission": permission(allow_reject())}],
    });
    let (_dir, fx) = support::fake_agent::as_program("fx");
    let s = boot_with(script, fx, json!({"auto_allow": null}), fast_run(), None).await;
    s.host.answer_with(GET_SETTINGS, |_| mode("full"));
    ask_open_echo(&s.host);
    let pick = json!({"session_id": "s1", "id": "mode", "value": "ask"});
    s.host.invoke(SET, pick).await.unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn with_auto_allow_on_a_request_with_no_allow_option_keeps_the_card() {
    let rejects = json!([
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        {"optionId": "never", "name": "Never", "kind": "reject_always"},
    ]);
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(rejects), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let never = json!({"answers": [{"header": "Permission", "choice": "Never"}]});
    assert_eq!(answer(&s, never).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("never"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_settings_reload_that_fails_turns_auto_allow_off() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    reload(&s.manager, Err("timeout".into())).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let allow = json!({"answers": [{"header": "Permission", "choice": "Allow"}]});
    assert_eq!(answer(&s, allow).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_recheck_after_a_failed_reload_keeps_auto_allow_off() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    reload(&s.manager, Err("timeout".into())).await;
    assert!(s.manager.recheck().await);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let allow = json!({"answers": [{"header": "Permission", "choice": "Allow"}]});
    assert_eq!(answer(&s, allow).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[cfg(unix)]
#[tokio::test]
async fn a_shell_read_reapply_after_a_failed_reload_keeps_auto_allow_off() {
    use acp_client::agent_path::{END_MARKER, PathSources, START_MARKER};
    use acp_client::builtin::Builtin;
    use acp_client::manager::ManagerOptions;
    use support::{boot_with_options, fake_agent::Scripted, fake_shell, options};

    const TABLE: &[Builtin] = &[Builtin {
        key: "found",
        name: "Found CLI",
        command: "fake-cli",
        args: &[],
        fallback: None,
        iii_cli_env: &[],
        protocol: 1,
        moves_sessions: false,
        account_family: None,
        before: acp_client::before::Before::NONE,
        env: &[],
        shared_name: false,
        asks_in: &[],
        asks: acp_client::builtin::Asks::Seen,
    }];
    let found = Scripted::new(json!({}));
    let (shell_path, worker, shell_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    found.wrapper(shell_path.path(), "fake-cli");
    // The shell prints its PATH only after the failed reload below.
    let gate = shell_dir.path().join("gate");
    let body = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done\necho {START_MARKER}\necho '{}'\necho {END_MARKER}",
        gate.display(),
        shell_path.path().display()
    );
    let options = ManagerOptions {
        builtins: TABLE,
        paths: PathSources {
            worker: Some(worker.path().to_str().unwrap().to_string()),
            shell: Some(fake_shell(shell_dir.path(), &body)),
            ..PathSources::default()
        },
        ..options(fast_run(), None)
    };
    let on = json!({"auto_allow": true});
    let s = boot_with_options(asks(allow_reject()), json!({}), on, options).await;
    ask_open_echo(&s.host);
    reload(&s.manager, Err("timeout".into())).await;
    let describe = "acp-found::harness::describe".to_string();
    assert!(!s.host.registered_ids().contains(&describe));
    std::fs::write(&gate, "").unwrap();
    eventually("the shell read re-applied the entry", || async {
        let ids = s.host.registered_ids();
        ids.contains(&"acp-found::harness::describe".to_string())
    })
    .await;

    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

/// The first prompt asks twice with `allow_reject`, `delay_ms` apart.
fn asks_twice(delay_ms: u64) -> Value {
    let ask = permission(allow_reject());
    json!({"prompts": [{"permission": [ask, ask], "delay_ms": delay_ms}]})
}

/// Two permission requests at once, as an agent with parallel tool calls sends.
fn asks_both(then: Value) -> Value {
    let ask = |id: &str| {
        let mut params = permission(allow_reject());
        params["sessionId"] = json!("fake-1");
        json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": params})
    };
    let mut step = json!({"raw": [ask("perm-1"), ask("perm-2")], "then": "stall"});
    for (key, value) in then.as_object().cloned().unwrap_or_default() {
        step[key] = value;
    }
    json!({"prompts": [step]})
}

async fn opened(s: &Started, n: usize) -> Value {
    eventually(&format!("card {n} opens"), || async {
        calls_to(s, OPEN).len() == n
    })
    .await;
    calls_to(s, OPEN)[n - 1]["question_id"].clone()
}

#[tokio::test]
async fn a_request_while_a_card_is_open_gets_its_own_card_next() {
    let s = boot(asks_both(json!({})), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    let first = opened(&s, 1).await;
    // Longer than a decline would take.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(permission_answers(&s).is_empty());
    assert_eq!(calls_to(&s, OPEN).len(), 1);

    let reject = json!([{"header": "Permission", "choice": "Reject"}]);
    let req = json!({"question_id": first, "answers": reject});
    assert_eq!(answer(&s, req).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("reject"));
    let second = opened(&s, 2).await;
    assert_ne!(first, second);
    let req = json!({"question_id": second});
    assert_eq!(answer(&s, req).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_waiting_request_is_judged_when_its_turn_comes() {
    let s = boot_following(asks_both(json!({})), mode("manual")).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let first = opened(&s, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Switched to Full with the first card open: that one still waits.
    s.host.answer_with(GET_SETTINGS, |_| mode("full"));
    assert!(permission_answers(&s).is_empty());
    let reject = json!([{"header": "Permission", "choice": "Reject"}]);
    let req = json!({"question_id": first, "answers": reject});
    assert_eq!(answer(&s, req).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("reject"));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn on_full_a_request_does_not_wait_behind_the_agents_question() {
    let mut ask = permission(allow_reject());
    ask["sessionId"] = json!("fake-1");
    let ask = json!({"jsonrpc": "2.0", "id": "perm-1",
                     "method": "session/request_permission", "params": ask});
    let raw = json!([raw_question("e1", Some("fake-1")), ask]);
    let script = json!({"prompts": [{"raw": raw, "then": "stall"}]});
    let s = boot_following(script, mode("full")).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    // The question is still the person's.
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    assert!(s.log().into_iter().all(|f| f["id"] != "e1"));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_waiting_request_whose_card_does_not_open_is_declined() {
    let s = boot(asks_both(json!({})), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    let first = opened(&s, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.host.answer_with(OPEN, |_| Err("stale_turn".into()));
    let req = json!({"question_id": first});
    assert_eq!(answer(&s, req).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-2").await, selected("reject"));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    // Each request got one answer.
    assert_eq!(
        permission_answers(&s),
        [selected("allow"), selected("reject")]
    );
}

#[tokio::test]
async fn a_prompt_that_ends_cancels_the_requests_that_wait() {
    let s = boot(
        asks_both(json!({"then": "end", "delay_ms": 300, "updates": [cancel_request("other")]})),
        json!({}),
        fast_run(),
    )
    .await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    answer_to(&s, "perm-1").await;
    answer_to(&s, "perm-2").await;
    let mut answers = permission_answers(&s);
    answers.dedup();
    assert_eq!(answers, [cancelled]);
    assert_eq!(permission_answers(&s).len(), 2);
}

#[tokio::test]
async fn a_permission_mode_that_does_not_come_in_time_shows_the_card() {
    let s = boot_following(asks(allow_reject()), Err(support::HANG.into())).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert!(permission_answers(&s).is_empty());
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_stop_while_the_chats_mode_is_read_wins_over_full() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    let absent = json!({"agents": {"fake": s.agent.entry()}});
    s.manager.apply_config(RawConfig::from_value(&absent)).await;
    ask_open_echo(&s.host);
    // A slow approval-gate: "full" comes a second after it was asked.
    s.host.answer(GET_SETTINGS, mode("full").unwrap());
    let slow = Duration::from_secs(1);
    s.host.delay_state(GET_SETTINGS, "", slow, 1);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the mode is being read", || async {
        !calls_to(&s, GET_SETTINGS).is_empty()
    })
    .await;
    cancel_turn(&s).await;

    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    assert_eq!(permission_answer(&s).await, cancelled);
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(permission_answers(&s), [cancelled]);
    assert!(calls_to(&s, OPEN).is_empty());
}

#[tokio::test]
async fn stop_cancels_the_requests_that_wait_behind_a_card() {
    let s = boot(asks_both(json!({})), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    opened(&s, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    cancel_turn(&s).await;

    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    assert_eq!(answer_to(&s, "perm-1").await, cancelled);
    assert_eq!(answer_to(&s, "perm-2").await, cancelled);
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

#[tokio::test]
async fn the_agent_withdrawing_a_waiting_request_shows_no_card_for_it() {
    let script = asks_both(json!({"delay_ms": 300, "updates": [cancel_request("perm-2")]}));
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    let first = opened(&s, 1).await;
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    assert_eq!(answer_to(&s, "perm-2").await, cancelled);
    let req = json!({"question_id": first});
    assert_eq!(answer(&s, req).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

#[tokio::test]
async fn auto_allow_turned_on_during_a_turn_reaches_the_next_request() {
    let s = boot(asks_twice(0), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    // The card that is already open stays open.
    save_auto_allow(&s, true).await;
    let reject = json!({"answers": [{"header": "Permission", "choice": "Reject"}]});
    assert_eq!(answer(&s, reject).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("reject"));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

#[tokio::test]
async fn auto_allow_turned_off_during_a_turn_brings_the_card_back() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks_twice(500), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    save_auto_allow(&s, false).await;
    eventually("the second request's card is written", || async {
        entry(&s, "e_t1_q_t1_2").is_some()
    })
    .await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["question_id"], "q_t1_2");
    let second = json!({"question_id": "q_t1_2"});
    assert_eq!(answer(&s, second).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

/// The first prompt asks `db_form()` as request `perm-1`; `then` ends it.
fn asks_db(then: &str) -> Value {
    let question = json!({"method": "elicitation/create", "params": db_form()});
    json!({"prompts": [{"permission": question, "then": then}]})
}

/// `db_form()` as the card shows it.
fn db_card() -> Value {
    json!({"questions": [{"header": "DB", "question": "Which database?", "options": [
        {"label": "Postgres", "description": "relational"}, {"label": "Redis"}]}]})
}

fn accept(content: Value) -> Value {
    json!({"action": "accept", "content": content})
}

fn cancel() -> Value {
    json!({"action": "cancel"})
}

fn pick(answers: Value) -> Value {
    json!({"answers": answers})
}

/// A question the card cannot show, a URL form, as request `id`.
fn url_question(id: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create", "params": {
        "mode": "url", "sessionId": "fake-1", "message": "Sign in",
        "url": "https://example.com", "elicitationId": id}})
}

const NOT_SHOWN: &str = "Fake asked “Which database?” and it could not be shown as a question card, so the agent was told it went unanswered.";

fn row_question_id(s: &Started) -> Value {
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
    row["question_id"].clone()
}

async fn cancel_turn(s: &Started) {
    let payload = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
}

async fn has_entry(s: &Started, id: &str) {
    eventually(&format!("the entry {id}"), || async {
        entry(s, id).is_some()
    })
    .await;
}

#[tokio::test]
async fn a_question_opens_a_card_and_the_answer_goes_back() {
    let s = boot(asks_db("end"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(
        calls_to(&s, OPEN),
        [
            json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1", "request": db_card()})
        ]
    );
    eventually("the row names the card", || async {
        row_question_id(&s) == "q_t1_1"
    })
    .await;
    let postgres = pick(json!([{"header": "DB", "choice": "Postgres"}]));
    assert_eq!(answer(&s, postgres).await, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "perm-1").await,
        accept(json!({"question_0": "Postgres"}))
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    eventually("the row lets the card go", || async {
        row_question_id(&s).is_null()
    })
    .await;
}

// Prevents: a typing slip in a number field reaching the agent as a value its
// field does not take, or ending the agent's question.
#[tokio::test]
async fn a_value_the_field_does_not_take_opens_the_card_again() {
    let form = json!({"mode": "form", "sessionId": "fake-1", "message": "How many replicas?",
        "requestedSchema": {"type": "object", "required": ["replicas"], "properties": {
            "replicas": {"type": "integer", "title": "Replicas", "minimum": 1, "maximum": 10}}}});
    let question = json!({"method": "elicitation/create", "params": form});
    let script = json!({"prompts": [{"permission": question, "then": "end"}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let typed = |card: &str, text: &str| json!({"question_id": card, "answers": [{"header": "Replicas", "other": text}]});
    let slip = answer(&s, typed("q_t1_1", "ten")).await;
    assert_eq!(slip, json!({"delivered": true}));
    has_entry(&s, "e_t1_q_t1_2").await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1]["question_id"], "q_t1_2");
    let questions = json!([{"header": "Replicas",
        "question": "Replicas (a whole number from 1 to 10)", "options": []}]);
    assert_eq!(
        opened[0]["request"],
        json!({"questions": questions, "about": {"why": "How many replicas?"}})
    );
    // The line on what the field takes comes before the form's own.
    assert_eq!(
        opened[1]["request"],
        json!({"questions": questions, "about": {"why":
            "For “Replicas”, “ten” is not a whole number from 1 to 10. How many replicas?"}})
    );
    assert_eq!(row_question_id(&s), "q_t1_2");
    // The agent still waits for its answer.
    assert!(s.log().into_iter().all(|f| f["id"] != "perm-1"));

    let three = answer(&s, typed("q_t1_2", "3")).await;
    assert_eq!(three, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "perm-1").await,
        accept(json!({"replicas": 3}))
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

// Prevents: the person's answers vanishing without a word when the card
// cannot open again after a typing slip.
#[tokio::test]
async fn a_card_that_cannot_open_again_cancels_the_question_with_a_notice() {
    let form = json!({"mode": "form", "sessionId": "fake-1",
        "requestedSchema": {"type": "object", "properties": {
            "replicas": {"type": "integer", "title": "Replicas"}}}});
    let question = json!({"method": "elicitation/create", "params": form});
    let script = json!({"prompts": [{"permission": question, "then": "end"}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    s.host
        .answer_with(OPEN, |_| Err("stale_turn: not the running turn".into()));
    let slip = json!({"answers": [{"header": "Replicas", "other": "ten"}]});
    assert_eq!(answer(&s, slip).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, cancel());
    has_entry(&s, "e_t1_unshown_2").await;
    let notice = entry(&s, "e_t1_unshown_2").unwrap();
    assert_eq!(
        notice["custom"]["data"],
        json!({"reason": "question_not_shown", "tone": "warn", "message": "Fake asked a question that could not be shown as a question card, so the agent was told it went unanswered."})
    );
    assert!(row_question_id(&s).is_null());
}

#[tokio::test]
async fn the_other_text_goes_to_the_paired_field() {
    let s = boot(asks_db("end"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let other = pick(json!([{"header": "DB", "other": "SQLite"}]));
    assert_eq!(answer(&s, other).await, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "perm-1").await,
        accept(json!({"question_0_custom": "SQLite"}))
    );
}

#[tokio::test]
async fn a_dismissed_question_is_declined() {
    let s = boot(asks_db("end"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let dismissed = json!({"dismissed": true, "answers": []});
    assert_eq!(answer(&s, dismissed).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, json!({"action": "decline"}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn auto_allow_never_answers_a_question() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks_db("end"), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let redis = pick(json!([{"header": "DB", "choice": "Redis"}]));
    assert_eq!(answer(&s, redis).await, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "perm-1").await,
        accept(json!({"question_0": "Redis"}))
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_question_the_card_cannot_show_is_cancelled_with_a_notice() {
    let mut form = db_form();
    form["requestedSchema"]["properties"]["sure"] = json!({"type": "object"});
    let question = json!({"method": "elicitation/create", "params": form});
    let script = json!({"prompts": [{"permission": question}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "perm-1").await, cancel());
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, OPEN).is_empty());
    let notice = entry(&s, "e_t1_unshown_1").expect("the unshown notice");
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(
        notice["custom"]["data"],
        json!({"reason": "question_not_shown", "message": NOT_SHOWN, "tone": "warn"})
    );
}

#[tokio::test]
async fn a_failed_ask_open_cancels_the_question() {
    let s = boot(asks_db("end"), json!({}), fast_run()).await;
    s.host
        .answer_with(OPEN, |_| Err("stale_turn: not the running turn".into()));
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "perm-1").await, cancel());
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let notice = entry(&s, "e_t1_unshown_1").expect("the unshown notice");
    assert_eq!(notice["custom"]["data"]["message"], NOT_SHOWN);
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
    // The harness may have opened it after the wait ran out.
    assert_eq!(
        calls_to(&s, WITHDRAW),
        [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    );
}

#[tokio::test]
async fn a_question_while_a_card_is_open_is_cancelled() {
    let raw = [
        raw_question("e1", Some("fake-1")),
        raw_question("e2", Some("fake-1")),
    ];
    let script = json!({"prompts": [{"raw": raw, "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(answer_to(&s, "e2").await, cancel());
    has_entry(&s, "e_t1_unshown_2").await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["question_id"], "q_t1_1");
    let postgres = pick(json!([{"header": "DB", "choice": "Postgres"}]));
    assert_eq!(answer(&s, postgres).await, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "e1").await,
        accept(json!({"question_0": "Postgres"}))
    );
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn unshown_question_notices_stop_at_three() {
    let raw: Vec<Value> = (1..=5).map(|n| url_question(&format!("e{n}"))).collect();
    let s = boot(json!({"prompts": [{"raw": raw}]}), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    for n in 1..=5 {
        assert_eq!(answer_to(&s, &format!("e{n}")).await, cancel());
    }
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    for n in 1..=3 {
        assert!(entry(&s, &format!("e_t1_unshown_{n}")).is_some(), "{n}");
    }
    assert!(entry(&s, "e_t1_unshown_4").is_none());
    assert!(entry(&s, "e_t1_unshown_5").is_none());
    assert!(calls_to(&s, OPEN).is_empty());
}

#[tokio::test]
async fn stop_cancels_an_open_question_and_withdraws_its_card() {
    let s = boot(asks_db("stall"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    cancel_turn(&s).await;
    assert_eq!(answer_to(&s, "perm-1").await, cancel());
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(
        calls_to(&s, WITHDRAW),
        [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    );
}

#[tokio::test]
async fn a_question_after_stop_is_cancelled() {
    let question = json!({"method": "elicitation/create", "params": db_form()});
    let script = json!({"prompts": [{"then": "stall", "permission_after_cancel": question}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the prompt reached the agent", || async {
        s.methods().iter().any(|m| m == "session/prompt")
    })
    .await;

    cancel_turn(&s).await;
    assert_eq!(answer_to(&s, "perm-1").await, cancel());
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(calls_to(&s, OPEN).is_empty());
}

#[tokio::test]
async fn a_question_left_open_at_the_turns_end_is_cancelled() {
    // The loop reads the question, or the prompt's answer and then the
    // question in the drain after it, at random (about one turn in three
    // here). Six turns cover both ways all but every run.
    const TURNS: usize = 6;
    let prompts: Vec<Value> = (1..=TURNS)
        .map(|i| {
            let mut raw: Vec<Value> = (0..20)
                .map(|n| {
                    let chunk = json!({"sessionUpdate": "agent_message_chunk",
                                       "content": {"type": "text", "text": format!("{n} ")}});
                    json!({"jsonrpc": "2.0", "method": "session/update",
                           "params": {"sessionId": "fake-1", "update": chunk}})
                })
                .collect();
            raw.push(raw_question(&format!("e{i}"), Some("fake-1")));
            json!({"raw": raw})
        })
        .collect();
    let s = boot(json!({"prompts": prompts}), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    let mut withdrawn = Vec::new();
    for i in 1..=TURNS {
        let turn = format!("t{i}");
        s.turn("s1", &turn, json!({})).await.unwrap();
        assert_eq!(answer_to(&s, &format!("e{i}")).await, cancel(), "{turn}");
        assert_eq!(s.completed("s1", &turn).await["status"], "completed");
        withdrawn.push(json!({"session_id": "s1", "question_id": format!("q_{turn}_1")}));
    }
    assert_eq!(calls_to(&s, OPEN).len(), TURNS);
    assert_eq!(calls_to(&s, WITHDRAW), withdrawn);
}

#[tokio::test]
async fn the_agent_withdrawing_a_question_withdraws_its_card() {
    let withdraw =
        json!({"jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": "e1"}});
    let script = json!({"prompts": [{
        "raw": [raw_question("e1", Some("fake-1"))],
        "delay_ms": 500,
        "updates": [withdraw],
        "then": "stall",
    }]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(answer_to(&s, "e1").await, cancel());
    eventually("the card is withdrawn", || async {
        calls_to(&s, WITHDRAW) == [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    })
    .await;
    eventually("the row lets the card go", || async {
        row_question_id(&s).is_null()
    })
    .await;
    let postgres = pick(json!([{"header": "DB", "choice": "Postgres"}]));
    assert_eq!(answer(&s, postgres).await, json!({"delivered": false}));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

/// OpenCode 1 asks with the tool's name alone; the command is in its call.
#[tokio::test]
async fn a_card_with_a_bare_title_says_which_command_it_is_about() {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "bash",
        "kind": "execute", "status": "pending", "rawInput": {"command": "npm test"}});
    let mut permission = permission(allow_reject());
    permission["toolCall"]["title"] = json!("bash");
    let script = json!({"prompts": [{"updates": [call], "permission": permission}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    let opened = calls_to(&s, OPEN);
    let question = &opened[0]["request"]["questions"][0]["question"];
    assert_eq!(question, "bash: npm test");
}

#[tokio::test]
async fn a_permission_after_a_question_takes_the_next_id() {
    let script = json!({"prompts": [{
        "raw": [url_question("e1")],
        "permission": permission(allow_reject()),
    }]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "e1").await, cancel());
    has_entry(&s, "e_t1_unshown_1").await;
    has_entry(&s, "e_t1_q_t1_2").await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["question_id"], "q_t1_2");
    let second = json!({"question_id": "q_t1_2"});
    assert_eq!(answer(&s, second).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn an_unshown_question_notice_cuts_its_message_or_does_without_one() {
    let mut untold = url_question("e1");
    untold["params"].as_object_mut().unwrap().remove("message");
    let mut long = url_question("e2");
    long["params"]["message"] = json!(format!("line one\n{}", "x".repeat(300)));
    let script = json!({"prompts": [{"raw": [untold, long]}]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "e1").await, cancel());
    assert_eq!(answer_to(&s, "e2").await, cancel());
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let message = |id: &str| entry(&s, id).expect(id)["custom"]["data"]["message"].clone();
    assert_eq!(
        message("e_t1_unshown_1"),
        "Fake asked a question that could not be shown as a question card, so the agent was told it went unanswered."
    );
    let cut = format!("line one {}", "x".repeat(111));
    assert_eq!(
        message("e_t1_unshown_2"),
        format!(
            "Fake asked “{cut}” and it could not be shown as a question card, so the agent was told it went unanswered."
        )
    );
}

/// A `$/cancel_request` for the agent's request `id`.
fn cancel_request(id: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": id}})
}

#[tokio::test]
async fn the_agent_withdrawing_another_request_leaves_the_card_open() {
    let marker = json!({"sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "marker"}});
    let script = json!({"prompts": [{
        "raw": [raw_question("e1", Some("fake-1")), cancel_request("other")],
        "updates": [marker],
        "then": "stall",
    }]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    // The marker comes after the withdrawal, so the worker has read it.
    eventually("the marker is written", || async {
        let entries = s.host.transcript("s1");
        entries.iter().any(|e| e.to_string().contains("marker"))
    })
    .await;

    assert!(calls_to(&s, WITHDRAW).is_empty());
    assert_eq!(row_question_id(&s), "q_t1_1");
    let postgres = pick(json!([{"header": "DB", "choice": "Postgres"}]));
    assert_eq!(answer(&s, postgres).await, json!({"delivered": true}));
    assert_eq!(
        answer_to(&s, "e1").await,
        accept(json!({"question_0": "Postgres"}))
    );
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn the_agent_withdrawing_a_permission_request_withdraws_its_card() {
    let mut params = permission(allow_reject());
    params["sessionId"] = json!("fake-1");
    let ask = json!({"jsonrpc": "2.0", "id": "e1",
                     "method": "session/request_permission", "params": params});
    let script = json!({"prompts": [{
        "raw": [ask],
        "delay_ms": 300,
        "updates": [cancel_request("e1")],
        "then": "stall",
    }]});
    let s = boot(script, json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(
        answer_to(&s, "e1").await,
        json!({"outcome": {"outcome": "cancelled"}})
    );
    eventually("the card is withdrawn", || async {
        calls_to(&s, WITHDRAW) == [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    })
    .await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": false}));
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

const SET: &str = "acp-fake::harness::options::set";

async fn pick_mode(s: &Started, session: &str) {
    let pick = json!({"session_id": session, "id": "mode", "value": "default"});
    s.host.invoke(SET, pick).await.unwrap();
}

/// The permission answers the agent got, in order.
fn permission_answers(s: &Started) -> Vec<Value> {
    let answers = s.log().into_iter().filter(|f| {
        f["id"].as_str().is_some_and(|id| id.starts_with("perm-")) && f.get("result").is_some()
    });
    answers.map(|f| f["result"].clone()).collect()
}

#[tokio::test]
async fn a_picked_mode_shows_the_card_with_auto_allow_on() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    pick_mode(&s, "s1").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    // Back to the settings: `auto_allow` decides again.
    let reset = json!({"session_id": "s1"});
    let reset = s.host.invoke("acp-fake::harness::options::reset", reset);
    reset.await.unwrap();
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    // Another chat with no pick of its own.
    s.turn("s2", "t3", json!({})).await.unwrap();
    assert_eq!(s.completed("s2", "t3").await["status"], "completed");

    assert_eq!(permission_answers(&s), vec![selected("allow"); 3]);
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0]["question_id"], "q_t1_1");
}

#[tokio::test]
async fn a_picked_collaboration_mode_shows_the_card_with_auto_allow_on() {
    let select = |id: &str, values: [&str; 2]| {
        let values: Vec<Value> = values
            .iter()
            .map(|v| json!({"value": v, "name": v}))
            .collect();
        json!({"id": id, "name": id, "category": id, "type": "select", "currentValue": "default", "options": values})
    };
    let options = json!([
        select("mode", ["default", "auto"]),
        select("collaboration_mode", ["default", "plan"])
    ]);
    let mut script = asks(allow_reject());
    script["answers"] =
        json!({"session/new": {"result": {"sessionId": "fake-1", "configOptions": options}}});
    let on = json!({"auto_allow": true});
    let s = boot_with(script, json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    let pick = json!({"session_id": "s1", "id": "collaboration_mode", "value": "plan"});
    s.host.invoke(SET, pick).await.unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

#[tokio::test]
async fn a_pick_during_a_turn_shows_the_next_request() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks_twice(500), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    pick_mode(&s, "s1").await;
    eventually("the second request's card is written", || async {
        entry(&s, "e_t1_q_t1_2").is_some()
    })
    .await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["question_id"], "q_t1_2");
    let second = json!({"question_id": "q_t1_2"});
    assert_eq!(answer(&s, second).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_restarted_worker_still_asks() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    // What a worker that stopped left: in state only.
    let record = json!({"session_id": "s1", "agent": "fake", "rev": 3, "values": {"mode": "default"},
        "waiting": [], "picks": ["mode"]});
    s.host
        .set_state_value(acp_client::options::SCOPE, "s1", record);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

/// A turn of `s1` after which the agent asks five times; `pick` picks a
/// mode in the chat first.
async fn asked_between_turns(top: Value, pick: bool) -> Started {
    let ask = |n: u32| {
        let mut params = permission(allow_reject());
        params["sessionId"] = json!("fake-1");
        json!({"jsonrpc": "2.0", "id": format!("bg-{n}"), "method": "session/request_permission", "params": params})
    };
    let later: Vec<Value> = (1..=5).map(ask).collect();
    let script = json!({"prompts": [{"later_delay_ms": 50, "later": later}]});
    let s = boot_with(script, json!({}), top, fast_run(), None).await;
    ask_open_echo(&s.host);
    if pick {
        pick_mode(&s, "s1").await;
    }
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    s
}

#[tokio::test]
async fn a_request_between_turns_in_a_chat_that_asks_is_cancelled_with_a_notice() {
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    for (top, pick) in [(json!({"auto_allow": true}), true), (json!({}), false)] {
        let s = asked_between_turns(top, pick).await;
        for n in 1..=5 {
            assert_eq!(answer_to(&s, &format!("bg-{n}")).await, cancelled);
        }
        eventually("the notices are written", || async {
            entry(&s, "e_t1_after_declined_3").is_some()
        })
        .await;
        let notice = entry(&s, "e_t1_after_declined_1").unwrap();
        assert_eq!(
            notice["custom"]["data"],
            json!({
                "reason": "permission_declined",
                "message": "Fake asked for permission to “Run ls” while no turn ran, so it was cancelled.",
                "tone": "warn",
            })
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        let notices: Vec<Value> = (s.host.transcript("s1").into_iter())
            .filter(|e| e["custom"]["data"]["reason"] == "permission_declined")
            .collect();
        assert_eq!(notices.len(), 3, "{notices:?}");
        assert!(calls_to(&s, OPEN).is_empty());
    }

    let s = asked_between_turns(json!({"auto_allow": true}), false).await;
    for n in 1..=5 {
        assert_eq!(answer_to(&s, &format!("bg-{n}")).await, selected("allow"));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(entry(&s, "e_t1_after_declined_1").is_none());
}

/// A request about `kind` at `paths`, with `options`.
fn change(kind: &str, paths: &[&Path], options: Value) -> Value {
    let locations: Vec<Value> = paths.iter().map(|p| json!({"path": p})).collect();
    json!({"toolCall": {"toolCallId": "t1", "title": "Edit a.txt", "kind": kind, "locations": locations}, "options": options})
}

/// A file in the chat's folder.
fn inside(s: &Started) -> PathBuf {
    s.folder.path().join("a.txt")
}

/// Boots with `auto_allow` set to `level`; the first prompt then asks
/// `ask(&s)`. The script is written after the boot, since the request names
/// the chat's folder.
async fn asks_at(level: Value, ask: impl FnOnce(&Started) -> Value) -> Started {
    let top = json!({"auto_allow": level});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    s.agent
        .rewrite(json!({"prompts": [{"permission": ask(&s)}]}));
    ask_open_echo(&s.host);
    s
}

/// The turn's request is answered `option` with no card.
async fn allowed(s: &Started, option: &str) {
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(permission_answer(s).await, selected(option));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(s, OPEN).is_empty());
    assert!(entry(s, "e_t1_q_t1_1").is_none());
}

/// The turn's request opens a card.
async fn gets_the_card(s: &Started) {
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(s).await;
    assert_eq!(calls_to(s, OPEN).len(), 1);
}

#[tokio::test]
async fn at_edits_a_change_in_the_chats_folder_is_allowed_without_a_card() {
    let s = asks_at(json!("edits"), |s| {
        change("edit", &[&inside(s)], allow_reject())
    })
    .await;
    allowed(&s, "allow").await;
}

#[tokio::test]
async fn at_edits_a_read_is_allowed_without_a_card() {
    let s = asks_at(json!("edits"), |_| {
        change("read", &[Path::new("/etc/hosts")], allow_reject())
    })
    .await;
    allowed(&s, "allow").await;
}

#[tokio::test]
async fn at_edits_a_command_gets_the_card() {
    let s = asks_at(json!("edits"), |s| {
        change("execute", &[&inside(s)], allow_reject())
    })
    .await;
    gets_the_card(&s).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn at_edits_a_change_outside_the_chats_folder_gets_the_card() {
    let s = asks_at(json!("edits"), |s| {
        let outside = s.uploads.path().join("a.txt");
        change("edit", &[&inside(s), &outside], allow_reject())
    })
    .await;
    gets_the_card(&s).await;
}

/// The stored row can name another folder than the one the agent runs in,
/// after a write that failed: the one it runs in decides.
#[tokio::test]
async fn at_edits_the_folder_the_agent_runs_in_decides() {
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    // The second turn asks for a change in the agent's folder, then for one
    // in the folder the row is about to name.
    let elsewhere = s.uploads.path().join("a.txt");
    let here = change("edit", &[&inside(&s)], allow_reject());
    let mut there = change("edit", &[&elsewhere], allow_reject());
    there["toolCall"]["toolCallId"] = json!("t2");
    s.agent
        .rewrite(json!({"prompts": [{"updates": []}, {"permission": [here, there]}]}));
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // The end of the turn writes the row once more: after that write.
    eventually("the turn left the row", || async {
        s.host.state_value(SESSION_SCOPE, "s1").unwrap()["turn_id"].is_null()
    })
    .await;
    let mut row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    row["cwd"] = json!(s.uploads.path());
    s.host.set_state_value(SESSION_SCOPE, "s1", row);

    s.turn("s1", "t2", json!({})).await.unwrap();
    eventually("the second request's card is written", || async {
        entry(&s, "e_t2_q_t2_2").is_some()
    })
    .await;
    assert!(entry(&s, "e_t2_q_t2_1").is_none());
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    // The same process and session served both turns: nothing set the row's folder again.
    let opened =
        |m: &&String| ["session/new", "session/load", "session/resume"].contains(&m.as_str());
    assert_eq!(
        s.methods().iter().filter(opened).count(),
        1,
        "{:?}",
        s.methods()
    );
}

/// A turn starts the agent again when the chat's folder leads elsewhere than
/// where its process started, and the level follows it there.
#[cfg(unix)]
#[tokio::test]
async fn at_edits_a_folder_that_leads_elsewhere_starts_the_agent_again() {
    use std::os::unix::fs::symlink;
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    // The chat is opened under a link to its folder.
    let (alias, other) = (
        s.uploads.path().join("chat"),
        s.uploads.path().join("other"),
    );
    symlink(s.folder.path(), &alias).unwrap();
    std::fs::create_dir(&other).unwrap();
    s.agent.rewrite(json!({"prompts": [{"updates": []}]}));
    ask_open_echo(&s.host);
    let at = json!({"cwd": alias});
    s.turn("s1", "t1", at.clone()).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    std::fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    // The process that starts now asks for a change where the link leads by
    // then, then for one where the agent ran before.
    let there = change("edit", &[&alias.join("a.txt")], allow_reject());
    let mut before = change("edit", &[&inside(&s)], allow_reject());
    before["toolCall"]["toolCallId"] = json!("t2");
    s.agent
        .rewrite(json!({"prompts": [{"permission": [there, before]}]}));
    s.turn("s1", "t2", at).await.unwrap();
    eventually("the second request's card is written", || async {
        entry(&s, "e_t2_q_t2_2").is_some()
    })
    .await;
    assert!(entry(&s, "e_t2_q_t2_1").is_none());
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let opened =
        |m: &&String| ["session/new", "session/load", "session/resume"].contains(&m.as_str());
    assert_eq!(
        s.methods().iter().filter(opened).count(),
        2,
        "{:?}",
        s.methods()
    );
}

/// At another level no folder decides anything, so a chat's process stays
/// up when its folder leads elsewhere.
#[cfg(unix)]
#[tokio::test]
async fn at_another_level_a_folder_that_leads_elsewhere_keeps_the_agent() {
    use std::os::unix::fs::symlink;
    let s = boot_with(json!({}), json!({}), json!({}), fast_run(), None).await;
    let (alias, other) = (
        s.uploads.path().join("chat"),
        s.uploads.path().join("other"),
    );
    symlink(s.folder.path(), &alias).unwrap();
    std::fs::create_dir(&other).unwrap();
    s.agent
        .rewrite(json!({"prompts": [{"updates": []}, {"updates": []}]}));
    let at = json!({"cwd": alias});
    s.turn("s1", "t1", at.clone()).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    std::fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    s.turn("s1", "t2", at).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    let opened =
        |m: &&String| ["session/new", "session/load", "session/resume"].contains(&m.as_str());
    assert_eq!(
        s.methods().iter().filter(opened).count(),
        1,
        "{:?}",
        s.methods()
    );
}

/// An edit tool call named `c1`, with `lists` as its `locations` and `content`.
fn edit_call(lists: Value) -> Value {
    let mut call = json!({"toolCallId": "c1", "kind": "edit", "title": "Edit a.txt"});
    let lists = lists.as_object().unwrap().clone();
    call.as_object_mut().unwrap().extend(lists);
    call
}

fn diff_of(path: &Path) -> Value {
    json!([{"type": "diff", "path": path, "oldText": "", "newText": "x"}])
}

/// The way Codex's adapter asks: the diff with the tool call, then a request
/// with the places alone.
#[tokio::test]
async fn at_edits_a_request_with_the_places_of_a_diff_sent_before_is_allowed() {
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let mut named = edit_call(json!({"content": diff_of(&inside(&s))}));
    named["sessionUpdate"] = json!("tool_call");
    named["status"] = json!("in_progress");
    let places = edit_call(json!({"locations": [{"path": inside(&s)}]}));
    let asks = json!({"toolCall": places, "options": allow_reject()});
    s.agent
        .rewrite(json!({"prompts": [{"updates": [named], "permission": asks}]}));
    ask_open_echo(&s.host);
    allowed(&s, "allow").await;
}

/// A path an earlier request named for the same call counts for a later one.
#[tokio::test]
async fn at_edits_a_path_an_earlier_request_named_counts() {
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let outside = s.uploads.path().join("a.txt");
    // A read passes anywhere, and names the path.
    let mut first = edit_call(json!({"locations": [{"path": outside}]}));
    first["kind"] = json!("read");
    let first = json!({"toolCall": first, "options": allow_reject()});
    let second = edit_call(json!({"content": diff_of(&inside(&s))}));
    let second = json!({"toolCall": second, "options": allow_reject()});
    s.agent
        .rewrite(json!({"prompts": [{"permission": [first, second]}]}));
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the second request's card is written", || async {
        entry(&s, "e_t1_q_t1_2").is_some()
    })
    .await;
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

/// A request is an update of its tool call: a path the call named before,
/// in a list the request leaves out, counts too.
#[tokio::test]
async fn at_edits_a_path_the_tool_call_named_before_counts() {
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let outside = s.uploads.path().join("a.txt");
    let named = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "edit",
        "title": "Edit two files", "status": "pending",
        "locations": [{"path": inside(&s)}, {"path": outside}]});
    let asks = json!({
        "toolCall": {"toolCallId": "c1", "kind": "edit", "title": "Edit two files",
            "content": [{"type": "diff", "path": inside(&s), "oldText": "", "newText": "x"}]},
        "options": allow_reject(),
    });
    s.agent
        .rewrite(json!({"prompts": [{"updates": [named], "permission": asks}]}));
    ask_open_echo(&s.host);
    gets_the_card(&s).await;
}

#[tokio::test]
async fn an_always_is_never_chosen_for_the_person() {
    let always = || {
        json!([
            {"optionId": "always", "name": "Always", "kind": "allow_always"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ])
    };
    for level in [json!("edits"), json!(true)] {
        let s = asks_at(level, |s| change("edit", &[&inside(s)], always())).await;
        gets_the_card(&s).await;
        assert!(!s.log().iter().any(|f| f["id"] == "perm-1"));
    }
}

#[tokio::test]
async fn an_always_with_no_other_option_is_declined_with_a_notice() {
    let always = json!([{"optionId": "always", "name": "Always", "kind": "allow_always"}]);
    let s = asks_at(json!(true), |_| permission(always)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    assert_eq!(permission_answer(&s).await, cancelled);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_declined_1").expect("the declined notice");
    assert_eq!(notice["custom"]["data"]["reason"], "permission_declined");
    assert!(calls_to(&s, OPEN).is_empty());
}

/// A link an MCP server asks the person to open, as Codex's adapter sends it.
fn mcp_link() -> Value {
    json!({"method": "session/request_permission", "params": {
        "toolCall": {"toolCallId": "elicitation-1", "kind": "fetch", "title": "MCP server requests to open a URL",
            "rawInput": {"serverName": "docs", "description": "Sign in to go on.", "url": "https://example.com/sign-in"}},
        "options": [
            {"optionId": "accept", "name": "Allow", "kind": "allow_once"},
            {"optionId": "decline", "name": "Deny", "kind": "reject_once"},
            {"optionId": "cancel", "name": "Cancel", "kind": "reject_once"},
        ],
    }})
}

/// The three kinds only the person answers, with `auto_allow` on.
#[tokio::test]
async fn what_only_the_person_answers_is_cancelled_between_turns() {
    let always = json!([
        {"optionId": "always", "name": "Always", "kind": "allow_always"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ]);
    let choices = json!([
        {"optionId": "a", "name": "Postgres", "kind": "allow_once"},
        {"optionId": "b", "name": "SQLite", "kind": "allow_once"},
    ]);
    let kinds = [
        permission(always),
        permission(choices),
        mcp_link()["params"].clone(),
    ];
    let later: Vec<Value> = (kinds.into_iter().enumerate())
        .map(|(n, mut params)| {
            params["sessionId"] = json!("fake-1");
            json!({"jsonrpc": "2.0", "id": format!("bg-{n}"), "method": "session/request_permission", "params": params})
        })
        .collect();
    let script = json!({"prompts": [{"later_delay_ms": 50, "later": later}]});
    let top = json!({"auto_allow": true});
    let s = boot_with(script, json!({}), top, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    for n in 0..3 {
        assert_eq!(answer_to(&s, &format!("bg-{n}")).await, cancelled, "{n}");
    }
    eventually("the notices are written", || async {
        entry(&s, "e_t1_after_declined_3").is_some()
    })
    .await;
    assert!(calls_to(&s, OPEN).is_empty());
}

/// Nobody looks at the chat: no time limit answers for the person.
#[tokio::test]
async fn with_auto_allow_on_an_mcp_servers_link_waits_for_the_person() {
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let script = json!({"prompts": [{"permission": mcp_link()}]});
    let s = boot_with(script, json!({}), json!({"auto_allow": true}), run, None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;
    let why = &calls_to(&s, OPEN)[0]["request"]["about"]["why"];
    assert_eq!(why, "https://example.com/sign-in (docs: Sign in to go on.)");

    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!s.log().iter().any(|f| f["id"] == "perm-1"));
    let deny = json!({"answers": [{"header": "Permission", "choice": "Deny"}]});
    assert_eq!(answer(&s, deny).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("decline"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn with_auto_allow_on_a_question_sent_as_a_permission_keeps_its_choices() {
    let choices: Vec<Value> = (1..=6)
        .map(|n| json!({"optionId": format!("c{n}"), "name": format!("Choice {n}"), "kind": "allow_once"}))
        .collect();
    let s = asks_at(json!(true), |_| permission(json!(choices))).await;
    gets_the_card(&s).await;
    let sixth = json!({"answers": [{"header": "Permission", "choice": "Choice 6"}]});
    assert_eq!(answer(&s, sixth).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("c6"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn at_edits_a_picked_mode_shows_the_card() {
    let s = asks_at(json!("edits"), |s| {
        change("edit", &[&inside(s)], allow_reject())
    })
    .await;
    pick_mode(&s, "s1").await;
    gets_the_card(&s).await;
}

#[tokio::test]
async fn at_edits_a_failed_reload_asks_for_everything() {
    let s = asks_at(json!("edits"), |s| {
        change("edit", &[&inside(s)], allow_reject())
    })
    .await;
    reload(&s.manager, Err("timeout".into())).await;
    gets_the_card(&s).await;
}

#[tokio::test]
async fn at_edits_a_request_between_turns_follows_the_level() {
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let file = inside(&s);
    let later = |n: u32, kind: &str| {
        let mut params = change(kind, &[&file], allow_reject());
        params["sessionId"] = json!("fake-1");
        json!({"jsonrpc": "2.0", "id": format!("bg-{n}"), "method": "session/request_permission", "params": params})
    };
    let later = json!([later(1, "edit"), later(2, "execute")]);
    s.agent
        .rewrite(json!({"prompts": [{"later_delay_ms": 50, "later": later}]}));
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    assert_eq!(answer_to(&s, "bg-1").await, selected("allow"));
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    assert_eq!(answer_to(&s, "bg-2").await, cancelled);
    eventually("the notice of the cancelled request is written", || async {
        entry(&s, "e_t1_after_declined_1").is_some()
    })
    .await;
    assert!(entry(&s, "e_t1_after_declined_2").is_none());
    assert!(calls_to(&s, OPEN).is_empty());
}
