//! The loop, over the stand-ins of the parent's `tests.rs`.
use super::*;
use crate::functions::ext_turn::tests::{
    Stack, codex_accounts, codex_harness, request, start as sends,
};
use crate::functions::ext_turn::{TURN_START_TIMEOUT_MS, swap_record};
use crate::limit_wait::account::follow_rule;
use crate::limit_wait::tests::{
    HOUR, TURN, agent, at_limit, came, describe, end, failed_at_limit, hear_ends, hit,
    limit_failure, put_turn, set_carry_on, state, status, stored, told,
};
use crate::limit_wait::usage;
use crate::limit_wait::{
    CarryOnRequest, CheckRequest, TryAccount, carry_on, check, foreign_turn_ended, starting,
    tell_moved, try_account, turn_ended,
};
use serde_json::json;

/// One round of the loop that has held nothing back so far.
async fn round(stack: &Stack) -> Option<i64> {
    pass(&stack.deps, &mut HashMap::new()).await
}

// Prevents: a chat that waits for ever, starts twice, or appends a message the
// person never sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_carries_on_once_when_its_limit_is_back() {
    let stack = agent().await;
    let failed = hit(&stack).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (wait.state, wait.turn_id.as_str()),
        (WaitState::Waiting, failed.as_str())
    );
    assert_eq!(wait.harness.as_deref(), Some("agent"));

    assert_eq!(round(&stack).await, wait.due_at_ms, "not before its time");
    assert_eq!(stack.calls(TURN).len(), 1);

    came(&stack, "s1", 0).await;
    let appended = stack.appended("s1").len();
    round(&stack).await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["retry"], true);
    assert_eq!(stack.appended("s1").len(), appended, "nothing appended");
    let trying = stored(&stack, "s1").await.unwrap().shown.trying;
    assert_eq!(trying, Some(Trier::Harness));
    assert_eq!(status(&stack).await, None, "it runs");

    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2, "it runs already");
    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, json!({})).await;
    assert_eq!(state(&stack).await, None);
    assert_eq!(round(&stack).await, None);
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a second start after the harness went down between starting the
// turn, or its end, and noting it; or none at all when it went down before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_goes_down_meanwhile_starts_it_once() {
    let stack = agent().await;
    hit(&stack).await;
    // Down before the start: only the mark was written.
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.trying = Some(Trier::Harness);
        Ok(Some(wait))
    })
    .await
    .unwrap();
    assert!(status(&stack).await.is_some(), "the failure is not the end");
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);

    // Down after it: the turn runs, whatever the record says.
    came(&stack, "s1", 0).await;
    assert!(round(&stack).await.is_some());
    assert_eq!(stack.calls(TURN).len(), 2);

    // Down between that turn's end and noting it.
    let running = stack.record("s1").await;
    let mut ended = running.clone();
    ended.status = TurnStatus::Failed;
    ended.ended_at = Some(AgentMessage::now_ms());
    ended.failure = Some(limit_failure(None));
    assert!(
        swap_record(&stack.deps, Some(&running), Some(&ended))
            .await
            .unwrap()
    );
    round(&stack).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.shown.turn_id, ended.turn_id);
    assert_eq!((wait.shown.step, wait.refused), (Some(0), 1));
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a chat that starts while it is archived or asks the person
// something, and one that never starts again after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_archived_chat_or_one_with_an_open_card_starts_after_that() {
    let stack = agent().await;
    let turn = hit(&stack).await;
    came(&stack, "s1", 0).await;
    stack.data.lock().unwrap().metadata = json!({ "archived_at": 1 });
    let mut later = HashMap::new();
    let next = pass(&stack.deps, &mut later).await.unwrap();
    assert!(next > AgentMessage::now_ms(), "it looks again later");

    stack.data.lock().unwrap().metadata = json!({});
    let next = pass(&stack.deps, &mut later).await.unwrap();
    assert!(next > AgentMessage::now_ms(), "not before a minute is over");
    assert_eq!(stack.calls(TURN).len(), 1);
    let ask = json!({ "questions": [{ "header": "Builds", "question": "How?",
        "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }] });
    let ask = serde_json::from_value(ask).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    crate::ask_store::purge(&stack.deps, "s1").await.unwrap();
    // Another chat's message that the person has yet to let in holds nothing up.
    let held = json!({ "v": 1, "sender": { "session_id": "s9", "name": "Release checklist" } });
    let card = crate::ask::CardObjects {
        held_message: held.as_object().cloned(),
        ..Default::default()
    };
    let to = Some(crate::tell::held::DELIVER_TO.to_string());
    crate::ask_store::accept_card(&stack.deps, "s1", &turn, "q2", &ask, &card, to)
        .await
        .unwrap();
    let of_chat = crate::needs_you::ListRequest {
        root_session_id: None,
        session_id: Some("s1".into()),
    };
    let items = stack.deps.needs_you.list(&of_chat).items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, crate::needs_you::ItemKind::Message);
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a sub-agent that goes on by itself though its conversation was put away, and
// one that a person told to carry on and that doesn't.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_of_an_archived_chat_starts_only_if_a_person_asked_it_to() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    let put = |id: &str, metadata: Value| {
        let row = json!({ "session_id": id, "harness": "agent", "metadata": metadata });
        stack.data.lock().unwrap().sessions.insert(id.into(), row);
    };
    // Not the one right above it, but the next.
    put(
        "s1",
        json!({ "parent_session_id": "above", "spawned_by": "agent" }),
    );
    put("above", json!({ "parent_session_id": "root" }));
    put("root", json!({ "archived_at": 1 }));
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.by = AskedBy::Person;
        Ok(Some(wait))
    })
    .await
    .unwrap();
    let own = json!({ "parent_session_id": "above", "spawned_by": "agent", "archived_at": 1 });
    put("s1", own);
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1, "its own archive counts");
    put(
        "s1",
        json!({ "parent_session_id": "above", "spawned_by": "agent" }),
    );
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a chat that stands for another minute after its question was answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_card_wakes_the_chat_it_held() {
    let stack = agent().await;
    let turn = hit(&stack).await;
    let ask = json!({ "questions": [{ "header": "Builds", "question": "How?",
        "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }] });
    let ask = serde_json::from_value(ask).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    came(&stack, "s1", 0).await;
    let until = async |what: &str, is: &dyn Fn() -> bool| {
        let seen = async {
            while !is() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let seen = tokio::time::timeout(Duration::from_secs(20), seen).await;
        seen.unwrap_or_else(|_| panic!("{what}"));
    };
    let looping = tokio::spawn(run(Arc::new(stack.deps.clone())));
    let holds = stack.deps.limit_waits.holds.clone();
    until("the card holds it", &|| holds.load(Ordering::SeqCst)).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    crate::ask_store::purge(&stack.deps, "s1").await.unwrap();
    until("it starts at once", &|| stack.calls(TURN).len() == 2).await;
    looping.abort();
}

// Prevents: a chat that starts days later out of nowhere, or although the
// setting is off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_chat_and_one_set_otherwise_do_not_start_by_themselves() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 25 * HOUR).await;
    assert_eq!(round(&stack).await, None);
    assert_eq!(state(&stack).await, Some(WaitState::Late));

    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    set_carry_on(&stack.deps, false).await;
    round(&stack).await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    assert_eq!(stack.calls(TURN).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_or_deleted_chat_leaves_nothing_that_could_start() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    stack.data.lock().unwrap().metadata = json!({ "read_only": true });
    round(&stack).await;
    assert_eq!(state(&stack).await, None);

    let stack = agent().await;
    hit(&stack).await;
    crate::functions::ext_turn::forget(&stack.deps, "s1")
        .await
        .unwrap();
    assert_eq!(state(&stack).await, None);

    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    stack.data.lock().unwrap().gone = true;
    round(&stack).await;
    assert_eq!(state(&stack).await, None);
    assert_eq!(stack.calls(TURN).len(), 1);
}

// Prevents: a worker that is not there yet taken for a limit that still holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_is_away_is_no_try() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    stack.data.lock().unwrap().fail_turn = true;
    round(&stack).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.shown.state, WaitState::Waiting);
    assert_eq!((wait.shown.step, wait.refused), (None, 0));

    stack.data.lock().unwrap().fail_turn = false;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
}

// Prevents: a chat that says it waits, with a time that is past, for a day.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_no_longer_holds_the_conversation_is_not_asked_again() {
    let stack = agent().await;
    hit(&stack).await;
    let failed = stack.record("s1").await;
    let limited = crate::functions::ext_turn::ExtTurnRecord {
        limits: Some(serde_json::from_value(json!({ "allow": [], "ask": ["*"] })).unwrap()),
        ..failed.clone()
    };
    assert!(
        swap_record(&stack.deps, Some(&failed), Some(&limited))
            .await
            .unwrap()
    );
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    assert_eq!(stack.calls(TURN).len(), 1);
}

/// The agent wrote something in `turn`.
fn reply(stack: &Stack, turn: &str) {
    let reply = json!({ "entry_id": "e_reply", "origin": { "turn_id": turn },
        "message": { "role": "assistant", "stop_reason": "end", "model": "m",
            "provider": "p", "timestamp": AgentMessage::now_ms(),
            "content": [{ "type": "text", "text": "Half of it" }] } });
    let mut data = stack.data.lock().unwrap();
    data.messages.entry("s1".into()).or_default().push(reply);
}

// Prevents: an answer that works for an hour, breaks, and is run again every
// minute for a day.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_that_wrote_something_and_broke_is_not_run_again() {
    let broke = json!({ "status": "failed", "reason": "cut off",
        "failure": { "code": "router/provider_transient", "retryable": true } });
    for wrote in [false, true] {
        let stack = agent().await;
        hit(&stack).await;
        came(&stack, "s1", 0).await;
        round(&stack).await;
        let turn = stack.record("s1").await.turn_id;
        if wrote {
            reply(&stack, &turn);
        }
        end(&stack, "s1", &turn, broke.clone()).await;
        // Without a word of it, nobody can say whether it got through: a try.
        let wait = stored(&stack, "s1").await.map(|wait| wait.shown);
        let step = wait.map(|wait| (wait.state, wait.step));
        let expected = (!wrote).then_some((WaitState::Waiting, Some(0)));
        assert_eq!(step, expected, "wrote: {wrote}");
    }
}

/// The turn that runs has done `minutes` of work.
async fn works_for(stack: &Stack, minutes: i64, wrote: bool) -> String {
    let running = stack.record("s1").await;
    let mut long = running.clone();
    long.started_at -= minutes * 60_000;
    let swapped = swap_record(&stack.deps, Some(&running), Some(&long)).await;
    assert!(swapped.unwrap());
    if wrote {
        reply(stack, &running.turn_id);
    }
    running.turn_id
}

// Prevents: a chat that works for days from limit to limit given up on as if
// every one of them had been a refused try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_between_two_limits_starts_the_count_over() {
    for (minutes, wrote, refused) in [(16, true, 0), (16, false, 1), (1, true, 1)] {
        let stack = agent().await;
        hit(&stack).await;
        came(&stack, "s1", 0).await;
        round(&stack).await;
        let turn = works_for(&stack, minutes, wrote).await;
        let resets = AgentMessage::now_ms() + HOUR;
        end(&stack, "s1", &turn, at_limit(resets)).await;
        let wait = stored(&stack, "s1").await.unwrap();
        assert_eq!(wait.shown.state, WaitState::Waiting);
        assert_eq!(wait.refused, refused, "{minutes} minutes, wrote: {wrote}");
    }
}

