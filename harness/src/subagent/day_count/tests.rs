//! The day's count over the side chat's fake engine: no live engine, no model.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::ask_store::{self, AskState};
use crate::functions::stop::{self, StopRequest};
use crate::side_chat::tests::{Fake, MAIN, main_record};
use crate::types::turn::CallCheckpoint;

const HOUR: i64 = 60 * 60 * 1_000;

fn call(n: usize) -> Call {
    Call {
        session_id: "s".into(),
        turn_id: "t".into(),
        call_id: format!("fc_{n}"),
        name: "Reviewer".into(),
    }
}

fn goes_on(_: &Call) -> bool {
    false
}

// Prevents: the limit off by one, and sub-agents of yesterday that count.
#[test]
fn the_61st_asks_and_a_start_counts_for_24_hours() {
    let mut count = Count::default();
    for n in 0..60 {
        assert_eq!(count.take(&call(n), 60, n as i64), Place::Taken, "{n}");
    }
    assert_eq!(count.take(&call(0), 60, 60), Place::Taken, "run twice");
    let full = serde_json::to_value(&count).unwrap();
    assert_eq!(count.take(&call(60), 60, HOUR), Place::Asks);
    assert_eq!(count.told(), Some(60));

    let mut last_ms = Count::read(&full, 24 * HOUR - 1);
    assert_eq!(last_ms.take(&call(60), 60, 0), Place::Asks);
    let mut a_day_later = Count::read(&full, 24 * HOUR);
    assert_eq!(a_day_later.take(&call(60), 60, 0), Place::Taken);
    let much_later = Count::read(&full, 25 * HOUR);
    assert_eq!(much_later, Count::default(), "nothing is kept for good");
}

// Prevents: a card for each of many starts at once, and a start that a
// stopped turn's place, or its card, leaves waiting for good.
#[test]
fn others_wait_behind_one_card_and_one_that_leaves_lets_the_next_go_on() {
    let mut count = Count::default();
    let places: Vec<Place> = (0..4).map(|n| count.take(&call(n), 1, 0)).collect();
    let expected = [Place::Taken, Place::Asks, Place::Waits, Place::Waits];
    assert_eq!(places, expected);

    let gone = |n: usize| BTreeSet::from([call(n).key()]);
    let next = count.leave(&gone(1), 1, 0, goes_on);
    assert_eq!(next.ask, Some((call(2), Some(1))));
    let next = count.leave(&gone(2), 1, 0, |c| c.call_id == "fc_3");
    assert_eq!(next, Next::default(), "its turn is being stopped too");
    assert!(count.asking.is_none() && count.waiting.is_empty());
}

// Prevents: a yes delivered again (a restart) that makes room twice, and one
// that forgets how many there were.
#[test]
fn a_yes_makes_room_once_and_the_next_card_tells_them_all() {
    let mut count = Count::default();
    for n in 0..3 {
        count.take(&call(n), 2, 0);
    }
    let next = count.answer(&call(2), Said::More(2), 2, 0, goes_on);
    assert_eq!(next.go, [call(2)]);
    assert_eq!(count.take(&call(3), 2, 0), Place::Taken);
    let again = count.answer(&call(2), Said::More(2), 2, 0, goes_on);
    assert_eq!(again.go, [call(2)]);
    assert_eq!(count.take(&call(4), 2, 0), Place::Asks);
    assert_eq!(count.told(), Some(4));
}

// Prevents: "Start up to 2 more" that starts 60, because the limit was raised
// while the card was open.
#[test]
fn a_yes_allows_what_the_card_said_whatever_the_limit_is_by_then() {
    let started_after = |limit: usize| {
        let mut count = Count::default();
        for n in 0..5 {
            count.take(&call(n), 4, 0);
        }
        count.answer(&call(4), Said::More(4), limit, 0, goes_on);
        let more = (5..200).take_while(|n| count.take(&call(*n), limit, 0) == Place::Taken);
        1 + more.count()
    };
    assert_eq!(started_after(4), 4);
    assert_eq!(started_after(6), 4, "two by the new limit, two by the yes");
    assert_eq!(
        started_after(60),
        56,
        "the new limit has room without a yes"
    );
    assert_eq!(started_after(2), 2, "never more than the limit");
}

