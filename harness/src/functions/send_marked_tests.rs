//! A turn that asks first ([`TurnRecord::at_most`]): what the turns after it
//! are held to, on every path that starts one.
use super::*;
use crate::ask_store::{self, AskState};
use crate::types::turn::{AtMost, Held, TurnRecord};

const ASKS: Option<AtMost> = Some(AtMost::Ask);

async fn now(stack: &Stack) -> TurnRecord {
    crate::state::get_turn(&stack.deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap()
}

async fn put(stack: &Stack, turn: &TurnRecord) {
    crate::state::put_turn(&stack.deps.iii, turn, 1000)
        .await
        .unwrap();
}

/// The session's last turn is over and was held to `at_most`.
async fn ended(stack: &Stack, at_most: Option<AtMost>) -> TurnRecord {
    stack.reset("s", TurnStatus::Completed).await;
    let mut turn = now(stack).await;
    turn.at_most = at_most;
    put(stack, &turn).await;
    turn
}

/// The same, and it ended on the question `q`.
async fn asked(stack: &Stack, at_most: Option<AtMost>, more: Value) -> TurnRecord {
    let mut turn = ended(stack, at_most).await;
    let mut ask = json!({ "about": { "class": "routine" }, "questions": [{ "header": "Builds",
        "question": "How?", "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }] });
    ask.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let ask = serde_json::from_value(ask).unwrap();
    ask_store::accept_of(&stack.deps, &mut turn, "q", &ask)
        .await
        .unwrap();
    put(stack, &turn).await;
    turn
}

/// The one stored card, changed by `change`.
fn change_card(stack: &Stack, change: impl Fn(&mut Value)) {
    let mut data = stack.data.lock().unwrap();
    let cards = data.state.iter_mut();
    let mut cards = cards.filter(|((scope, _), _)| scope == ask_store::SCOPE);
    change(cards.next().expect("a card").1);
}

async fn answer(stack: &Stack, answer: Value) -> ask_store::Entry {
    let mut request = json!({ "session_id": "s", "question_id": "q", "by": { "channel": "chat" } });
    request
        .as_object_mut()
        .unwrap()
        .extend(answer.as_object().unwrap().clone());
    let request = serde_json::from_value(request).unwrap();
    ask_store::answer(&stack.deps, request).await.unwrap()
}

fn tap() -> Value {
    json!({ "answers": [{ "header": "Builds", "choice": "Isolate" }] })
}

/// The turn that started after `before`, once there is one.
async fn next(stack: &Stack, before: &TurnRecord) -> TurnRecord {
    for _ in 0..300 {
        let turn = now(stack).await;
        if turn.turn_id != before.turn_id {
            return turn;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no turn started");
}

/// The card's time runs out.
async fn runs_out(stack: &Stack) {
    stack.deps.ask_timers.cancel("ask-expiry:s/q");
    change_card(stack, |card| card["expires_at"] = json!(1));
    ask_store::recover(&stack.deps).await.unwrap();
}

/// The person writes `text`; the cards it answers are settled.
async fn writes(stack: &Stack, text: &str, key: &str) {
    let sent = send_and_settle(&stack.deps, request("s", text, Some(key), None));
    let (_, settled) = sent.await.unwrap();
    settled.expect("a person's message").await.unwrap();
}

/// Prevents: a rule's turn asking a question that answers itself after a
/// minute, and going on without asking about anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_comes_by_itself_keeps_the_mark() {
    for (on_expiry, state) in [
        (json!({ "answer": "Isolate" }), AskState::Answered),
        (json!("block"), AskState::Expired),
    ] {
        for at_most in [ASKS, None] {
            let stack = Stack::new().await;
            let expiry = json!({ "expires_in_min": 1, "on_expiry": on_expiry });
            let turn = asked(&stack, at_most, expiry).await;
            runs_out(&stack).await;
            assert_eq!(next(&stack, &turn).await.at_most, at_most, "{on_expiry}");
            for _ in 0..300 {
                if ask_store::all(&stack.deps).await.unwrap()[0].state == state {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let card = &ask_store::all(&stack.deps).await.unwrap()[0];
            assert_eq!(card.state, state);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_answer_keeps_the_mark() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let turn = asked(&stack, at_most, json!({})).await;
        answer(&stack, tap()).await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dismissed_question_keeps_the_mark() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let turn = asked(&stack, at_most, json!({})).await;
        answer(&stack, json!({ "dismissed": true })).await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);
    }
}

/// The message that answers the card, and none after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_next_message_answers_the_card_and_keeps_its_mark() {
    let stack = Stack::new().await;
    let turn = asked(&stack, ASKS, json!({})).await;
    // An observer that is no rule woke the conversation in between.
    let fired = AgentMessage::user_text("[notification] fired");
    inject(&stack.deps, "s", fired, Some("e_1"), None, Held::To(None))
        .await
        .unwrap();
    let mut between = next(&stack, &turn).await;
    assert_eq!(between.at_most, None);
    between.status = TurnStatus::Completed;
    put(&stack, &between).await;

    writes(&stack, "Isolate them", "k1").await;
    let mut answered = next(&stack, &between).await;
    assert_eq!(answered.at_most, ASKS);
    let card = &ask_store::all(&stack.deps).await.unwrap()[0];
    assert_eq!(card.state, AskState::Answered);

    answered.status = TurnStatus::Completed;
    put(&stack, &answered).await;
    writes(&stack, "Now publish it", "k2").await;
    assert_eq!(next(&stack, &answered).await.at_most, None);
}

/// A card from before its mark was kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_that_does_not_say_goes_by_the_last_turn() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let turn = asked(&stack, at_most, json!({})).await;
        change_card(&stack, |card| {
            let known = card.as_object_mut().unwrap().remove("asked_under");
            assert!(known.is_some());
        });
        answer(&stack, tap()).await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);
    }
}

/// The person's own question from before the rule fired is not the rule's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_is_held_to_its_own_turn_not_to_the_last_one() {
    let stack = Stack::new().await;
    let mut turn = asked(&stack, None, json!({})).await;
    turn.at_most = ASKS;
    put(&stack, &turn).await;
    answer(&stack, tap()).await;
    assert_eq!(next(&stack, &turn).await.at_most, None);
}

/// Prevents: a way to start a turn that nobody thought of here allowing more
/// than the turn it follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_whose_start_says_nothing_is_held_to_the_one_before() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let turn = ended(&stack, at_most).await;
        // A program's send.
        handle(&stack.deps, request("s", "go on", None, None))
            .await
            .unwrap();
        assert_eq!(next(&stack, &turn).await.at_most, at_most);

        let turn = ended(&stack, at_most).await;
        let message = AgentMessage::user_text("[notification] something new");
        inject(&stack.deps, "s", message, None, None, Held::default())
            .await
            .unwrap();
        assert_eq!(next(&stack, &turn).await.at_most, at_most);

        // "Try again" and the turn after a drained queue start here.
        let turn = ended(&stack, at_most).await;
        let cfg = stack.deps.cfg().await;
        let (options, lineage) = (turn.options.clone(), TurnLineage::continuing(&turn));
        let opening = Opening::default();
        seed_new(
            &stack.deps,
            &cfg,
            "s",
            options,
            Some(&turn),
            opening,
            &lineage,
        )
        .await
        .unwrap();
        assert_eq!(next(&stack, &turn).await.at_most, at_most);

        // The person's own message is theirs.
        ended(&stack, at_most).await;
        let turn = now(&stack).await;
        writes(&stack, "publish it", "k").await;
        assert_eq!(next(&stack, &turn).await.at_most, None);
    }
}

/// Prevents: the news that a rule ran out starting a turn at night that asks
/// about nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_news_of_a_rule_is_held_as_the_rule_is() {
    use crate::bindings::{Binding, expiry, gc};
    let binding = |more: Value| -> Binding {
        let mut binding = json!({ "id": "sub_1", "owner": { "session_id": "s" }, "created_at": 0,
            "target": { "function_id": "harness::send" } });
        binding
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(binding).unwrap()
    };
    let rule = json!({ "dedup_key": { "rule": { "text": "whenever it fails, look why" } } });
    for (binding, at_most) in [(binding(rule), ASKS), (binding(json!({})), None)] {
        let stack = Stack::new().await;
        let turn = ended(&stack, None).await;
        expiry::notify_observer_lost(&stack.deps, &binding, expiry::ObserverLost::Expired).await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);

        let turn = ended(&stack, None).await;
        gc::retire_binding(&stack.deps, &binding, gc::Retirement::ProviderSource).await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);
    }
}