// Prevents: "Carry on" pressed while the chat works lost at the limit it then
// meets, and one that goes on for every limit after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_during_the_work_counts_for_one_limit() {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    let failed = hit(&stack).await;
    let again = RetryRequest {
        session_id: "s1".into(),
        report_to_parent: None,
    };
    crate::accounts::retry(&stack.deps, again).await.unwrap();
    let press = CarryOnRequest {
        session_id: "s1".into(),
        turn_id: failed,
    };
    carry_on(&stack.deps, press).await.unwrap();
    let turn = works_for(&stack, 16, true).await;
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s1", &turn, at_limit(resets)).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    came(&stack, "s1", 0).await;
    round(&stack).await;
    let turn = works_for(&stack, 16, true).await;
    end(&stack, "s1", &turn, at_limit(resets)).await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
}

// Prevents: the time a harness was down taken for work, and the wait the person
// asked for lost with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_that_ended_before_the_harness_went_down_did_not_go_on_working() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    let running = stack.record("s1").await;
    reply(&stack, &running.turn_id);
    let mut ended = running.clone();
    ended.status = TurnStatus::Failed;
    ended.failure = Some(limit_failure(None));
    // A minute's work, twenty minutes ago.
    ended.started_at -= 21 * 60_000;
    ended.ended_at = Some(ended.started_at + 60_000);
    let swapped = swap_record(&stack.deps, Some(&running), Some(&ended)).await;
    assert!(swapped.unwrap());
    came(&stack, "s1", 0).await;

    round(&stack).await;

    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.shown.turn_id, ended.turn_id);
    assert_eq!(wait.refused, 1);
}

// Prevents: a chat that starts on an account the person only just picked, for
// its project or as the default too, or on none while its worker is away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_would_go_on_with_another_account_does_not_start() {
    let accounts = |default: &str| {
        json!({ "available": true, "global": default, "accounts": [
            { "id": "main", "name": "Main" }, { "id": "work", "name": "Work" }] })
    };
    let stack = agent().await;
    describe(
        &stack,
        json!({ "stop": true, "retry": true, "accounts": true }),
    );
    stack.data.lock().unwrap().tmux = accounts("main");
    hit(&stack).await;
    let picked = stored(&stack, "s1").await.unwrap().picked;
    assert_eq!(picked.as_deref(), Some("main"));
    came(&stack, "s1", 0).await;

    stack.data.lock().unwrap().tmux = Value::Null;
    round(&stack).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    stack.data.lock().unwrap().tmux = accounts("work");
    // Picked between the look at the account and the start.
    let went = start(&stack.deps, "s1").await;
    assert_eq!(went.unwrap(), Look::Settled);
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    assert_eq!(stack.calls(TURN).len(), 1);
}

// Prevents: work on an account the person picked just as the chat's own try got
// its first step, which is when iii's loop resolves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_in_iiis_own_loop_checks_the_account_it_got() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let mut turn = failed_at_limit("s1", "t1");
    let on = |id: &str, source: &str| {
        Some(serde_json::from_value(json!({ "id": id, "source": source })).unwrap())
    };
    turn.account = on("main", "global");
    put_turn(&stack, &turn).await;
    turn_ended(&stack.deps, &turn).await;
    turn.account = on("work", "session");
    // A person's own message goes where they want it.
    let checked = async |turn: &_| try_account(&stack.deps, turn).await.unwrap();
    assert_eq!(checked(&turn).await, TryAccount::Same);

    came(&stack, "s1", 0).await;
    let trier = crate::limit_wait::Trier::Harness;
    starting(&stack.deps, "s1", trier).await.unwrap();
    assert_eq!(checked(&turn).await, TryAccount::Another);
    turn.account = on("default", "fallback");
    assert_eq!(checked(&turn).await, TryAccount::Gone);
    turn.account = None;
    assert_eq!(checked(&turn).await, TryAccount::Gone);
    turn.account = on("main", "global");
    assert_eq!(checked(&turn).await, TryAccount::Same);
}

// Prevents: a turn started beside a call the gate holds, because the harness has
// just come up and the gate has not said so yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_starts_before_the_gate_has_said_what_it_holds() {
    let mut stack = agent().await;
    stack.deps.needs_you = crate::needs_you::NeedsYou::default();
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    // An engine that has no gate may only have none yet.
    assert!(!stack.deps.needs_you.note_approvals_read(true));
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    stack.deps.needs_you.note_approvals_read(false);
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: one refusal counted twice, because a harness that went down in the
// middle of it tells of the turn's end again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turns_end_told_again_counts_once() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    let noted = stored(&stack, "s1").await;
    assert_eq!(noted.as_ref().unwrap().refused, 1);
    foreign_turn_ended(&stack.deps, &stack.record("s1").await).await;
    assert_eq!(stored(&stack, "s1").await, noted);

    // One that failed to start keeps why, for a harness that comes up after it.
    came(&stack, "s1", 0).await;
    stack.data.lock().unwrap().fail_turn = true;
    round(&stack).await;
    let notice = stack.record("s1").await.error_notice;
    assert_eq!(notice.as_deref(), Some("harness_start_failed"));
}

// Prevents: a default account whose worker restarts just then taken for one the
// person picked, or a chat that ran without it held up until it is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_that_are_away_for_a_moment_are_no_pick() {
    let turn = "acp-codex::harness::turn";
    let without = ["acp-codex::harness::describe", turn];
    let with = [
        "acp-codex::harness::describe",
        turn,
        "provider::openai-codex::accounts::describe",
        "provider::openai-codex::accounts::list",
    ];
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("studio"))).await;
    stack
        .data
        .lock()
        .unwrap()
        .describe
        .get_mut("acp-codex")
        .unwrap()["capabilities"]["retry"] = json!(true);
    set_carry_on(&stack.deps, true).await;
    hit(&stack).await;
    let picked = stored(&stack, "s1").await.unwrap().picked;
    assert_eq!(picked.as_deref(), Some("studio"));

    let stack = stack.with_registry(&without).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    assert_eq!(stack.calls(turn).len(), 1);

    let stack = stack.with_registry(&with).await;
    round(&stack).await;
    assert_eq!(stack.calls(turn).len(), 2);
    let running = stack.record("s1").await.turn_id;
    end(&stack, "s1", &running, json!({})).await;

    // One that ran on the built-in account meanwhile goes on there.
    let stack = stack.with_registry(&without).await;
    hit(&stack).await;
    let picked = stored(&stack, "s1").await.unwrap().picked;
    assert_eq!(picked.as_deref(), Some("default"));
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(stack.calls(turn).len(), 4);
}

/// The harness went down in a try `by` someone, days before the chat is due.
async fn went_down_trying(stack: &Stack, by: Trier) {
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.due_at_ms = Some(AgentMessage::now_ms() + 72 * HOUR);
        wait.shown.trying = Some(by);
        Ok(Some(wait))
    })
    .await
    .unwrap();
}

// Prevents: a chat that says for days that it tries again, though the harness
// went down before, or right after, the turn that tried.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_the_harness_went_down_in_is_over_once_it_is_back() {
    let stack = agent().await;
    let failed = hit(&stack).await;
    let trying = async || stored(&stack, "s1").await.unwrap().shown.trying;

    // Before the turn was there: it waits on, for the same time.
    went_down_trying(&stack, Trier::Person).await;
    let due = stored(&stack, "s1").await.unwrap().shown.due_at_ms;
    assert!(settle_left(&stack.deps).await);
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.trying, wait.due_at_ms), (None, due));
    assert_eq!(wait.turn_id, failed);
    assert_eq!(stack.calls(TURN).len(), 1, "nothing starts by it");

    // While the turn runs, in another worker: its end counts, not this.
    let turn = sends(&stack, "again").await;
    went_down_trying(&stack, Trier::Person).await;
    assert!(settle_left(&stack.deps).await);
    assert_eq!(trying().await, Some(Trier::Person));

    // A step holds the chat: asked again later.
    let step = stack.deps.locks.guard("s1").await;
    assert!(!settle_left(&stack.deps).await);
    drop(step);

    // Right after the turn, which got its answer.
    let running = stack.record("s1").await;
    let mut ended = running.clone();
    ended.status = TurnStatus::Completed;
    ended.ended_at = Some(AgentMessage::now_ms());
    let swapped = swap_record(&stack.deps, Some(&running), Some(&ended)).await;
    assert!(swapped.unwrap());
    assert_eq!(ended.turn_id, turn);
    // A record that can't be written then is not settled yet.
    stack.data.lock().unwrap().fail_limit_swap = true;
    assert!(!settle_left(&stack.deps).await);
    stack.data.lock().unwrap().fail_limit_swap = false;
    // Whoever tells the chat above of it may hold the chat for a moment.
    let settled = async {
        while !settle_left(&stack.deps).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let settled = tokio::time::timeout(Duration::from_secs(20), settled).await;
    settled.expect("settled once it can be written");
    assert_eq!(state(&stack).await, None, "the limit is behind it");
}