// Prevents: a call the person said no to that starts because the harness was
// away for more than the 24 hours a start counts.
#[test]
fn a_no_does_not_run_out() {
    let mut count = Count::default();
    for n in 0..3 {
        count.take(&call(n), 1, 0);
    }
    count.answer(&call(1), Said::No, 1, 0, goes_on);
    let stored = serde_json::to_value(&count).unwrap();
    let mut later = Count::read(&stored, 72 * HOUR);
    assert!(later.has_room(1));
    for n in [1, 2] {
        assert_eq!(later.take(&call(n), 1, 72 * HOUR), Place::Refused);
    }
}

/// The chat [`MAIN`] in a turn, on an engine with this limit.
async fn chat(limit: u32) -> (Fake, TurnRecord) {
    let fake = Fake::with_conversation().await;
    limit_to(&fake, limit).await;
    let mut turn = main_record();
    turn.status = TurnStatus::Running;
    turn.parent = None;
    turn.account = None;
    turn.options.budget_root_session_id = None;
    turn.options.max_total_tokens = None;
    fake.put_turn(&turn).await;
    (fake, turn)
}

async fn limit_to(fake: &Fake, limit: u32) {
    let mut cell = fake.deps.config.write().await;
    let mut cfg = (**cell).clone();
    cfg.max_children_per_day = limit;
    *cell = Arc::new(cfg);
}

/// A spawn as the turn loop runs it: a held one is kept on the turn.
async fn start(fake: &Fake, turn: &mut TurnRecord, call_id: &str, args: Value) -> Option<ChildIds> {
    let started = match admit(&fake.deps, turn, call_id, &args, None).await {
        Ok(Admitted::Goes(goes)) => super::start(&fake.deps, turn, call_id, &args, goes).await,
        Ok(Admitted::Held(held)) => {
            hold(fake, turn, call_id, held.by, args).await;
            ask(&fake.deps, held).await;
            return None;
        }
        Err(data) => Err(data),
    };
    Some(started.unwrap_or_else(|data| panic!("{}", ContentBlock::join_text(&data.content))))
}

async fn hold(fake: &Fake, turn: &mut TurnRecord, call_id: &str, holder: &str, args: Value) {
    let held: CallCheckpoint = serde_json::from_value(json!({ "state": "pending",
        "function_id": SPAWN_ID, "held_by": holder, "held_arguments": args }))
    .unwrap();
    turn.calls.insert(call_id.into(), held);
    turn.status = TurnStatus::AwaitingFunctions;
    fake.put_turn(turn).await;
}

fn task() -> Value {
    json!({ "task": "Review the login form" })
}

/// The turn of a sub-agent that may start its own.
async fn turn_of(fake: &Fake, child: &ChildIds) -> TurnRecord {
    let mut turn = fake.turn(&child.session_id).await.unwrap();
    turn.status = TurnStatus::Running;
    fake.put_turn(&turn).await;
    turn
}

fn children(fake: &Fake) -> usize {
    fake.calls_to("session::create").len()
}

async fn cards(fake: &Fake) -> Vec<Entry> {
    let mut cards = ask_store::all(&fake.deps).await.unwrap();
    cards.sort_by_key(|card| card.asked_at);
    cards
}

async fn open(fake: &Fake) -> Vec<Entry> {
    let mut cards = cards(fake).await;
    cards.retain(|card| card.state == AskState::Open);
    cards
}

fn answer_to(card: &Entry, choice: &str) -> ask_store::AnswerRequest {
    serde_json::from_value(json!({ "session_id": card.session_id,
        "question_id": card.question_id, "by": { "channel": "chat" },
        "answers": [{ "header": "Sub-agents", "choice": choice }] }))
    .unwrap()
}

async fn choose(fake: &Fake, card: &Entry, choice: &str) {
    let closed = ask_store::answer(&fake.deps, answer_to(card, choice)).await;
    assert_eq!(closed.unwrap().outcome, Some(ask_store::Outcome::Answered));
}