/// Prevents: a program's message that waited during such a turn standing in the
/// queue as if nothing held it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waits_says_what_it_is_held_to() {
    for (at_most, person, waits_as) in
        [(ASKS, false, ASKS), (ASKS, true, None), (None, false, None)]
    {
        let stack = Stack::new().await;
        let mut turn = ended(&stack, at_most).await;
        turn.status = TurnStatus::Running;
        put(&stack, &turn).await;
        let sent = request("s", "go on", person.then_some("k"), None);
        handle_call(&stack.deps, sent).await.unwrap();
        let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000)
            .await
            .unwrap();
        let held: Vec<_> = rows.iter().map(|row| row.at_most).collect();
        assert_eq!(held, [waits_as], "a person's: {person}");
    }
}

/// The last turn of the session `id`, held to `at_most`.
async fn ended_in(stack: &Stack, id: &str, at_most: Option<AtMost>) -> TurnRecord {
    stack.reset(id, TurnStatus::Completed).await;
    let turn = crate::state::get_turn(&stack.deps.iii, id, 1000).await;
    let mut turn = turn.unwrap().unwrap();
    turn.at_most = at_most;
    put(stack, &turn).await;
    turn
}

/// `harness::send` to `s` as the harness makes it for an agent of `sender`.
async fn sends(stack: &Stack, sender: &str) -> Result<SendResponse, HarnessError> {
    let mut ctx = invocation_from("harness");
    ctx.metadata = Some(crate::clients::engine::session_stamp(sender));
    let sent = handle_call(&stack.deps, request("s", "publish it", None, None));
    iii_sdk::scope(ctx, sent).await
}