// Prevents: the same for a chat that does not wait, where nothing is ever due.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_of_a_chat_that_does_not_wait_is_over_too() {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    hit(&stack).await;
    sends(&stack, "again").await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    let running = stack.record("s1").await;
    let mut ended = running.clone();
    ended.status = TurnStatus::Failed;
    ended.ended_at = Some(AgentMessage::now_ms());
    ended.failure = Some(limit_failure(None));
    let swapped = swap_record(&stack.deps, Some(&running), Some(&ended)).await;
    assert!(swapped.unwrap());

    assert_eq!(round(&stack).await, None);
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        wait.trying,
        Some(Trier::Person),
        "not due, so never looked at"
    );
    // A harness that starts does.
    let looping = tokio::spawn(run(Arc::new(stack.deps.clone())));
    let settled = async {
        loop {
            let wait = stored(&stack, "s1").await.unwrap().shown;
            if wait.trying.is_none() {
                return wait;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let settled = tokio::time::timeout(Duration::from_secs(20), settled).await;
    looping.abort();
    let wait = settled.expect("settled as it starts");
    assert_eq!((wait.turn_id, wait.state), (ended.turn_id, WaitState::Off));

    // Its failure was the end when it happened, and is not told as one again.
    went_down_trying(&stack, Trier::Person).await;
    stack.data.lock().unwrap().metadata = json!({ "read_only": true });
    let told = || stack.calls(crate::events::ON_TURN_COMPLETED_FN).len();
    let before = told();
    assert!(settle_left(&stack.deps).await);
    assert_eq!(state(&stack).await, None);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(told(), before);
}

// Prevents: a parent that waits for hours for a sub-agent whose last try ended
// just as the harness went down.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missed_end_reaches_the_chat_above() {
    let stack = Stack::new().await;
    hear_ends(&stack).await;
    set_carry_on(&stack.deps, true).await;
    let mut child = failed_at_limit("s1", "t1");
    child.display_parent_session_id = Some("above".into());
    put_turn(&stack, &child).await;
    turn_ended(&stack.deps, &child).await;
    came(&stack, "s1", 0).await;

    child.turn_id = "t2".into();
    child.status = TurnStatus::Completed;
    child.failure = None;
    put_turn(&stack, &child).await;
    told(&stack, 0).await;
    round(&stack).await;
    assert_eq!(state(&stack).await, None);
    told(&stack, 1).await;
}

// Prevents: every chat started into a limit that is only just back at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_that_has_waited_longest_goes_first_and_the_next_after_a_pause() {
    let stack = agent().await;
    let resets = AgentMessage::now_ms() + HOUR;
    for (session_id, since) in [("s1", 2), ("s2", 1)] {
        let sent = json!({ "session_id": session_id, "message": "hello" });
        let sent = crate::functions::send::handle(&stack.deps, request(sent))
            .await
            .unwrap();
        end(&stack, session_id, &sent.turn_id, at_limit(resets)).await;
        store::update(&stack.deps, session_id, |wait| {
            let mut wait = wait.cloned().unwrap();
            wait.shown.since_ms = since;
            Ok(Some(wait))
        })
        .await
        .unwrap();
        came(&stack, session_id, 0).await;
    }
    let began = Instant::now();
    round(&stack).await;
    assert!(began.elapsed() >= SPACING);
    let turns = stack.calls(TURN);
    let started: Vec<&Value> = turns[2..].iter().map(|turn| &turn["session_id"]).collect();
    assert_eq!(started, ["s2", "s1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_in_iiis_own_loop_carries_on_too() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let failed = failed_at_limit("s1", "t1");
    put_turn(&stack, &failed).await;
    turn_ended(&stack.deps, &failed).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.harness), (WaitState::Waiting, None));

    came(&stack, "s1", 0).await;
    round(&stack).await;
    let running = crate::state::get_turn(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(running.turn_id, "t1");
    assert_eq!(running.status, TurnStatus::Running);
    assert_eq!(stack.calls("harness::turn").len(), 1);

    // It gets through: nothing is left to wait for.
    let mut done = running;
    done.status = TurnStatus::Completed;
    turn_ended(&stack.deps, &done).await;
    assert_eq!(state(&stack).await, None);

    // A turn the person had asked to stop makes no wait, whatever ended it.
    let mut stopped = failed_at_limit("s1", "t2");
    stopped.stopped_at = Some(1);
    turn_ended(&stack.deps, &stopped).await;
    assert_eq!(state(&stack).await, None);
}

/// The person writes into `s1`: the turn that starts. Only what has a key is a
/// person's.
async fn says(stack: &Stack, text: &str) -> String {
    let before = stack.record("s1").await.turn_id;
    let req = json!({ "session_id": "s1", "message": text, "idempotency_key": text });
    let sent = crate::functions::send::handle_call(&stack.deps, request(req))
        .await
        .unwrap();
    let turn = stack.record("s1").await.turn_id;
    assert_ne!(turn, before, "no turn started: {sent:?}");
    assert_eq!(turn, sent.turn_id);
    turn
}

// Prevents: work done twice, because nobody could read that it was done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_nobody_can_read_is_not_run_again() {
    let passing = json!({ "status": "failed", "reason": "connection lost",
        "failure": { "code": "router/provider_transient", "retryable": true } });
    // The chat's own try, or a message of the person's.
    for tried in [true, false] {
        let stack = agent().await;
        hit(&stack).await;
        let turn = if tried {
            came(&stack, "s1", 0).await;
            round(&stack).await;
            stack.record("s1").await.turn_id
        } else {
            says(&stack, "and this").await
        };
        stack.data.lock().unwrap().fail_messages = true;
        end(&stack, "s1", &turn, passing.clone()).await;
        assert_eq!(state(&stack).await, None, "tried: {tried}");
        // Its end is noted all the same: the chat does not go on "working".
        assert_eq!(stack.record("s1").await.status, TurnStatus::Failed);
    }

    // The limit itself says no: a refusal, and the time it names now counts.
    let stack = agent().await;
    hit(&stack).await;
    let turn = says(&stack, "and this").await;
    stack.data.lock().unwrap().fail_messages = true;
    let resets = AgentMessage::now_ms() + 2 * HOUR;
    end(&stack, "s1", &turn, at_limit(resets)).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!((wait.shown.due_at_ms, wait.refused), (Some(resets), 1));
}

// Prevents: an agent started every minute for a day, because its worker always
// answers too late.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_nobody_answered_in_time_uses_up_a_step() {
    for (late, step) in [(false, None), (true, Some(0))] {
        let stack = agent().await;
        hit(&stack).await;
        came(&stack, "s1", 0).await;
        round(&stack).await;
        let mut failed = stack.record("s1").await;
        failed.status = TurnStatus::Failed;
        let took = if late { TURN_START_TIMEOUT_MS } else { 5 };
        failed.ended_at = Some(failed.started_at + i64::try_from(took).unwrap());
        failed.undelivered_entry_id = Some("e_hello".into());
        failed.error_notice = Some("harness_start_failed".into());
        foreign_turn_ended(&stack.deps, &failed).await;
        let wait = stored(&stack, "s1").await.unwrap().shown;
        let expected = (WaitState::Waiting, step);
        assert_eq!((wait.state, wait.step), expected, "late: {late}");
    }
}

// Prevents: an agent that works although its worker answered too late, and is
// started again every minute.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_failed_after_the_agent_wrote_is_not_repeated() {
    let stack = agent().await;
    hit(&stack).await;
    came(&stack, "s1", 0).await;
    reply(&stack, "the next one");
    {
        let mut data = stack.data.lock().unwrap();
        data.fail_turn = true;
        let written = data.messages.get_mut("s1").unwrap().last_mut().unwrap();
        written["message"]["timestamp"] = json!(AgentMessage::now_ms() + 60_000);
    }
    round(&stack).await;
    assert_eq!(state(&stack).await, None);
}

// Prevents: a provider that is down asked every minute for a day, which it may
// charge for, and a chat that gives up because a worker was away for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_that_may_have_reached_the_provider_uses_up_a_step() {
    for (code, step) in [
        ("router/provider_transient", Some(0)),
        ("function_not_found", None),
        (crate::turn_loop::ENQUEUE_FAILED_CODE, None),
        (crate::accounts::ACCOUNTS_UNAVAILABLE_CODE, None),
    ] {
        let stack = Stack::new().await;
        set_carry_on(&stack.deps, true).await;
        let failed = failed_at_limit("s1", "t1");
        put_turn(&stack, &failed).await;
        turn_ended(&stack.deps, &failed).await;
        came(&stack, "s1", 0).await;
        round(&stack).await;
        let mut tried = crate::state::get_turn(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(tried.turn_id, "t1");
        tried.status = TurnStatus::Failed;
        tried.failure = Some(crate::types::turn::TurnFailure {
            code: code.into(),
            retryable: true,
            details: None,
        });
        turn_ended(&stack.deps, &tried).await;
        let wait = stored(&stack, "s1").await.unwrap().shown;
        assert_eq!(
            (wait.state, wait.step),
            (WaitState::Waiting, step),
            "{code}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_of_another_harness_waits_for_a_person() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let consults = json!({ "session_id": "s1", "conversation_id": "c1", "harness": "agent",
        "name": "Agent", "created_at_ms": 1 });
    let key = (crate::side_chat::consult::SCOPE.into(), "s1".into());
    stack.data.lock().unwrap().state.insert(key, consults);
    let failed = failed_at_limit("s1", "t1");
    put_turn(&stack, &failed).await;
    turn_ended(&stack.deps, &failed).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.can_carry_on), (WaitState::Off, false));
    assert!(wait.resets_at_ms.is_some(), "but it says when");
    let asked = CarryOnRequest {
        session_id: "s1".into(),
        turn_id: "t1".into(),
    };
    let refused = carry_on(&stack.deps, asked).await.unwrap_err();
    let code = refused.rejected_code();
    assert_eq!(code.as_deref(), Some("unsupported_by_harness"));
}

// Prevents: a loop that looks at the clock, or at the store, with no chat waiting.
#[tokio::test(start_paused = true)]
async fn with_nothing_to_wait_for_it_sleeps_until_a_record_changes() {
    let changed = Notify::new();
    let clock = || -> i64 { panic!("nobody waits: there is no time to look for") };
    let week = Duration::from_secs(7 * 24 * 3600);
    let asleep = sleep_until(&changed, None, clock);
    assert!(tokio::time::timeout(week, asleep).await.is_err());
    changed.notify_one();
    sleep_until(&changed, None, clock).await;
}

// Prevents: a computer that slept through the time, or whose clock was set,
// carrying on hours late.
#[tokio::test(start_paused = true)]
async fn it_looks_at_the_clock_on_the_wall_at_least_once_a_minute() {
    let changed = Notify::new();
    let began = Instant::now();
    let passed = || began.elapsed().as_millis() as i64;
    let minutes = |n: u64| Duration::from_secs(n * 60);
    sleep_until(&changed, Some(10 * 60_000), passed).await;
    let slept = began.elapsed();
    assert!(slept >= minutes(10) && slept < minutes(11), "{slept:?}");

    // The clock jumps ahead by five hours while it sleeps.
    let began = Instant::now();
    let jumped = || match began.elapsed().is_zero() {
        true => 0,
        false => 5 * HOUR,
    };
    sleep_until(&changed, Some(4 * HOUR), jumped).await;
    assert!(began.elapsed() <= minutes(1) + Duration::from_secs(1));

    // A change wakes it at once.
    let began = Instant::now();
    changed.notify_one();
    sleep_until(&changed, Some(HOUR), || 0).await;
    assert!(began.elapsed().is_zero());
}

/// The report of `s1`'s last turn.
async fn report(stack: &Stack) -> crate::functions::status::StatusReport {
    let request = crate::functions::status::StatusRequest {
        session_id: "s1".into(),
        verbose: false,
    };
    let report = crate::functions::status::handle(&stack.deps, request).await;
    report.unwrap().unwrap()
}