/// The held calls of `session` once none of `calls` is held any more.
async fn settled(fake: &Fake, session: &str, calls: &[&str]) -> TurnRecord {
    for _ in 0..300 {
        let turn = fake.turn(session).await.unwrap();
        if calls
            .iter()
            .all(|id| turn.calls[*id].state == CallState::Done)
        {
            return turn;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{calls:?} still wait");
}

/// Until one card is open that is not `before`.
async fn next_card(fake: &Fake, before: &Entry) -> Entry {
    for _ in 0..300 {
        let mut now = open(fake).await;
        now.retain(|card| card.question_id != before.question_id);
        if let Some(card) = now.pop() {
            return card;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nobody was asked");
}

fn told(fake: &Fake, session: &str, words: &str) -> usize {
    let data = fake.data.lock().unwrap();
    let entries = data.entries.get(session).into_iter().flatten();
    entries.filter(|e| e.to_string().contains(words)).count()
}

// Prevents: a sub-agent that starts a count of its own; another task for one
// that exists, or a start that failed, taking a place; a wait that is a
// refusal; a card that does not say what it is about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tree_counts_new_chats_at_its_top_and_then_asks_in_the_chat_that_wants_more() {
    let (fake, mut top) = chat(2).await;
    let orchestrator = json!({ "task": "Lead", "options": { "orchestrator": true } });
    let child = start(&fake, &mut top, "fc_1", orchestrator).await.unwrap();
    let again = json!({ "task": "And this", "session_id": child.session_id });
    let same = start(&fake, &mut top, "fc_2", again).await.unwrap();
    assert!(same.reused);
    // This engine makes no session by a given id.
    let fails = json!({ "task": "Fails", "session_id": "s_unknown" });
    let Ok(Admitted::Goes(goes)) = admit(&fake.deps, &top, "fc_3", &fails, None).await else {
        panic!("there is room");
    };
    let failed = super::start(&fake.deps, &top, "fc_3", &fails, goes).await;
    assert!(failed.is_err());

    let mut below = turn_of(&fake, &child).await;
    let second = start(&fake, &mut below, "fc_1", task()).await;
    assert!(second.is_some(), "the second of two");
    assert!(cards(&fake).await.is_empty());
    assert!(start(&fake, &mut below, "fc_2", task()).await.is_none());
    assert_eq!(children(&fake), 2);

    assert_eq!(
        fake.state(SCOPE, MAIN)["started"].as_array().unwrap().len(),
        2
    );
    assert!(fake.state(SCOPE, &child.session_id).is_null());
    let card = open(&fake).await.remove(0);
    assert_eq!(card.session_id, child.session_id);
    let question = &card.questions[0];
    assert_eq!(
        question.question,
        "This chat and its sub-agents started 2 sub-agents in the last 24 hours. Start more?"
    );
    let labels: Vec<&str> = question.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Start up to 2 more", ONLY_THIS, NO]);
    assert!(card.about.why.unwrap().contains("Review the login form"));

    super::delete(&fake.deps, MAIN).await.unwrap();
    assert!(fake.state(SCOPE, MAIN).is_null());
}

// Prevents: a second question after a yes to all, in any chat of the tree.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_more_lets_all_that_wait_in_the_tree_go_on() {
    let (fake, mut top) = chat(3).await;
    let orchestrator = json!({ "task": "Lead", "options": { "orchestrator": true } });
    let child = start(&fake, &mut top, "fc_1", orchestrator).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        start(&fake, &mut top, id, task()).await.unwrap();
    }
    let mut below = turn_of(&fake, &child).await;
    assert!(start(&fake, &mut top, "fc_4", task()).await.is_none());
    assert!(start(&fake, &mut top, "fc_5", task()).await.is_none());
    assert!(start(&fake, &mut below, "fc_1", task()).await.is_none());
    let card = open(&fake).await;
    assert_eq!(card.len(), 1);

    choose(&fake, &card[0], "Start up to 3 more").await;
    let turn = settled(&fake, MAIN, &["fc_4", "fc_5"]).await;
    assert!(turn.calls["fc_5"].child_session_id.is_some());
    settled(&fake, &child.session_id, &["fc_1"]).await;
    assert_eq!((children(&fake), cards(&fake).await.len()), (6, 1));
}

// Prevents: one yes that starts two, and a no that is only about one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_this_one_starts_one_and_the_next_asks_and_no_ends_all_that_wait() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3", "fc_4"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    let first = open(&fake).await.remove(0);
    choose(&fake, &first, ONLY_THIS).await;
    settled(&fake, MAIN, &["fc_2"]).await;
    let second = next_card(&fake, &first).await;
    assert!(
        second.questions[0]
            .question
            .contains("started 2 sub-agents")
    );
    assert_eq!(children(&fake), 2);

    choose(&fake, &second, NO).await;
    settled(&fake, MAIN, &["fc_3", "fc_4"]).await;
    assert_eq!((children(&fake), open(&fake).await.len()), (2, 0));
    assert_eq!(told(&fake, MAIN, "Work with the sub-agents you have"), 2);
}