/// Prevents: a rule's turn having another session do unasked what it would
/// have to ask about itself, and a message that makes a session ask less.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_another_session_takes_the_mark_along() {
    for (sender, before, held) in [
        (ASKS, None, ASKS),
        (ASKS, ASKS, ASKS),
        (None, ASKS, ASKS),
        (None, None, None),
    ] {
        let stack = Stack::new().await;
        ended_in(&stack, "agent", sender).await;
        let turn = ended(&stack, before).await;
        sends(&stack, "agent").await.unwrap();
        assert_eq!(
            next(&stack, &turn).await.at_most,
            held,
            "{sender:?} {before:?}"
        );

        // Into a turn that runs, too.
        let mut turn = ended(&stack, before).await;
        turn.status = TurnStatus::Running;
        put(&stack, &turn).await;
        sends(&stack, "agent").await.unwrap();
        let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000);
        let rows = rows.await.unwrap();
        assert_eq!(rows.last().unwrap().at_most, held, "{sender:?} {before:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_sent_when_the_sending_turn_cannot_be_read() {
    let stack = Stack::new().await;
    let turn = ended(&stack, None).await;
    ended_in(&stack, "agent", ASKS).await;
    let unreadable = "agent".to_string();
    stack.data.lock().unwrap().fail_turn_gets.insert(unreadable);
    assert!(sends(&stack, "agent").await.is_err());
    assert_eq!(now(&stack).await.turn_id, turn.turn_id);
}

/// Prevents: an answer given in the moment between the card and the record of
/// the turn that asks, starting a turn that asks about nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_before_the_turn_says_that_it_asked_keeps_the_mark() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let mut turn = asked(&stack, at_most, json!({})).await;
        turn.asked_marked = false;
        put(&stack, &turn).await;
        writes(&stack, "Isolate", "k").await;
        assert_eq!(next(&stack, &turn).await.at_most, at_most);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_from_before_the_card_answers_nothing() {
    let stack = Stack::new().await;
    asked(&stack, ASKS, json!({})).await;
    let card = &ask_store::all(&stack.deps).await.unwrap()[0];
    let before = card.asked_at - 1;
    let mark = ask_store::mark_of_open(&stack.deps, "s", before).await;
    assert_eq!(mark.unwrap(), None);
    let mark = ask_store::mark_of_open(&stack.deps, "s", card.asked_at).await;
    assert_eq!(mark.unwrap(), ASKS);
    let settled = ask_store::settle_by_message(&stack.deps, "s", before, "Isolate").await;
    assert_eq!(settled.unwrap().len(), 0);
    assert!(ask_store::all(&stack.deps).await.unwrap()[0].is_open());
}