// Prevents: a schedule whose provider was away for a minute ends as failed, tries
// what a person stopped, or takes the person's next message along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_carries_on_after_a_provider_that_was_away() {
    let stack = agent().await;
    let away = json!({ "status": "failed", "reason": "it is down",
        "failure": { "code": "llm.transient", "retryable": true } });
    let sent = json!({ "session_id": "s1", "message": "every morning",
        "options": { "carry_on": true } });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    let turn = sent.unwrap().turn_id;
    let told = stack.calls(crate::limit_wait::ON_CHANGED_FN).len();
    end(&stack, "s1", &turn, away.clone()).await;
    let waits = report(&stack).await;
    let provider = waits.waiting_for_provider.expect("it waits");
    assert_eq!(provider.reason, crate::limit_wait::NotReady::ProviderAway);
    assert_eq!(provider.tries, 0);
    assert!(waits.waiting_for_limit.is_none() && waits.observing);
    let event = stack.calls(crate::events::ON_TURN_COMPLETED_FN).pop();
    let event = event.unwrap();
    assert!(event["waiting_for_provider"].is_object() && event["terminal"] == false);
    // It stands at no limit, so nobody hears that it does, but what it waits for.
    let heard = &stack.calls(crate::limit_wait::ON_CHANGED_FN)[told..];
    assert!(heard.iter().all(|event| event["wait"].is_null()));
    let last = &heard.last().unwrap()["provider_wait"];
    assert_eq!(
        (&last["reason"], &last["turn_id"]),
        (&json!("provider_away"), &json!(turn))
    );
    let listed = crate::limit_wait::list(&stack.deps, Default::default()).await;
    let listed = json!(listed.unwrap());
    assert_eq!(listed, json!({ "waits": [], "provider_waits": [last] }));

    came(&stack, "s1", 0).await;
    round(&stack).await;
    let turns = stack.calls(TURN);
    assert_eq!((turns.len(), &turns[1]["retry"]), (2, &json!(true)));
    assert!(turns.iter().all(|turn| turn.get("carry_on").is_none()));
    let turn = stack.record("s1").await.turn_id;
    let signed_out = json!({ "status": "failed", "reason": "sign in",
        "error_kind": "auth_required" });
    end(&stack, "s1", &turn, signed_out).await;
    let provider = report(&stack).await.waiting_for_provider.unwrap();
    assert_eq!(provider.reason, crate::limit_wait::NotReady::SignedOut);
    assert_eq!(provider.tries, 1);

    // Only a wait of the kind that is named ends.
    let stop = async |by| {
        let request = crate::limit_wait::DontWaitRequest {
            session_id: "s1".into(),
            by: Some(by),
        };
        let wait = crate::limit_wait::dont_wait(&stack.deps, request).await;
        wait.unwrap().unwrap().state
    };
    assert_eq!(stop(AskedBy::Person).await, WaitState::Waiting);
    assert_eq!(stop(AskedBy::Send).await, WaitState::Off);
    let over = report(&stack).await;
    assert!(over.waiting_for_provider.is_none() && !over.observing);
    assert_eq!(over.failure.unwrap().code, "llm.auth_expired");

    // The person's next message has asked for nothing.
    let turn = crate::functions::ext_turn::tests::start(&stack, "and now?").await;
    end(&stack, "s1", &turn, away).await;
    assert!(report(&stack).await.waiting_for_provider.is_none());
}

// Prevents: an agent's sentence on why it failed taken for its work, so that a schedule
// never waits for a sign-in, and real work done twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_agent_says_of_its_failure_is_no_work() {
    for (text, waits) in [("Sign in first.", true), ("I changed two files.", false)] {
        let stack = agent().await;
        let sent = json!({ "session_id": "s1", "message": "every morning",
            "options": { "carry_on": true } });
        let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
        let turn = sent.unwrap().turn_id;
        let reply = json!({ "entry_id": "e_said", "origin": { "turn_id": turn },
            "message": { "role": "assistant", "stop_reason": "error", "model": "m",
                "provider": "acp-fake", "timestamp": AgentMessage::now_ms(),
                "content": [{ "type": "text", "text": text }] } });
        {
            let mut data = stack.data.lock().unwrap();
            data.messages.entry("s1".into()).or_default().push(reply);
        }
        let signed_out = json!({ "status": "failed", "reason": "Sign in first.",
            "error_kind": "auth_required" });
        end(&stack, "s1", &turn, signed_out).await;
        let provider = report(&stack).await.waiting_for_provider;
        assert_eq!(provider.is_some(), waits, "{text}");

        // A person's own try is one for the send too, and changes nothing about it.
        if waits {
            let due = provider.unwrap().until_ms;
            let retry = RetryRequest {
                session_id: "s1".into(),
                report_to_parent: None,
            };
            crate::accounts::retry(&stack.deps, retry).await.unwrap();
            let last = stack.record("s1").await;
            assert!(last.carry_on);
            let away = json!({ "status": "failed", "reason": "down",
                "failure": { "code": "llm.transient", "retryable": true } });
            end(&stack, "s1", &last.turn_id, away).await;
            let provider = report(&stack).await.waiting_for_provider.unwrap();
            assert_eq!((provider.until_ms, provider.tries), (due, 0));
        }
    }
}

// Prevents: a chat that stands for hours while others on its account get answers; and one
// started by an answer that says nothing about its limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_in_another_chat_starts_the_ones_that_wait() {
    let stack = agent().await;
    hit(&stack).await;
    let named = |name: &str| Some(name.to_string());
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        (wait.shown.provider, wait.shown.model) = (named("p"), named("m"));
        // One that can be of this model alone.
        wait.shown.window = named("week");
        Ok(Some(wait))
    })
    .await
    .unwrap();
    let mut other = stack.record("s1").await;
    (other.provider, other.model) = (named("p"), named("m"));
    other.user_entry_id = None;
    (other.session_id, other.status) = ("s2".into(), TurnStatus::Completed);
    other.failure = None;
    other.started_at = AgentMessage::now_ms() + 1;
    let asked = |other: &crate::functions::ext_turn::ExtTurnRecord| CheckRequest {
        harness: Some(other.harness.clone()),
        provider: other.provider.clone(),
        model: other.model.clone(),
        ..Default::default()
    };
    let ready = async || check(&stack.deps, asked(&other)).await.unwrap().ready;
    let mut elsewhere = other.clone();
    elsewhere.model = named("another");
    foreign_turn_ended(&stack.deps, &elsewhere).await;
    assert!(round(&stack).await.is_some() && !ready().await);
    assert_eq!(stack.calls(TURN).len(), 1);

    foreign_turn_ended(&stack.deps, &other).await;
    assert!(ready().await, "a schedule need not wait either");
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a chat that stands for hours though its account answers another model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_of_another_model_ends_the_limit_of_five_hours() {
    let stack = one_at_its_limit_and_one_idle().await;
    set_carry_on(&stack.deps, true).await;
    crate::limit_wait::setting_changed(&stack.deps, true)
        .await
        .unwrap();
    assert!(round(&stack).await.is_some());
    assert_eq!(stack.calls(TURN).len(), 1);
    let mut other = stack.record("s2").await;
    other.model = Some("another".into());
    other.user_entry_id = None;
    other.started_at = AgentMessage::now_ms() + 1;
    foreign_turn_ended(&stack.deps, &other).await;
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

/// `s1` stands at its limit, and `s2`, in the same harness, has nothing to do.
async fn one_at_its_limit_and_one_idle() -> Stack {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    let sent = json!({ "session_id": "s1", "message": "hello", "provider": "p", "model": "m" });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s1", &sent.unwrap().turn_id, at_limit(resets)).await;
    let mut idle = stack.record("s1").await;
    (idle.session_id, idle.turn_id) = ("s2".into(), "t_idle".into());
    idle.status = TurnStatus::Completed;
    (idle.failure, idle.error_notice) = (None, None);
    (idle.reason, idle.result_error) = (None, None);
    assert!(swap_record(&stack.deps, None, Some(&idle)).await.unwrap());
    stack
}

/// Nobody has had an answer since `s1` met its limit.
async fn met_again(stack: &Stack) {
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.room_at_ms = None;
        Ok(Some(wait))
    })
    .await
    .unwrap();
}

async fn news(stack: &Stack, entry_id: &str) -> crate::functions::send::StartOutcome {
    news_to(stack, "s2", entry_id).await
}

async fn news_to(
    stack: &Stack,
    session_id: &str,
    entry_id: &str,
) -> crate::functions::send::StartOutcome {
    crate::functions::send::inject(
        &stack.deps,
        session_id,
        AgentMessage::user_text("[notification] the build is done"),
        Some(entry_id),
        Some(&json!({ "notification": true, "binding": "sub_1" })),
    )
    .await
    .unwrap()
}

// Prevents: a chat that nobody sits in front of sends each piece of news into a limit
// that is known, and never comes back to it; or one that forgets the first piece.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn news_waits_for_a_limit_another_chat_met() {
    let stack = one_at_its_limit_and_one_idle().await;
    let resets = stored(&stack, "s1").await.unwrap().shown.resets_at_ms;
    assert!(!news(&stack, "e_first").await.queued);
    assert_eq!(stack.calls(TURN).len(), 1, "nobody was asked");
    let held = stack.record("s2").await;
    assert_eq!(held.status, TurnStatus::Failed);
    assert_eq!(held.undelivered_entry_id.as_deref(), Some("e_first"));
    let wait = stored(&stack, "s2").await.unwrap();
    let met = stored(&stack, "s1").await.unwrap().met_at_ms();
    assert_eq!(wait.met_at_ms(), met, "met there, not here");
    let wait = wait.shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Send));
    assert_eq!((wait.due_at_ms, wait.resets_at_ms), (resets, resets));

    assert!(news(&stack, "e_second").await.queued);
    assert_eq!(stack.calls(TURN).len(), 1);
    let wait = stored(&stack, "s2").await.unwrap();
    assert_eq!((wait.refused, wait.shown.due_at_ms), (0, resets));

    came(&stack, "s2", 0).await;
    round(&stack).await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[1]["session_id"], "s2");
    assert_eq!(turns[1]["user_entry_id"], "e_first");
    let turn = stack.record("s2").await.turn_id;
    end(&stack, "s2", &turn, json!({})).await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 3, "{turns:?}");
    assert_eq!(turns[2]["user_entry_id"], "e_second");
    assert!(stored(&stack, "s2").await.is_none());
}

// Prevents: a person told to wait for a limit that may be over, or never was theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_person_asks_for_starts_at_once_all_the_same() {
    let stack = one_at_its_limit_and_one_idle().await;
    let write = async || {
        let sent = json!({ "session_id": "s2", "message": "and now?",
            "provider": "p", "model": "m" });
        let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
        sent.unwrap().turn_id
    };
    let turn = write().await;
    assert_eq!(stack.calls(TURN).len(), 2);
    end(&stack, "s2", &turn, json!({})).await;

    met_again(&stack).await;
    news(&stack, "e_first").await;
    assert_eq!(stack.calls(TURN).len(), 2);
    let retry = RetryRequest {
        session_id: "s2".into(),
        report_to_parent: None,
    };
    crate::accounts::retry(&stack.deps, retry).await.unwrap();
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 3, "a press");
    assert_eq!(turns[2]["user_entry_id"], "e_first");
    let turn = stack.record("s2").await.turn_id;
    end(&stack, "s2", &turn, json!({})).await;

    // The news goes first, and at once too.
    met_again(&stack).await;
    news(&stack, "e_second").await;
    assert_eq!(stack.calls(TURN).len(), 3);
    write().await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 4, "a message");
    assert_eq!(turns[3]["user_entry_id"], "e_second");
}

// Prevents: a person's message that waits for days behind news it came right after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn news_before_a_persons_message_is_not_held() {
    for person in [true, false] {
        let stack = one_at_its_limit_and_one_idle().await;
        let write = async |text: &str| {
            let sent = json!({ "session_id": "s2", "message": text, "provider": "p",
                "model": "m", "options": { "carry_on": !person } });
            let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
            sent.unwrap().turn_id
        };
        met_again(&stack).await;
        let mut busy = stack.record("s2").await;
        let idle = busy.clone();
        busy.status = TurnStatus::Running;
        assert!(
            swap_record(&stack.deps, Some(&idle), Some(&busy))
                .await
                .unwrap()
        );
        assert!(news(&stack, "e_first").await.queued);
        write("and now?").await;
        // Without an answer: that would say that there is room.
        end(
            &stack,
            "s2",
            &busy.turn_id,
            json!({ "status": "cancelled" }),
        )
        .await;
        let turns = stack.calls(TURN);
        assert_eq!(turns.len(), if person { 2 } else { 1 }, "{turns:?}");
    }
}