// Prevents: two that both take the last place, and a card for each of the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_at_once_at_the_last_place_are_one_start_and_one_card() {
    let (fake, turn) = chat(1).await;
    let mut all = tokio::task::JoinSet::new();
    for n in 0..8 {
        let (deps, turn) = (fake.deps.clone(), turn.clone());
        all.spawn(async move {
            let id = format!("fc_{n}");
            match admit(&deps, &turn, &id, &task(), None).await {
                Ok(Admitted::Goes(goes)) => {
                    super::start(&deps, &turn, &id, &task(), goes).await.is_ok()
                }
                Ok(Admitted::Held(held)) => {
                    ask(&deps, held).await;
                    false
                }
                Err(data) => panic!("{data:?}"),
            }
        });
    }
    let started = all.join_all().await.into_iter().filter(|s| *s).count();
    assert_eq!((started, children(&fake)), (1, 1));
    assert_eq!(cards(&fake).await.len(), 1);
}

// Prevents: a call that waits for good, or starts twice, because the harness
// died after the answer and before what follows from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_keeps_the_count_and_takes_up_what_an_answer_left() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    // Held, with a card: a restart has nothing to do.
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!((children(&fake), open(&fake).await.len()), (1, 1));

    // The yes is in the count, and the harness died.
    let asked = Call {
        session_id: MAIN.into(),
        turn_id: top.turn_id.clone(),
        call_id: "fc_2".into(),
        name: String::new(),
    };
    change(&fake.deps, MAIN, |count, now| {
        count.answer(&asked, Said::OnlyThis, 1, now, goes_on);
    })
    .await
    .unwrap();
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    settled(&fake, MAIN, &["fc_2"]).await;
    let first = cards(&fake).await.remove(0);
    let second = next_card(&fake, &first).await;
    assert!(second.question_id.contains("fc_3"));
    assert_eq!(children(&fake), 2);
}

// Prevents: a call the person said no to that asks again, or starts, because
// the harness died before the call had its refusal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_holds_for_all_that_waited_when_the_harness_dies_after_it() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    let asked = Call {
        session_id: MAIN.into(),
        turn_id: top.turn_id.clone(),
        call_id: "fc_2".into(),
        name: String::new(),
    };
    change(&fake.deps, MAIN, |count, now| {
        count.answer(&asked, Said::No, 1, now, goes_on);
        // Meanwhile the starts of yesterday are over: there would be room.
        count.started.clear();
    })
    .await
    .unwrap();
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    settled(&fake, MAIN, &["fc_2", "fc_3"]).await;
    assert_eq!((children(&fake), cards(&fake).await.len()), (1, 1));
    assert_eq!(told(&fake, MAIN, "Work with the sub-agents you have"), 2);

    // They have it: the next no is all that is kept.
    let next = Call {
        call_id: "fc_4".into(),
        ..asked
    };
    settle(&fake.deps, &next, Said::No).await.unwrap();
    let kept = fake.state(SCOPE, MAIN)["refused"].clone();
    assert_eq!(kept.as_array().unwrap().len(), 1, "{kept}");
    assert_eq!(kept[0]["call_id"], "fc_4");
}