/// Prevents: a rule's event that waited in the queue losing its mark, when the
/// harness dies after it took the event from there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mark_is_stored_before_the_message_leaves_the_queue() {
    let waiting = || async {
        let stack = Stack::new().await;
        let mut turn = ended(&stack, None).await;
        turn.status = TurnStatus::Running;
        put(&stack, &turn).await;
        let fired = AgentMessage::user_text("[notification] it failed");
        inject(&stack.deps, "s", fired, Some("e_1"), None, Held::To(ASKS))
            .await
            .unwrap();
        stack
    };
    let stack = waiting().await;
    let from = stack.data.lock().unwrap().calls.len();
    let session = stack.deps.session().await;
    crate::turn_loop::drain_queued(&stack.deps, &session, "s")
        .await
        .unwrap();
    let calls = stack.data.lock().unwrap().calls[from..].to_vec();
    let at = |what: &dyn Fn(&(String, Value)) -> bool| calls.iter().position(what).unwrap();
    let marked = at(&|(id, p)| id == "state::set" && p["value"]["at_most"] == "ask");
    let gone = at(&|(id, p)| id == "state::delete" && p["scope"] == crate::state::QUEUE_SCOPE);
    assert!(marked < gone, "{marked} {gone}");
    assert_eq!(now(&stack).await.at_most, ASKS);

    // Not stored: the message stays where it is.
    let stack = waiting().await;
    stack.data.lock().unwrap().fail_turn_gets.insert("s".into());
    let session = stack.deps.session().await;
    let drained = crate::turn_loop::drain_queued(&stack.deps, &session, "s").await;
    assert!(drained.is_err());
    let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000).await;
    assert_eq!(rows.unwrap().len(), 1);
}

/// Prevents: a harness that dies right after it took a rule's notification in,
/// and then runs the turn's next call without asking.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_the_turn_still_asks_before_a_call() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let mut turn = ended(&stack, None).await;
        turn.status = TurnStatus::Running;
        turn.options.functions = Some(serde_json::from_value(json!({ "allow": ["*"] })).unwrap());
        put(&stack, &turn).await;
        let fired = AgentMessage::user_text("[notification] it failed");
        inject(
            &stack.deps,
            "s",
            fired,
            Some("e_1"),
            None,
            Held::To(at_most),
        )
        .await
        .unwrap();
        let session = stack.deps.session().await;
        crate::turn_loop::drain_queued(&stack.deps, &session, "s")
            .await
            .unwrap();
        // All another harness finds is what was stored.
        let stored = stack.data.lock().unwrap().state.clone();
        drop(stack);
        let started_again = Stack::new().await;
        started_again.data.lock().unwrap().state = stored;
        let turn = now(&started_again).await;
        let call = json!({ "command": "rm notes.md" });
        let deps = &started_again.deps;
        let judged = crate::limits::pre_call(
            deps,
            &turn,
            1,
            "fc_1",
            "shell::exec",
            "default",
            &call,
            None,
            true,
        )
        .await;
        use crate::hooks::runner::PreCallOutcome::{Continue, Hold};
        let runs = matches!(&judged, Continue { .. });
        // It waits for the person's card.
        let asks = matches!(&judged, Hold { held_by, .. } if held_by == crate::limits::HOLDER);
        assert_eq!((runs, asks), (at_most.is_none(), at_most.is_some()));
    }
}

/// Prevents: a private form of a turn that asks first, whose answer starts one that
/// doesn't, because the person wrote something else in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_answer_of_a_form_is_held_to_the_turn_that_opened_it() {
    for at_most in [ASKS, None] {
        let stack = Stack::new().await;
        let mut turn = ended(&stack, at_most).await;
        let ask = serde_json::from_value(json!({ "about": { "class": "routine" },
            "questions": [{ "header": "Key", "question": "The key?",
                "options": [{ "label": "Save" }, { "label": "Not now" }] }] }));
        let (card, worker) = (Default::default(), Some("secrets".to_string()));
        ask_store::accept_card_of(&stack.deps, &mut turn, "f", &ask.unwrap(), &card, worker)
            .await
            .unwrap();
        assert_eq!(turn.asked_marked, at_most.is_some());
        // The person wrote something else: the chat's last turn is theirs now.
        ended(&stack, None).await;
        let held = ask_store::held_to(&stack.deps, "s", "f").await.unwrap();
        assert_eq!(held, Held::To(at_most));
        // A card nobody knows leaves it as it was.
        let none = ask_store::held_to(&stack.deps, "s", "none").await.unwrap();
        assert_eq!(none, Held::AsTheTurnBefore);
    }
}