// Prevents: a chat that somebody stopped started again by news.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn news_does_not_undo_a_stop() {
    let stack = one_at_its_limit_and_one_idle().await;
    news(&stack, "e_first").await;
    let stop = crate::limit_wait::DontWaitRequest {
        session_id: "s2".into(),
        by: None,
    };
    crate::limit_wait::dont_wait(&stack.deps, stop)
        .await
        .unwrap();
    assert!(!crate::limit_wait::may_wait(&stack.deps, "s2").await);
    assert!(crate::limit_wait::may_wait(&stack.deps, "s1").await);
    news(&stack, "e_second").await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2, "the provider says it");
    let turn = stack.record("s2").await.turn_id;
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s2", &turn, at_limit(resets)).await;
    // The second one, which waited behind the first.
    assert_eq!(stack.calls(TURN).len(), 3);
    let turn = stack.record("s2").await.turn_id;
    end(&stack, "s2", &turn, at_limit(resets)).await;
    let wait = stored(&stack, "s2").await.unwrap().shown;
    assert_eq!((wait.state, wait.trying), (WaitState::Off, None));
    news(&stack, "e_third").await;
    assert_eq!(stack.calls(TURN).len(), 4, "to an idle chat");
    assert!(!stack.record("s2").await.carry_on);
}

fn rule_accounts(global: &str, automatic: bool, reason: &str) -> Value {
    json!({ "available": true, "global": global, "accounts": [
        { "id": "main", "name": "Personal" }, { "id": "work", "name": "Work" }],
        "last_switch": { "from": "main", "to": "work", "auto": automatic,
            "reason": reason, "at_ms": 1 } })
}

async fn rule_chat() -> (Stack, tempfile::TempDir) {
    let known = ["agent::harness::describe", TURN, "tmux::accounts::list"];
    let stack = agent().await.with_registry(&known).await;
    describe(
        &stack,
        json!({ "stop": true, "retry": true, "accounts": true }),
    );
    stack.data.lock().unwrap().tmux = rule_accounts("main", false, "");
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
    *stack.deps.config.write().await = Arc::new(cfg);
    (stack, dir)
}

fn switch_notices(stack: &Stack) -> Vec<Value> {
    stack
        .appended("s1")
        .into_iter()
        .filter(|entry| entry["custom"]["data"]["reason"] == "account_switched")
        .collect()
}

// Prevents: a chat left waiting after its rule switched, or started and told twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_chat_follows_the_rule_at_once_and_says_so_once() {
    for (by, reason) in [
        (AskedBy::Setting, "limit"),
        (AskedBy::Person, "back"),
        (AskedBy::Send, "week_90"),
    ] {
        let (stack, _dir) = rule_chat().await;
        hit(&stack).await;
        store::update(&stack.deps, "s1", |wait| {
            let mut wait = wait.cloned().unwrap();
            wait.shown.by = by;
            wait.shown.last_tried_at_ms = Some(AgentMessage::now_ms());
            Ok(Some(wait))
        })
        .await
        .unwrap();
        stack.data.lock().unwrap().tmux = rule_accounts("work", true, reason);
        follow_rule(&stack.deps).await;
        let due = stored(&stack, "s1").await.unwrap();
        assert!(decide::is_due(&due, AgentMessage::now_ms()));
        assert!(switch_notices(&stack).is_empty(), "it has not started");
        follow_rule(&stack.deps).await;
        assert_eq!(stored(&stack, "s1").await.unwrap(), due);
        round(&stack).await;
        follow_rule(&stack.deps).await;
        round(&stack).await;
        let turns = stack.calls(TURN);
        assert_eq!(turns.len(), 2, "{by:?}");
        assert_eq!(turns[1]["account"]["id"], "work");
        let notices = switch_notices(&stack);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["custom"]["custom_type"], "notice");
        assert_eq!(
            notices[0]["custom"]["data"]["message"],
            "Personal is at its limit. Carried on with Work."
        );
        let turn_id = turns[1]["turn_id"].as_str().unwrap();
        assert_eq!(
            notices[0]["entry_id"],
            format!("e_{turn_id}_account_switched")
        );
        assert_eq!(notices[0]["origin"]["turn_id"], turns[1]["turn_id"]);
    }
}

// Prevents: a manual choice, pin, unrelated family or stopped wait starting early.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_matching_automatic_default_switch_changes_the_wait() {
    for case in ["manual", "session", "project", "off", "provider", "to"] {
        let (stack, _dir) = rule_chat().await;
        hit(&stack).await;
        stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
        match case {
            "manual" => stack.data.lock().unwrap().tmux["last_switch"]["auto"] = json!(false),
            "session" => {
                stack.data.lock().unwrap().metadata = json!({ "claude_account": "work" });
            }
            "project" => {
                let path = stack.deps.cfg().await.projects_file_path.clone();
                let project = stack
                    .deps
                    .projects
                    .create(
                        &path,
                        crate::projects::NewProject {
                            name: "Example".into(),
                            color: "blue".into(),
                            folders: vec![_dir.path().to_string_lossy().into_owned()],
                            account: Some(json!({ "mode": "pinned", "account_id": "work" })),
                            autocompact: None,
                            skip_permissions: None,
                        },
                        None,
                    )
                    .await
                    .unwrap()
                    .project;
                stack.data.lock().unwrap().metadata = json!({ "project_id": project.id });
            }
            "off" => {
                control::dont_wait(
                    &stack.deps,
                    crate::limit_wait::DontWaitRequest {
                        session_id: "s1".into(),
                        by: None,
                    },
                )
                .await
                .unwrap();
            }
            "provider" => {
                store::update(&stack.deps, "s1", |wait| {
                    let mut wait = wait.cloned().unwrap();
                    wait.shown.reason = crate::limit_wait::NotReady::ProviderAway;
                    Ok(Some(wait))
                })
                .await
                .unwrap();
            }
            "to" => stack.data.lock().unwrap().tmux["last_switch"]["to"] = json!("other"),
            _ => unreachable!(),
        }
        let before = stored(&stack, "s1").await.unwrap();
        follow_rule(&stack.deps).await;
        round(&stack).await;
        assert_eq!(stored(&stack, "s1").await.unwrap(), before, "{case}");
        assert_eq!(stack.calls(TURN).len(), 1, "{case}");
        assert!(switch_notices(&stack).is_empty());
        if case != "off" {
            came(&stack, "s1", 0).await;
            round(&stack).await;
            assert_eq!(state(&stack).await, Some(WaitState::Off), "{case}");
            assert_eq!(stack.calls(TURN).len(), 1, "{case}");
        }
    }
}

// Prevents: a chat that stops waiting because the rule switched twice before anybody
// looked, or that waits for the old account though a person pressed "carry on" after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_switch_or_a_press_after_the_switch_moves_the_chat_too() {
    for pressed in [false, true] {
        let (stack, _dir) = rule_chat().await;
        set_carry_on(&stack.deps, !pressed).await;
        let failed = hit(&stack).await;
        let mut switched = rule_accounts("work", true, "limit");
        if !pressed {
            switched["last_switch"]["from"] = json!("third");
        }
        stack.data.lock().unwrap().tmux = switched;
        if pressed {
            assert_eq!(state(&stack).await, Some(WaitState::Off));
            let press = CarryOnRequest {
                session_id: "s1".into(),
                turn_id: failed,
            };
            carry_on(&stack.deps, press).await.unwrap();
        }
        follow_rule(&stack.deps).await;
        round(&stack).await;
        let turns = stack.calls(TURN);
        assert_eq!(turns.len(), 2, "{pressed}");
        assert_eq!(turns[1]["account"]["id"], "work");
        assert_eq!(switch_notices(&stack).len(), 1);
    }
}

// Prevents: a moved chat sent back to the old account's time by a press, and one that
// stops waiting because the rule switched while the chats before it were started.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_or_a_switch_at_the_last_moment_keeps_the_chat_on_its_way() {
    for pressed in [false, true] {
        let (stack, _dir) = rule_chat().await;
        let failed = hit(&stack).await;
        stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
        if pressed {
            follow_rule(&stack.deps).await;
            let press = CarryOnRequest {
                session_id: "s1".into(),
                turn_id: failed,
            };
            carry_on(&stack.deps, press).await.unwrap();
            follow_rule(&stack.deps).await;
        } else {
            came(&stack, "s1", 0).await;
        }
        round(&stack).await;
        let turns = stack.calls(TURN);
        assert_eq!(turns.len(), 2, "{pressed}");
        assert_eq!(turns[1]["account"]["id"], "work");
        // At its own time there is nothing to say: the old limit is over.
        assert_eq!(switch_notices(&stack).len(), usize::from(pressed));
    }
}

// Prevents: the hint of a switch starting a chat after that switch was undone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_undone_switch_restores_the_wait_and_is_checked_at_the_start() {
    for last_check in [false, true] {
        let (stack, _dir) = rule_chat().await;
        hit(&stack).await;
        let before = stored(&stack, "s1").await.unwrap().shown.due_at_ms;
        stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
        follow_rule(&stack.deps).await;
        stack.data.lock().unwrap().tmux = rule_accounts("main", false, "");
        if last_check {
            // Undone between the look and the start.
            let _ = start(&stack.deps, "s1").await;
            assert_eq!(state(&stack).await, Some(WaitState::Waiting));
            store::update(&stack.deps, "s1", |wait| {
                let mut wait = wait.cloned().unwrap();
                wait.shown.last_tried_at_ms = None;
                Ok(Some(wait))
            })
            .await
            .unwrap();
        }
        round(&stack).await;
        let restored = stored(&stack, "s1").await.unwrap();
        assert_eq!(restored.shown.due_at_ms, before);
        assert_eq!(restored.picked.as_deref(), Some("main"));
        assert_eq!(restored.shown.state, WaitState::Waiting);
        assert!(restored.moved.is_none());
        assert_eq!(stack.calls(TURN).len(), 1);
        assert!(switch_notices(&stack).is_empty());
    }
}

// Prevents: another account's limit starting a retry loop or keeping the old time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_new_accounts_limit_is_the_one_the_chat_waits_for() {
    let (stack, _dir) = rule_chat().await;
    hit(&stack).await;
    stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
    follow_rule(&stack.deps).await;
    round(&stack).await;
    let turn = stack.record("s1").await.turn_id;
    let reset = AgentMessage::now_ms() + 2 * HOUR;
    end(&stack, "s1", &turn, at_limit(reset)).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.picked.as_deref(), Some("work"));
    assert_eq!(wait.shown.due_at_ms, Some(reset));
    assert!(wait.moved.is_none());
    follow_rule(&stack.deps).await;
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
    assert_eq!(switch_notices(&stack).len(), 1);
}