// Prevents: a no that is none any more once the limit is switched off, when
// the harness died before the calls had it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_holds_when_the_limit_is_switched_off_after_it() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    let asked = call_in(&top, "fc_2");
    change(&fake.deps, MAIN, |count, now| {
        count.answer(&asked, Said::No, 1, now, goes_on);
    })
    .await
    .unwrap();
    limit_to(&fake, 0).await;
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    settled(&fake, MAIN, &["fc_2", "fc_3"]).await;
    assert_eq!(children(&fake), 1);
    assert_eq!(told(&fake, MAIN, "Work with the sub-agents you have"), 2);
}

// Prevents: a place that is free again because the answer it was given with is
// delivered once more after the start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_comes_again_gives_no_place_back() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    assert!(start(&fake, &mut top, "fc_2", task()).await.is_none());
    let card = open(&fake).await.remove(0);
    choose(&fake, &card, "Start up to 1 more").await;
    let mut top = settled(&fake, MAIN, &["fc_2"]).await;
    assert_eq!(children(&fake), 2);

    let card = cards(&fake).await.remove(0);
    assert!(!answered(&fake.deps, &card).await.unwrap());
    assert!(start(&fake, &mut top, "fc_3", task()).await.is_none());
    assert_eq!(children(&fake), 2);
}

// Prevents: a turn that waits for good on spawns that were let go when the
// harness died, or second sub-agents for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawns_that_were_interrupted_end_and_their_turn_goes_on() {
    let (fake, mut top) = chat(1).await;
    for id in ["fc_1", "fc_2"] {
        hold(&fake, &mut top, id, HOLDER, task()).await;
        top.calls.get_mut(id).unwrap().state = CallState::Dispatched;
    }
    fake.put_turn(&top).await;
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    let turn = settled(&fake, MAIN, &["fc_1", "fc_2"]).await;
    assert_ne!(turn.status, TurnStatus::AwaitingFunctions);
    assert_eq!(told(&fake, MAIN, "interrupted: executed at most once"), 2);
    assert_eq!(children(&fake), 0);
}

// Prevents: a tree that waits behind the card of a call that ended another
// way (denied in approval-gate, say).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_whose_call_ended_holds_up_nobody() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    let first = open(&fake).await.remove(0);
    top.calls.get_mut("fc_2").unwrap().state = CallState::Done;
    fake.put_turn(&top).await;
    heal(&fake.deps, std::slice::from_ref(&top)).await;
    let next = next_card(&fake, &first).await;
    assert!(next.question_id.contains("fc_3"));
    assert_eq!(open(&fake).await.len(), 1);
}

// Prevents: a task given as a message of its own kind, which starts a chat as
// any other, that nobody counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_of_any_role_that_starts_a_chat_counts() {
    let (fake, mut top) = chat(1).await;
    let custom = json!({ "task": { "role": "custom", "custom_type": "note", "timestamp": 1,
        "content": [{ "type": "text", "text": "Review the login form" }] } });
    assert!(
        start(&fake, &mut top, "fc_1", custom.clone())
            .await
            .is_some()
    );
    assert!(start(&fake, &mut top, "fc_2", custom).await.is_none());
    assert_eq!((children(&fake), open(&fake).await.len()), (1, 1));
}

// Prevents: a start on a count nobody knows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_count_that_cannot_be_read_asks_and_says_so() {
    let (fake, mut top) = chat(60).await;
    let timeout = 2_000;
    let garbage = json!({ "started": "yesterday" });
    crate::state::state_set(&fake.deps.iii, SCOPE, MAIN, garbage, timeout)
        .await
        .unwrap();
    assert!(start(&fake, &mut top, "fc_1", task()).await.is_none());
    let card = open(&fake).await.remove(0);
    assert!(card.questions[0].question.starts_with("iii can't tell"));
    choose(&fake, &card, "Start up to 60 more").await;
    settled(&fake, MAIN, &["fc_1"]).await;
    assert!(start(&fake, &mut top, "fc_2", task()).await.is_some());
}