// Prevents: the store and the accounts read every minute though no chat waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rule_costs_no_reads_without_waits() {
    let stack = Stack::new().await;
    let before = stack.data.lock().unwrap().calls.len();
    follow_rule(&stack.deps).await;
    assert_eq!(stack.data.lock().unwrap().calls.len(), before);
}

// Prevents: a wait that ends because the rule switched between the look at the chat and the
// first step of its turn, or the start of another harness's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_after_the_look_takes_the_starting_chat_along() {
    let (stack, _dir) = rule_chat().await;
    let account = |id: &str| -> Option<crate::accounts::TurnAccount> {
        Some(serde_json::from_value(json!({ "id": id, "source": "global" })).unwrap())
    };
    let mut turn = failed_at_limit("s1", "t1");
    turn.options.provider = Some("claude-code".into());
    turn.account = account("main");
    put_turn(&stack, &turn).await;
    turn_ended(&stack.deps, &turn).await;
    came(&stack, "s1", 0).await;
    starting(&stack.deps, "s1", Trier::Harness).await.unwrap();
    turn.turn_id = "t2".into();
    turn.status = TurnStatus::Running;
    turn.account = account("work");
    put_turn(&stack, &turn).await;
    // By hand it is another account, and by the rule its own.
    for (automatic, expected) in [(false, TryAccount::Another), (true, TryAccount::Same)] {
        stack.data.lock().unwrap().tmux = rule_accounts("work", automatic, "limit");
        let checked = try_account(&stack.deps, &turn).await.unwrap();
        assert_eq!(checked, expected);
    }
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.picked.as_deref(), Some("work"));
    assert_eq!(wait.shown.state, WaitState::Waiting);
    // Also for a harness that is about to get the turn.
    crate::limit_wait::may_start_on(&stack.deps, "s1", turn.account.as_ref())
        .await
        .unwrap();
}

// Prevents: iii's first step bypassing a changed rule or repeating the notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_first_step_follows_only_the_rule_it_still_finds() {
    for undone in [false, true] {
        let (stack, _dir) = rule_chat().await;
        let mut turn = failed_at_limit("s1", "t1");
        turn.options.provider = Some("claude-code".into());
        turn.account =
            Some(serde_json::from_value(json!({ "id": "main", "source": "global" })).unwrap());
        put_turn(&stack, &turn).await;
        turn_ended(&stack.deps, &turn).await;
        stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
        follow_rule(&stack.deps).await;
        starting(&stack.deps, "s1", Trier::Harness).await.unwrap();
        turn.turn_id = "t2".into();
        turn.status = TurnStatus::Running;
        turn.account = None;
        put_turn(&stack, &turn).await;
        assert_eq!(
            try_account(&stack.deps, &turn).await.unwrap(),
            TryAccount::Gone
        );
        turn.account =
            Some(serde_json::from_value(json!({ "id": "work", "source": "global" })).unwrap());
        if undone {
            turn.account.as_mut().unwrap().id = "main".into();
        }
        let checked = try_account(&stack.deps, &turn).await.unwrap();
        // Back on the old one it asks nobody, and the wait stays.
        let expected = if undone {
            TryAccount::Gone
        } else {
            TryAccount::Same
        };
        assert_eq!(checked, expected);
        if !undone {
            for _ in 0..2 {
                let account = turn.account.as_ref();
                tell_moved(&stack.deps, "s1", account, &turn.turn_id).await;
            }
        }
        assert_eq!(switch_notices(&stack).len(), usize::from(!undone));
    }
}

// Prevents: a child leaving its parent's account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_follows_its_parent() {
    let (stack, _dir) = rule_chat().await;
    let mut child = failed_at_limit("s1", "child");
    child.options.provider = Some("claude-code".into());
    child.account =
        Some(serde_json::from_value(json!({ "id": "main", "source": "global" })).unwrap());
    child.parent = Some(crate::types::turn::ParentLink {
        session_id: "above".into(),
        turn_id: "parent".into(),
        function_call_id: "call".into(),
    });
    let mut parent = failed_at_limit("above", "parent");
    parent.account = child.account.clone();
    put_turn(&stack, &parent).await;
    put_turn(&stack, &child).await;
    turn_ended(&stack.deps, &child).await;
    let before = stored(&stack, "s1").await.unwrap();
    stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
    follow_rule(&stack.deps).await;
    assert_eq!(stored(&stack, "s1").await.unwrap(), before);
    parent.account.as_mut().unwrap().id = "work".into();
    put_turn(&stack, &parent).await;
    follow_rule(&stack.deps).await;
    assert!(decide::is_due(
        &stored(&stack, "s1").await.unwrap(),
        AgentMessage::now_ms()
    ));
}

// Prevents: a chat that hears of the switch only a minute later while a client is open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_accounts_feed_makes_the_wait_due_for_each_family() {
    for family in ["claude-code", "codex"] {
        let (stack, _dir) = if family == "claude-code" {
            rule_chat().await
        } else {
            let (stack, dir) = codex_harness(json!({}), codex_accounts(json!("default"))).await;
            stack
                .data
                .lock()
                .unwrap()
                .describe
                .get_mut("acp-codex")
                .unwrap()["capabilities"]["retry"] = json!(true);
            set_carry_on(&stack.deps, true).await;
            (stack, dir)
        };
        hit(&stack).await;
        // What the wait itself said.
        let changed = &stack.deps.limit_waits.changed;
        let _ = tokio::time::timeout(Duration::from_millis(1), changed.notified()).await;
        let event = async |source: &str, output: Value| {
            crate::accounts_facade::deliver(&stack.deps, source, output).await;
        };
        if family == "claude-code" {
            let before = rule_accounts("main", false, "");
            let output = json!({ "usage": { "generated_at_ms": 1, "claude": before } });
            event("tmux::on-changed", output).await;
            let after = rule_accounts("work", true, "limit");
            stack.data.lock().unwrap().tmux = after.clone();
            let output = json!({ "usage": { "generated_at_ms": 2, "claude": after } });
            event("tmux::on-changed", output.clone()).await;
            event("tmux::on-changed", output).await;
        } else {
            let mut after = codex_accounts(json!("studio"));
            after["harnesses"][0]["switch"] = json!({ "delay_s": 0, "history": [],
                "last": { "from": "default", "to": "studio", "auto": true, "reason": "limit", "at_ms": 1 } });
            stack.data.lock().unwrap().codex_owner = after;
            event(
                "provider::openai-codex::accounts::on-changed",
                json!({ "family": "codex", "change": "default" }),
            )
            .await;
        }
        // The event wakes the loop, which looks for itself.
        tokio::time::timeout(Duration::from_secs(5), changed.notified())
            .await
            .expect("the event reaches the loop");
        follow_rule(&stack.deps).await;
        round(&stack).await;
        let notices = switch_notices(&stack);
        assert_eq!(notices.len(), 1, "{family}");
        let name = if family == "codex" { "Studio" } else { "Work" };
        assert_eq!(
            notices[0]["custom"]["data"]["message"],
            format!("Personal is at its limit. Carried on with {name}.")
        );
    }
}

// Prevents: announcing a switch when the worker never took the retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_that_did_not_start_says_nothing_about_switching() {
    let (stack, _dir) = rule_chat().await;
    hit(&stack).await;
    stack.data.lock().unwrap().tmux = rule_accounts("work", true, "limit");
    follow_rule(&stack.deps).await;
    stack.data.lock().unwrap().fail_turn = true;
    round(&stack).await;
    assert!(switch_notices(&stack).is_empty());
}

/// `s1` waits because the setting is on, on the account `main`; then news comes, which
/// meets the same limit: known beforehand, or said by the provider once more.
async fn news_into_a_wait_by_setting(known: bool) -> Stack {
    let stack = agent().await;
    describe(
        &stack,
        json!({ "stop": true, "retry": true, "accounts": true }),
    );
    on_account(&stack, "main");
    let mut sent = json!({ "session_id": "s1", "message": "hello" });
    if known {
        (sent["provider"], sent["model"]) = (json!("p"), json!("m"));
    }
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s1", &sent.unwrap().turn_id, at_limit(resets)).await;
    let before = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (before.state, before.by),
        (WaitState::Waiting, AskedBy::Setting)
    );

    news_to(&stack, "s1", "e_news").await;
    assert_eq!(stack.calls(TURN).len(), if known { 1 } else { 2 });
    let turn = stack.record("s1").await;
    assert_ne!(turn.turn_id, before.turn_id);
    assert!(turn.carry_on && turn.news);
    if !known {
        end(&stack, "s1", &turn.turn_id, at_limit(resets)).await;
    }
    let after = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (after.state, after.by),
        (WaitState::Waiting, AskedBy::Setting)
    );
    assert_eq!(after.due_at_ms, Some(resets));
    assert_eq!(after.turn_id, turn.turn_id, "the news is what goes on");
    stack
}

fn on_account(stack: &Stack, id: &str) {
    stack.data.lock().unwrap().tmux = json!({ "available": true, "global": id, "accounts": [
        { "id": "main", "name": "Main" }, { "id": "work", "name": "Work" }] });
}

// Prevents: a chat that starts although the setting was switched off, because news came
// while it waited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_setting_still_ends_a_wait_that_news_came_into() {
    for known in [true, false] {
        let stack = news_into_a_wait_by_setting(known).await;
        let asked = stack.calls(TURN).len();
        set_carry_on(&stack.deps, false).await;
        crate::limit_wait::setting_changed(&stack.deps, false)
            .await
            .unwrap();
        assert_eq!(state(&stack).await, Some(WaitState::Off), "known: {known}");
        round(&stack).await;
        assert_eq!(stack.calls(TURN).len(), asked);
    }
}

// Prevents: a chat that starts on an account the person only just picked by hand, because
// news came while it waited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_account_still_ends_a_wait_that_news_came_into() {
    for known in [true, false] {
        let stack = news_into_a_wait_by_setting(known).await;
        let asked = stack.calls(TURN).len();
        on_account(&stack, "work");
        came(&stack, "s1", 0).await;
        round(&stack).await;
        assert_eq!(state(&stack).await, Some(WaitState::Off), "known: {known}");
        assert_eq!(stack.calls(TURN).len(), asked);
    }
}

// Prevents: the same through the chat's own try, which answers the news once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_try_of_news_still_waits_by_the_setting() {
    let stack = news_into_a_wait_by_setting(false).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    let tried = stack.record("s1").await;
    assert_eq!((tried.status, tried.news), (TurnStatus::Running, true));
    let resets = AgentMessage::now_ms() + 2 * HOUR;
    end(&stack, "s1", &tried.turn_id, at_limit(resets)).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.shown.by, AskedBy::Setting);
    assert_eq!((wait.shown.due_at_ms, wait.refused), (Some(resets), 2));

    // Somebody who writes into the chat and asks for it is a send like any other.
    let sent = json!({ "session_id": "s1", "message": "every morning",
        "options": { "carry_on": true } });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    let turn = stack.record("s1").await;
    assert_eq!(sent.unwrap().turn_id, turn.turn_id);
    assert!(turn.carry_on && !turn.news);
    end(&stack, "s1", &turn.turn_id, at_limit(resets)).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Send));
}