// Prevents: a restart that starts a sub-agent by itself while its card is still
// open, because the count could not be read when the person was asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_opened_while_the_count_was_away_still_decides_after_a_restart() {
    let (fake, mut top) = chat(60).await;
    fake.data.lock().unwrap().unread_counts = 1;
    assert!(start(&fake, &mut top, "fc_1", task()).await.is_none());
    assert_eq!(fake.data.lock().unwrap().unread_counts, 0);
    let card = open(&fake).await.remove(0);
    let records = std::slice::from_ref(&top);
    assert!(in_good_hands(&fake.deps, &top, "fc_1").await.unwrap());
    heal(&fake.deps, records).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!((children(&fake), open(&fake).await.len()), (0, 1));
    choose(&fake, &card, ONLY_THIS).await;
    settled(&fake, MAIN, &["fc_1"]).await;
    assert_eq!((children(&fake), open(&fake).await.len()), (1, 0));
}

// Prevents: 0 read as "none at all".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_neither_counts_nor_asks() {
    let (fake, mut top) = chat(0).await;
    for id in ["fc_1", "fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_some());
    }
    assert!(fake.state(SCOPE, MAIN).is_null() && cards(&fake).await.is_empty());
}

// Prevents: a card left behind by a Stop on the topmost chat, and anything
// that starts after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_at_the_top_takes_a_card_below_along_and_nothing_starts() {
    let (fake, mut top) = chat(1).await;
    let orchestrator = json!({ "task": "Lead", "options": { "orchestrator": true } });
    let child = start(&fake, &mut top, "fc_1", orchestrator).await.unwrap();
    let mut below = turn_of(&fake, &child).await;
    assert!(start(&fake, &mut below, "fc_1", task()).await.is_none());
    assert!(start(&fake, &mut top, "fc_2", task()).await.is_none());
    let card = open(&fake).await.remove(0);
    assert_eq!(card.session_id, child.session_id);

    let request = StopRequest {
        session_id: MAIN.into(),
        ..StopRequest::default()
    };
    assert!(stop::handle(&fake.deps, request).await.unwrap().stopping);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let cards = cards(&fake).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].state, AskState::Withdrawn);
    assert_eq!(children(&fake), 1);
    let count = fake.state(SCOPE, MAIN);
    assert!(count["asking"].is_null() && count["waiting"].is_null());
}

// Prevents: a call that waits for good on a card that was cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_that_is_cleared_is_a_no() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for id in ["fc_2", "fc_3"] {
        assert!(start(&fake, &mut top, id, task()).await.is_none());
    }
    let card = open(&fake).await.remove(0);
    let request = json!({ "session_id": card.session_id, "question_id": card.question_id,
        "by": { "channel": "chat" } });
    let request = serde_json::from_value(request).unwrap();
    ask_store::dismiss(&fake.deps, request).await.unwrap();
    settled(&fake, MAIN, &["fc_2", "fc_3"]).await;
    assert_eq!((children(&fake), open(&fake).await.len()), (1, 0));
}

// Prevents: a call the person allowed in approval-gate asked about there
// again, or taken for one they never saw.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_the_gate_released_stays_allowed_while_it_waits_here() {
    let (fake, mut top) = chat(1).await;
    start(&fake, &mut top, "fc_1", task()).await.unwrap();
    for (n, by) in [
        ("fc_2", Some(crate::hooks::APPROVAL_GATE_ID)),
        ("fc_3", None),
    ] {
        let admitted = admit(&fake.deps, &top, n, &task(), by).await;
        let Ok(Admitted::Held(held)) = admitted else {
            panic!("{n} is not held");
        };
        assert!(holds(held.by));
        assert_eq!(approved_in_gate(held.by), by.is_some());
    }
}

// Prevents: a tree that can start nothing any more because the chat whose
// card was open is deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_chat_that_was_asked_about_holds_up_nobody() {
    let (fake, mut top) = chat(1).await;
    let orchestrator = json!({ "task": "Lead", "options": { "orchestrator": true } });
    let child = start(&fake, &mut top, "fc_1", orchestrator).await.unwrap();
    let mut below = turn_of(&fake, &child).await;
    assert!(start(&fake, &mut below, "fc_1", task()).await.is_none());
    assert!(start(&fake, &mut top, "fc_2", task()).await.is_none());
    let first = open(&fake).await.remove(0);
    fake.data.lock().unwrap().sessions.remove(&child.session_id);
    super::delete(&fake.deps, &child.session_id).await.unwrap();
    let next = next_card(&fake, &first).await;
    assert_eq!(next.session_id, MAIN);
}