// Prevents: the same in iii's own loop, where a retry builds the turn's options anew.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_own_loop_waits_by_the_setting_after_news_too() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let first = failed_at_limit("s1", "t1");
    put_turn(&stack, &first).await;
    turn_ended(&stack.deps, &first).await;
    let mut of_news = failed_at_limit("s1", "t2");
    of_news.options.carry_on_news(1);
    put_turn(&stack, &of_news).await;
    turn_ended(&stack.deps, &of_news).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.turn_id.as_str(), wait.by), ("t2", AskedBy::Setting));

    came(&stack, "s1", 0).await;
    round(&stack).await;
    let tried = crate::state::get_turn(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(tried.turn_id, "t2");
    assert!(tried.options.carry_on && tried.options.news);
    let mut refused = failed_at_limit("s1", &tried.turn_id);
    refused.options = tried.options;
    put_turn(&stack, &refused).await;
    turn_ended(&stack.deps, &refused).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (wait.state, wait.by),
        (WaitState::Waiting, AskedBy::Setting)
    );
}

// Prevents: "it no longer waits" on screen, and a chat that waits again as soon as the
// person's own try has failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_during_a_persons_try_holds_for_a_send_too() {
    let away = json!({ "status": "failed", "reason": "it is down",
        "failure": { "code": "llm.transient", "retryable": true } });
    for how in [at_limit(AgentMessage::now_ms() + HOUR), away] {
        let stack = agent().await;
        set_carry_on(&stack.deps, false).await;
        let sent = json!({ "session_id": "s1", "message": "every morning",
            "options": { "carry_on": true } });
        let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
        let resets = AgentMessage::now_ms() + HOUR;
        end(&stack, "s1", &sent.unwrap().turn_id, at_limit(resets)).await;
        let retry = RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        };
        crate::accounts::retry(&stack.deps, retry).await.unwrap();
        let stop = crate::limit_wait::DontWaitRequest {
            session_id: "s1".into(),
            by: None,
        };
        let stopped = crate::limit_wait::dont_wait(&stack.deps, stop).await;
        assert_eq!(stopped.unwrap().unwrap().state, WaitState::Off);
        let turn = stack.record("s1").await.turn_id;
        end(&stack, "s1", &turn, how).await;
        assert!(state(&stack).await.is_none_or(|now| now == WaitState::Off));
    }
}

// Prevents: an agent asked every minute for a day, and an error in the chat each time,
// because its worker is there but takes no turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_refuses_a_try_uses_up_the_steps() {
    let says_no = Ok(json!({ "accepted": false, "reason": "the folder is gone" }));
    for refusal in [says_no, Err("it can't".to_string())] {
        let stack = agent().await;
        hit(&stack).await;
        stack.data.lock().unwrap().refuse_turn = Some(refusal);
        for step in 0..3 {
            came(&stack, "s1", 0).await;
            round(&stack).await;
            assert!(stack.record("s1").await.refused);
            let wait = stored(&stack, "s1").await.unwrap().shown;
            assert_eq!((wait.state, wait.step), (WaitState::Waiting, Some(step)));
        }
        came(&stack, "s1", 0).await;
        round(&stack).await;
        assert_ne!(state(&stack).await, Some(WaitState::Waiting));
        assert_eq!(stack.calls(TURN).len(), 5);
    }
}

// Prevents: a worker that goes away as it is asked taken for one that refuses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_goes_away_just_then_is_no_try_either() {
    for code in ["channel_send_failed", "invocation_stopped"] {
        let stack = agent().await;
        hit(&stack).await;
        stack.data.lock().unwrap().refuse_turn = Some(Err(code.into()));
        came(&stack, "s1", 0).await;
        round(&stack).await;
        assert!(!stack.record("s1").await.refused, "{code}");
        let wait = stored(&stack, "s1").await.unwrap().shown;
        assert_eq!(
            (wait.state, wait.step),
            (WaitState::Waiting, None),
            "{code}"
        );
    }
}

// Prevents: every turn of every chat reading all the waits, because one chat stands at a
// limit that has long been over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_that_is_over_costs_other_chats_no_reads() {
    let stack = one_at_its_limit_and_one_idle().await;
    assert!(stack.deps.limit_waits.any(), "it still holds");
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.resets_at_ms = Some(AgentMessage::now_ms() - 1);
        Ok(Some(wait))
    })
    .await
    .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    let lists = || {
        let data = stack.data.lock().unwrap();
        let of_waits = |(function, payload): &&(String, Value)| {
            function.ends_with("::list") && payload["scope"] == crate::limit_wait::SCOPE
        };
        data.calls.iter().filter(of_waits).count()
    };
    let before = lists();
    news(&stack, "e_first").await;
    let turn = stack.record("s2").await.turn_id;
    end(&stack, "s2", &turn, json!({})).await;
    assert_eq!(stack.record("s2").await.status, TurnStatus::Completed);
    assert_eq!(lists(), before);
    assert!(stack.deps.limit_waits.has("s1"), "its own record is known");
}

// Prevents: a person who asks for an answer now told to wait for a limit that the harness
// only remembers, in iii's own loop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_loop_asks_the_provider_when_somebody_wants_an_answer_now() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let mut met = failed_at_limit("s2", "t_met");
    met.options.provider = Some("p".into());
    put_turn(&stack, &met).await;
    turn_ended(&stack.deps, &met).await;

    let mut next = failed_at_limit("s1", "t1");
    (next.status, next.failure) = (TurnStatus::Running, None);
    next.options = met.options.clone();
    for (carry_on, asked_now, known) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
    ] {
        (next.options.carry_on, next.asked_now) = (carry_on, asked_now);
        let limit = crate::turn_loop::known_limit(&stack.deps, &next).await;
        assert_eq!(limit.is_some(), known, "{carry_on}, {asked_now}");
    }
}

// Prevents: a chat that waits again although the setting was switched off, because news
// was just being answered then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setting_switched_off_while_news_runs_ends_its_wait_too() {
    let resets = AgentMessage::now_ms() + HOUR;
    for by_send in [false, true] {
        let stack = agent().await;
        hit(&stack).await;
        if by_send {
            let sent = json!({ "session_id": "s1", "message": "every morning",
                "options": { "carry_on": true } });
            let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
            sent.unwrap();
        } else {
            news_to(&stack, "s1", "e_news").await;
        }
        let turn = stack.record("s1").await;
        assert_eq!((turn.status, turn.news), (TurnStatus::Running, !by_send));
        set_carry_on(&stack.deps, false).await;
        crate::limit_wait::setting_changed(&stack.deps, false)
            .await
            .unwrap();
        end(&stack, "s1", &turn.turn_id, at_limit(resets)).await;
        // What a send asks for outlasts the setting.
        let expected = match by_send {
            true => (WaitState::Waiting, AskedBy::Send),
            false => (WaitState::Off, AskedBy::Setting),
        };
        let wait = stored(&stack, "s1").await.unwrap().shown;
        assert_eq!((wait.state, wait.by), expected);
    }
}

// Prevents: a second piece of news, or a schedule's message, that sends the first one into
// the known limit, and a schedule's word that gets lost on the way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_comes_behind_held_news_keeps_it_held() {
    let stack = news_into_a_wait_by_setting(true).await;
    assert!(news_to(&stack, "s1", "e_second").await.queued);
    assert_eq!(stack.calls(TURN).len(), 1, "nobody was asked");
    let held = stack.record("s1").await;
    assert_eq!(held.undelivered_entry_id.as_deref(), Some("e_news"));
    assert!(held.carry_on && held.news);
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (wait.state, wait.by),
        (WaitState::Waiting, AskedBy::Setting)
    );

    let sent = json!({ "session_id": "s1", "message": "every morning", "provider": "p",
        "model": "m", "options": { "carry_on": true } });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    assert_eq!(sent.unwrap().queued, Some(true));
    assert_eq!(stack.calls(TURN).len(), 1);
    let held = stack.record("s1").await;
    assert!(held.carry_on && !held.news);
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Send));
}

// Prevents: a schedule's word that isn't written down, because news had the turn carried
// on already.
#[test]
fn a_send_that_joins_news_is_new() {
    let mut options = failed_at_limit("s1", "t1").options;
    options.carry_on_news(7);
    assert!(!options.carry_on_with(None) && options.news);
    assert!(options.carry_on_with(Some(5)), "the send's own time");
    assert!(options.carry_on && !options.news);
    assert_eq!(options.carry_on_at, Some(5));
    assert!(!options.carry_on_with(Some(5)), "delivered twice");
    assert!(options.carry_on_with(Some(6)));
    options.carry_on_news(8);
    assert!(!options.news, "a send asked for it already");
    assert_eq!(options.carry_on_at, Some(6));
}

// Prevents: a wait that somebody ended coming back with the next failure, because a message
// in the queue had the unanswered one answered once more, or a schedule's own word after
// that which doesn't count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_ended_during_a_try_stays_ended_when_the_queue_goes_on() {
    // Also where it was ended just before that try was noted.
    for (asked_again, before) in [(false, false), (false, true), (true, false)] {
        let stack = Stack::new().await;
        let person = crate::limit_wait::Trier::Person;
        let mut failed = failed_at_limit("s1", "t1");
        failed.options.carry_on_with(Some(AgentMessage::now_ms()));
        put_turn(&stack, &failed).await;
        turn_ended(&stack.deps, &failed).await;
        assert_eq!(state(&stack).await, Some(WaitState::Waiting));
        if !before {
            starting(&stack.deps, "s1", person).await.unwrap();
        }
        let stop = crate::limit_wait::DontWaitRequest {
            session_id: "s1".into(),
            by: None,
        };
        crate::limit_wait::dont_wait(&stack.deps, stop)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
        // That try failed, and its message goes again with what waited behind it.
        let mut again = failed_at_limit("s1", "t2");
        again.options = failed.options.clone();
        if asked_again {
            again.options.carry_on_with(Some(AgentMessage::now_ms()));
        }
        starting(&stack.deps, "s1", person).await.unwrap();
        put_turn(&stack, &again).await;
        turn_ended(&stack.deps, &again).await;
        let expected = match asked_again {
            true => WaitState::Waiting,
            false => WaitState::Off,
        };
        assert_eq!(state(&stack).await, Some(expected));
    }
}

// Prevents: a wait the person took over given back to the send, because news came behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn news_behind_a_send_leaves_the_persons_wait_theirs() {
    let stack = one_at_its_limit_and_one_idle().await;
    let sent = json!({ "session_id": "s2", "message": "every morning", "provider": "p",
        "model": "m", "options": { "carry_on": true } });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    let turn_id = sent.unwrap().turn_id;
    assert_eq!(stack.calls(TURN).len(), 1, "held at the known limit");
    let wait = stored(&stack, "s2").await.unwrap().shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Send));
    let press = CarryOnRequest {
        session_id: "s2".into(),
        turn_id,
    };
    assert_eq!(
        carry_on(&stack.deps, press).await.unwrap().by,
        AskedBy::Person
    );
    assert!(news(&stack, "e_news").await.queued);
    assert_eq!(stack.calls(TURN).len(), 1);
    let wait = stored(&stack, "s2").await.unwrap().shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Person));
}

// Prevents: a schedule's message that nobody carries on once the setting is off, because
// news stood before it in the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_behind_news_in_the_queue_outlasts_the_setting() {
    let stack = news_into_a_wait_by_setting(true).await;
    came(&stack, "s1", 0).await;
    round(&stack).await;
    let tried = stack.record("s1").await;
    assert_eq!(tried.status, TurnStatus::Running);
    assert!(news_to(&stack, "s1", "e_second").await.queued);
    let sent = json!({ "session_id": "s1", "message": "every morning", "provider": "p",
        "model": "m", "options": { "carry_on": true } });
    let sent = crate::functions::send::handle(&stack.deps, request(sent)).await;
    assert_eq!(sent.unwrap().queued, Some(true));
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s1", &tried.turn_id, at_limit(resets)).await;
    // The news is held at the limit that is known, and the message behind it.
    assert_eq!(stack.calls(TURN).len(), 2);
    let held = stack.record("s1").await;
    assert_eq!(held.undelivered_entry_id.as_deref(), Some("e_second"));
    assert!(held.carry_on && !held.news);
    set_carry_on(&stack.deps, false).await;
    crate::limit_wait::setting_changed(&stack.deps, false)
        .await
        .unwrap();
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Send));
}

// Prevents: every chat waiting until tomorrow because none can answer first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_chats_notice_room_again_without_another_answer() {
    let (stack, _dir) = rule_chat().await;
    let stack = stack
        .with_registry(&[
            "agent::harness::describe",
            TURN,
            "tmux::accounts::list",
            "tmux::usage::read",
        ])
        .await;
    let now = AgentMessage::now_ms();
    let resets = now + 4 * HOUR;
    for id in ["s1", "s2"] {
        let sent = json!({ "session_id": id, "message": "hello" });
        let sent = crate::functions::send::handle(&stack.deps, request(sent))
            .await
            .unwrap();
        end(&stack, id, &sent.turn_id, at_limit(resets)).await;
        store::update(&stack.deps, id, |wait| {
            let mut wait = wait.cloned().unwrap();
            assert_eq!(wait.shown.account.as_deref(), Some("main"));
            assert_eq!(wait.shown.due_at_ms, Some(resets));
            wait.shown.since_ms = now - 3 * 60_000;
            wait.met_at_ms = Some(wait.shown.since_ms);
            Ok(Some(wait))
        })
        .await
        .unwrap();
    }
    stack.data.lock().unwrap().tmux["accounts"][0]["usage"] = json!({
        "as_of_ms": now, "five_hour": { "used_percent": 12, "resets_at_ms": resets }
    });
    let looping = tokio::spawn(run(Arc::new(stack.deps.clone())));
    let resumed = tokio::time::timeout(Duration::from_secs(5), async {
        while stack.calls(TURN).len() < 4 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    looping.abort();
    resumed.expect("both chats should look before their old time");
    assert_eq!(stack.calls("tmux::usage::read"), [json!({"refresh": true})]);
    for id in ["s1", "s2"] {
        assert_eq!(
            stored(&stack, id).await.unwrap().early.unwrap().due_at_ms,
            resets
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_usage_read_does_not_hold_a_stop_or_repeat_on_the_next_pass() {
    let (stack, _dir) = rule_chat().await;
    let stack = stack
        .with_registry(&[
            "agent::harness::describe",
            TURN,
            "tmux::accounts::list",
            "tmux::usage::read",
        ])
        .await;
    stack.data.lock().unwrap().tmux["hang_usage"] = json!(true);
    assert_eq!(round(&stack).await, None);
    let turn = hit(&stack).await;
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(round(&stack).await, Some(wait.met_at_ms() + 120_000));
    assert!(stack.calls("tmux::usage::read").is_empty());
    let at = wait.met_at_ms() + 120_000;
    let reads = |now| usage::schedule(&stack.deps, std::slice::from_ref(&wait), now);
    assert_eq!(reads(at), Some(at + 300_000));
    assert_eq!(reads(at + 1), Some(at + 300_000));
    tokio::time::timeout(Duration::from_secs(3), async {
        while stack.calls("tmux::usage::read").is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _guard = stack.deps.locks.guard("s1").await;
        control::stopped(&stack.deps, "s1", Some(&turn))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    assert_eq!(round(&stack).await, None);
    assert_eq!(stack.calls("tmux::usage::read").len(), 1);
    assert_eq!(stack.calls(TURN).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_refused_early_tries_leave_only_the_old_time() {
    let (stack, _dir) = rule_chat().await;
    let resets = AgentMessage::now_ms() + 4 * HOUR;
    let first = sends(&stack, "hello").await;
    end(&stack, "s1", &first, at_limit(resets)).await;
    for tries in 0..=3 {
        store::update(&stack.deps, "s1", |wait| {
            let mut wait = wait.cloned().unwrap();
            assert_eq!(wait.early_tries, tries);
            assert_eq!(wait.shown.due_at_ms, Some(resets));
            let now = AgentMessage::now_ms();
            wait.met_at_ms = Some(now - HOUR);
            wait.shown.last_tried_at_ms = Some(now - HOUR);
            let usage = serde_json::from_value(json!({"as_of_ms": now,
                "windows":[{"kind":"five_hour","used_percent":10}]}))
            .unwrap();
            decide::read_usage(&mut wait, &usage, now);
            Ok(Some(wait))
        })
        .await
        .unwrap();
        round(&stack).await;
        if tries == 3 {
            assert_eq!(stack.calls(TURN).len(), 4);
            assert_eq!(
                stored(&stack, "s1").await.unwrap().shown.due_at_ms,
                Some(resets)
            );
            break;
        }
        let turn = stack.record("s1").await.turn_id;
        end(&stack, "s1", &turn, at_limit(resets)).await;
    }
    came(&stack, "s1", 0).await;
    round(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_wait_reads_only_its_own_account_from_its_owner() {
    const READ: &str = "provider::openai-codex::accounts::usage::read";
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("default"))).await;
    let stack = stack
        .with_registry(&[
            "acp-codex::harness::describe",
            "acp-codex::harness::turn",
            "provider::openai-codex::accounts::describe",
            "provider::openai-codex::accounts::list",
            READ,
            "tmux::usage::read",
        ])
        .await;
    stack
        .data
        .lock()
        .unwrap()
        .describe
        .get_mut("acp-codex")
        .unwrap()["capabilities"]["retry"] = json!(true);
    set_carry_on(&stack.deps, true).await;
    hit(&stack).await;
    let now = AgentMessage::now_ms();
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.met_at_ms = Some(now - HOUR);
        Ok(Some(wait))
    })
    .await
    .unwrap();
    stack.data.lock().unwrap().codex_owner["harnesses"][0]["accounts"][0]["usage"] = json!({
        "as_of_ms":now, "windows":[{"kind":"five_hour","used_percent":15}]
    });
    let next = round(&stack).await.unwrap();
    assert!((now + 15 * 60_000..=AgentMessage::now_ms() + 15 * 60_000).contains(&next));
    tokio::time::timeout(Duration::from_secs(5), async {
        while stored(&stack, "s1").await.unwrap().early.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        stack.calls(READ),
        [json!({"harness":"codex", "account":"default", "refresh":true})]
    );
    assert!(stack.calls("tmux::usage::read").is_empty());
}

const DEMO_READ: &str = "demo::accounts::usage::read";

async fn demo_wait(can_read: bool, windows: Value) -> (Stack, tempfile::TempDir, Wait) {
    let (stack, dir) = rule_chat().await;
    let stack = stack
        .with_registry(&[
            "agent::harness::describe",
            TURN,
            "demo::accounts::describe",
            "demo::accounts::list",
            DEMO_READ,
            "tmux::usage::read",
        ])
        .await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.get_mut("agent").unwrap()["account_family"] = json!("agent");
        data.demo_owner = codex_accounts(json!("default"));
        let family = &mut data.demo_owner["harnesses"][0];
        family["id"] = json!("agent");
        family["name"] = json!("Agent");
        family["owner"] = json!("demo");
        family["runs"] = json!(["agent"]);
        family["can"]["usage"] = json!(can_read);
    }
    hit(&stack).await;
    let now = AgentMessage::now_ms();
    let wait = store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.met_at_ms = Some(now - 180_000);
        Ok(Some(wait))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(wait.shown.account.as_deref(), Some("default"));
    stack.data.lock().unwrap().demo_owner["harnesses"][0]["accounts"][0]["usage"] =
        json!({"as_of_ms": now, "windows": windows});
    (stack, dir, wait)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_owner_that_reports_usage_can_resume_its_waiting_chat() {
    let windows = json!([{"kind":"five_hour","used_percent":12}]);
    let (stack, _dir, wait) = demo_wait(true, windows).await;
    usage::read(&stack.deps, vec![wait]).await;
    round(&stack).await;
    assert_eq!(
        stack.calls(DEMO_READ),
        [json!({"harness":"agent","account":"default","refresh":true})]
    );
    assert!(stack.calls("tmux::usage::read").is_empty());
    assert_eq!(stack.calls(TURN)[1]["retry"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_registered_read_without_the_usage_capability_is_not_called() {
    let windows = json!([{"kind":"five_hour","used_percent":12}]);
    let (stack, _dir, wait) = demo_wait(false, windows).await;
    usage::read(&stack.deps, vec![wait.clone()]).await;
    assert!(stack.calls(DEMO_READ).is_empty());
    assert!(stack.calls("tmux::usage::read").is_empty());
    assert_eq!(stored(&stack, "s1").await, Some(wait));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_only_for_groups_or_models_are_read_once_for_the_same_wait() {
    let windows = json!([
        {"kind":"five_hour","group":{"id":"one","name":"One"},"used_percent":12},
        {"kind":"week","model":"other","used_percent":10}
    ]);
    let (stack, _dir, wait) = demo_wait(true, windows).await;
    usage::read(&stack.deps, vec![wait.clone()]).await;
    let now = AgentMessage::now_ms();
    for minutes in [5, 20] {
        assert_eq!(
            usage::schedule(
                &stack.deps,
                std::slice::from_ref(&wait),
                now + minutes * 60_000
            ),
            None
        );
    }
    assert_eq!(stack.calls(DEMO_READ).len(), 1);
    assert_eq!(stored(&stack, "s1").await.as_ref(), Some(&wait));

    let mut later = wait;
    later.shown.turn_id = "another".into();
    later.met_at_ms = Some(now);
    assert_eq!(
        usage::schedule(&stack.deps, &[later], now),
        Some(now + 120_000)
    );
}

// Prevents: one agent's old wait that delays the first reading for another agent's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_agents_whose_accounts_share_a_name_are_read_each_in_its_own_time() {
    let windows = json!([{"kind":"five_hour","used_percent":100}]);
    let (stack, _dir, old) = demo_wait(true, windows).await;
    let now = AgentMessage::now_ms();
    let mut new = old.clone();
    new.shown.session_id = "s2".into();
    new.shown.harness = Some("other".into());
    new.met_at_ms = Some(now);
    assert_eq!(new.shown.account, old.shown.account);
    let both = [old, new];
    // The old one is read now and then in five minutes, the new one in two.
    assert_eq!(
        usage::schedule(&stack.deps, &both, now),
        Some(now + 120_000)
    );
}
