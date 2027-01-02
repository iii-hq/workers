//! Limits over the side chat's fake engine: no live engine, no model.

use std::time::Duration;

use super::*;
use crate::ask_store::{self, AskState};
use crate::functions::send::{self, DeliveryChannel};
use crate::side_chat::tests::{Again, Fake, MAIN, code, main_record};
use crate::types::message::AgentMessage;
use crate::types::turn::{
    AtMost, CallCheckpoint, CallState, FunctionPolicy, TurnOptions, TurnRecord, TurnStatus,
};

const LOOK: &str = "home::look";
const POST: &str = "slack::chat::post";
const SHELL: &str = "shell::exec";

fn policy() -> FunctionPolicy {
    serde_json::from_value(json!({
        "allow": ["home::*"],
        "ask": ["*"],
        "ask_each": [SHELL],
        "deny": ["home::import", "approval::*"],
    }))
    .unwrap()
}

/// Every client sends this with every message.
fn from_chats() -> Value {
    json!({ "allow": ["*"], "deny": [] })
}

/// The fake's conversation, with a turn that runs under [`policy`].
async fn limited() -> (Fake, TurnRecord) {
    limited_in(Fake::with_conversation().await).await
}

async fn limited_in(fake: Fake) -> (Fake, TurnRecord) {
    let mut record = main_record();
    record.turn_id = "t_1".into();
    record.status = TurnStatus::Running;
    record.options.functions = Some(policy());
    record.options.budget_root_session_id = None;
    record.options.max_total_tokens = None;
    fake.put_turn(&record).await;
    (fake, record)
}

async fn called(deps: &Deps, record: &TurnRecord, function: &str, args: Value) -> PreCallOutcome {
    called_in(deps, record, function, "default", args, true).await
}

async fn called_in(
    deps: &Deps,
    record: &TurnRecord,
    function: &str,
    namespace: &str,
    args: Value,
    may_hold: bool,
) -> PreCallOutcome {
    pre_call(
        deps, record, 1, "fc_1", function, namespace, &args, None, may_hold,
    )
    .await
}

fn runs(outcome: &PreCallOutcome) -> bool {
    matches!(outcome, PreCallOutcome::Continue { .. })
}

fn held(outcome: &PreCallOutcome) -> bool {
    matches!(outcome, PreCallOutcome::Hold { held_by, .. } if held_by == HOLDER)
}

fn denied(outcome: &PreCallOutcome) -> bool {
    matches!(outcome, PreCallOutcome::Deny(_))
}

/// The held call as the turn loop stores it after a hold.
async fn park(fake: &Fake, record: &mut TurnRecord, function: &str, by: &str, args: Value) {
    let call: CallCheckpoint = serde_json::from_value(json!({ "state": CallState::Pending,
        "function_id": function, "held_by": by, "held_arguments": args }))
    .unwrap();
    record.calls.insert("fc_1".into(), call);
    record.status = TurnStatus::AwaitingFunctions;
    fake.put_turn(record).await;
}

/// The call is held and its card is there.
async fn asked(fake: &Fake, record: &mut TurnRecord, function: &str) -> ask_store::Entry {
    let outcome = called(&fake.deps, record, function, json!({ "text": "hi" })).await;
    assert!(held(&outcome), "{function}: {outcome:?}");
    park(fake, record, function, HOLDER, json!({ "text": "hi" })).await;
    card(fake, record).await
}

async fn card(fake: &Fake, record: &TurnRecord) -> ask_store::Entry {
    let cards = ask_store::all(&fake.deps).await.unwrap();
    let mut open = cards
        .into_iter()
        .filter(|card| card.session_id == record.session_id && card.is_open());
    let card = open.next().expect("a card");
    assert!(open.next().is_none(), "one card for one call");
    card
}

async fn choose(
    deps: &Deps,
    card: &ask_store::Entry,
    choice: &str,
) -> Result<ask_store::Entry, HarnessError> {
    let request = json!({ "session_id": card.session_id, "question_id": card.question_id,
        "answers": [{ "header": "Permission", "choice": choice }], "by": { "channel": "chat" } });
    ask_store::answer(deps, serde_json::from_value(request).unwrap()).await
}

/// Until `done` holds, for what an answer sets going in the background.
async fn eventually(mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

/// The call is over, one way or the other.
async fn over(fake: &Fake) {
    eventually(async || {
        let turn = fake.turn(MAIN).await.unwrap();
        turn.calls["fc_1"].state == CallState::Done
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_policy_runs_runs_and_the_rest_waits_for_the_person() {
    let (fake, mut turn) = limited().await;
    assert!(runs(&called(&fake.deps, &turn, LOOK, json!({})).await));
    assert!(denied(
        &called(&fake.deps, &turn, "home::import", json!({})).await
    ));
    assert!(ask_store::all(&fake.deps).await.unwrap().is_empty());

    let card = asked(&fake, &mut turn, POST).await;
    let permission = card.card.permission.clone().unwrap();
    assert_eq!(permission["plain"], "Call slack::chat::post");
    assert_eq!(
        permission["details"]["input"],
        json!({ "text": "hi" }).to_string()
    );
    assert_eq!(permission["always"], "session_only");
    let labels: Vec<_> = card.questions[0].options.iter().map(|o| &o.label).collect();
    assert_eq!(labels, ["Allow once", ALLOW_HERE, "Deny"]);
    assert_eq!(fake.deps.needs_you.list(&Default::default()).items.len(), 1);
    assert!(fake.calls_to(POST).is_empty(), "it waits");

    choose(&fake.deps, &card, "Allow once").await.unwrap();
    over(&fake).await;
    assert_eq!(fake.calls_to(POST), [json!({ "text": "hi" })]);
    // Once is once.
    turn.turn_id = "t_2".into();
    asked(&fake, &mut turn, POST).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_runs_nothing_and_tells_the_agent_so() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, POST).await;
    choose(&fake.deps, &card, "Deny").await.unwrap();
    over(&fake).await;
    assert!(fake.calls_to(POST).is_empty());
    let told = fake.calls_to("session::append").pop().unwrap().to_string();
    assert!(told.contains("denied_by_person"), "{told}");
    assert!(always(&fake.deps, MAIN).await.unwrap().is_empty());
}

// Prevents: a yes for one function here standing for another, for the same one
// on another machine, or in another conversation, a sub-agent's too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_here_is_one_function_in_one_place_and_one_conversation() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, POST).await;
    choose(&fake.deps, &card, ALLOW_HERE).await.unwrap();
    over(&fake).await;
    assert_eq!(fake.calls_to(POST).len(), 1);
    assert_eq!(always(&fake.deps, MAIN).await.unwrap(), [POST]);

    let deps = &fake.deps;
    turn.turn_id = "t_2".into();
    assert!(runs(&called(deps, &turn, POST, json!({})).await));
    // Also where nobody could be asked: they were.
    assert!(runs(
        &called_in(deps, &turn, POST, "default", json!({}), false).await
    ));
    for (function, namespace) in [("slack::chat::update", "default"), (POST, "laptop")] {
        let other = called_in(deps, &turn, function, namespace, json!({}), false).await;
        assert!(denied(&other), "{function} in {namespace}: {other:?}");
    }
    let mut child = turn.clone();
    child.session_id = "s_child".into();
    assert!(denied(
        &called_in(deps, &child, POST, "default", json!({}), false).await
    ));

    // What came to ask every time, or to be denied, does.
    let functions = turn.options.functions.as_mut().unwrap();
    functions.ask_each.push(POST.into());
    assert!(denied(
        &called_in(deps, &turn, POST, "default", json!({}), false).await
    ));
    let functions = turn.options.functions.as_mut().unwrap();
    functions.ask_each.clear();
    functions.deny.push(POST.into());
    assert!(denied(&called(deps, &turn, POST, json!({})).await));
    turn.options.functions = Some(policy());

    // Forgotten, or lost: the person is asked again.
    forget(deps, MAIN).await.unwrap();
    assert!(held(&called(deps, &turn, POST, json!({})).await));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_asks_every_time_offers_no_always() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, SHELL).await;
    let labels: Vec<_> = card.questions[0].options.iter().map(|o| &o.label).collect();
    assert_eq!(labels, ["Allow once", "Deny"]);
    let permission = card.card.permission.clone().unwrap();
    assert_eq!(permission["always"], "none");
    assert_eq!(permission["risk"]["level"], "high");
    // Nor is one taken that a client makes up, or that was kept before.
    let refused = choose(&fake.deps, &card, ALLOW_HERE).await;
    assert!(refused.is_err(), "{refused:?}");
    keep_always(&fake.deps, MAIN, SHELL).await.unwrap();
    turn.turn_id = "t_2".into();
    assert!(held(&called(&fake.deps, &turn, SHELL, json!({})).await));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_always_at_once_both_stay() {
    let (fake, _) = limited().await;
    let mut all = tokio::task::JoinSet::new();
    for n in 0..20 {
        let deps = fake.deps.clone();
        all.spawn(async move { keep_always(&deps, MAIN, &format!("a::f{n}")).await.unwrap() });
    }
    all.join_all().await;
    assert_eq!(always(&fake.deps, MAIN).await.unwrap().len(), 20);
}

// Prevents: a yes that outlives the policy it was given under.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_denied_by_the_time_of_the_yes_does_not_run() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, POST).await;
    let functions = turn.options.functions.as_mut().unwrap();
    functions.deny.push("slack::*".into());
    fake.put_turn(&turn).await;
    choose(&fake.deps, &card, ALLOW_HERE).await.unwrap();
    over(&fake).await;
    assert!(fake.calls_to(POST).is_empty());
}

// Prevents: the person asked twice for one call, and another worker's release
// taken for the person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_on_the_gates_card_is_enough_and_another_hooks_release_is_none() {
    let (fake, turn) = limited().await;
    let released = async |by: &str, function: &str| {
        let args = json!({});
        release(
            &fake.deps, &turn, by, "fc_1", function, "default", args, None,
        )
        .await
    };
    for function in [POST, SHELL] {
        assert!(runs(
            &released(crate::hooks::APPROVAL_GATE_ID, function).await
        ));
        assert!(runs(&released(HOLDER, function).await));
        assert!(held(&released("test::hook", function).await), "{function}");
    }
    for by in [crate::hooks::APPROVAL_GATE_ID, HOLDER, "test::hook"] {
        assert!(denied(&released(by, "home::import").await), "{by}");
        assert!(runs(&released(by, LOOK).await), "{by}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_restarted_takes_the_answer_and_only_one() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, POST).await;
    // The step that ran again shows the same card.
    assert!(held(
        &called(&fake.deps, &turn, POST, json!({ "text": "hi" })).await
    ));
    let again = self::card(&fake, &turn).await;
    assert_eq!(again.question_id, card.question_id);

    let before = fake.deps.clone();
    let restarted = Deps::new(
        before.iii,
        before.config,
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        before.events,
        before.hooks,
    );
    // Two devices at once.
    let (one, other) = tokio::join!(
        choose(&restarted, &card, "Allow once"),
        choose(&restarted, &card, ALLOW_HERE),
    );
    assert_eq!([&one, &other].iter().filter(|a| a.is_ok()).count(), 1);
    over(&fake).await;
    assert_eq!(fake.calls_to(POST).len(), 1);
    // A third one, later: nothing waits for it.
    assert!(choose(&restarted, &card, "Allow once").await.is_err());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.calls_to(POST).len(), 1);
}

// The limits' card settles only the call it holds. After the person's yes the
// call runs and a hook holds its result: it does not run again when the yes
// comes a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_of_the_limits_settles_only_the_call_it_holds() {
    let gate = crate::hooks::APPROVAL_GATE_ID;
    for again in Again::ALL {
        let fake = Fake::with_a_gate_at(crate::hooks::ON_POST_CALL_FN).await;
        let (fake, mut turn) = limited_in(fake).await;
        let card = asked(&fake, &mut turn, POST).await;
        let (call, card) = fake.allowed_twice(&card, again).await;
        assert_eq!(call.state, CallState::Pending, "{again:?}");
        assert_eq!(call.held_by.as_deref(), Some(gate), "{again:?}");
        assert_eq!(fake.calls_to(POST).len(), 1, "{again:?}");
        // The person's yes did arrive.
        assert_eq!(card.outcome, Some(ask_store::Outcome::Answered));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ends_takes_its_card_with_it_and_a_deleted_session_its_always() {
    let (fake, mut turn) = limited().await;
    let card = asked(&fake, &mut turn, POST).await;
    withdraw_cards(&fake.deps, &turn).await;
    let cards = ask_store::all(&fake.deps).await.unwrap();
    assert_eq!(cards[0].question_id, card.question_id);
    assert_eq!(cards[0].state, AskState::Withdrawn);
    keep_always(&fake.deps, MAIN, POST).await.unwrap();
    let event = json!({ "session_id": MAIN, "deleted_at": 5 });
    let deleted = serde_json::from_value(event).unwrap();
    crate::functions::on_session_deleted::handle(&fake.deps, deleted)
        .await
        .unwrap();
    assert!(fake.state(SCOPE, MAIN).is_null());
}

// ── ways around it ──

async fn functions_of(fake: &Fake) -> FunctionPolicy {
    let turn = fake.turn(MAIN).await.unwrap();
    turn.options.functions.unwrap()
}

// Prevents: opening the conversation in Chats, whose every message brings
// `allow: ["*"]`, undoing what the person set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_that_does_not_ask_never_replaces_one_that_does() {
    for status in [
        TurnStatus::Completed,
        TurnStatus::Failed,
        TurnStatus::Cancelled,
        TurnStatus::Running,
        TurnStatus::AwaitingFunctions,
    ] {
        for functions in [
            from_chats(),
            json!({ "allow": [], "deny": [] }),
            Value::Null,
        ] {
            let (fake, mut turn) = limited().await;
            turn.status = status;
            fake.put_turn(&turn).await;
            let options = json!({ "functions": functions });
            let request = json!({ "message": "Go on.", "options": options });
            fake.send(MAIN, request).await.unwrap();
            assert_eq!(functions_of(&fake).await, policy(), "{status:?} {options}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_that_asks_holds_from_the_message_that_brings_it_on() {
    let mut narrower = policy();
    narrower.allow.clear();
    for status in [
        TurnStatus::Completed,
        TurnStatus::Running,
        TurnStatus::AwaitingFunctions,
    ] {
        let (fake, mut turn) = limited().await;
        turn.status = status;
        fake.put_turn(&turn).await;
        let options = json!({ "functions": narrower });
        let request = json!({ "message": "Go on.", "options": options });
        fake.send(MAIN, request).await.unwrap();
        assert_eq!(functions_of(&fake).await, narrower, "{status:?}");
    }
    // And one that asks nothing any more is still the conversation's own.
    let (fake, _) = limited().await;
    let strict = json!({ "allow": ["home::look"], "ask": [] });
    let request = json!({ "message": "Go on.", "options": { "functions": strict } });
    fake.send(MAIN, request).await.unwrap();
    let request = json!({ "message": "Now.", "options": { "functions": from_chats() } });
    fake.send(MAIN, request).await.unwrap();
    assert_eq!(functions_of(&fake).await.allow, ["home::look"]);
}

// Prevents: a call that started before the person tightened what the
// conversation may do, giving it back what it had with every sentence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_older_than_the_conversations_does_not_come_back() {
    let at = |rev: Option<u64>, allow: &[&str]| {
        let allow = allow.iter().map(ToString::to_string).collect();
        FunctionPolicy {
            allow,
            rev,
            ..policy()
        }
    };
    let wide = &["home::*", "slack::*"];
    let tight = at(Some(7), &["home::look"]);
    for status in [
        TurnStatus::Completed,
        TurnStatus::Running,
        TurnStatus::AwaitingFunctions,
    ] {
        for (sent, holds) in [
            (at(Some(6), wide), false),
            (at(Some(7), wide), true),
            (at(Some(8), wide), true),
            // Of a client that doesn't know that there are numbers.
            (at(None, wide), false),
        ] {
            let (fake, mut turn) = limited().await;
            turn.status = status;
            turn.options.functions = Some(tight.clone());
            fake.put_turn(&turn).await;
            let request = json!({ "message": "Post it.", "options": { "functions": sent } });
            fake.send(MAIN, request).await.unwrap();
            let expected = if holds { &sent } else { &tight };
            assert_eq!(&functions_of(&fake).await, expected, "{status:?}");
        }
    }
    // One without a number is replaced by any that asks.
    for rev in [None, Some(1)] {
        assert!(at(rev, wide).replaces(&at(None, &[])));
    }
    // Nor does a number make up for not asking.
    let chats = FunctionPolicy {
        rev: Some(9),
        ..serde_json::from_value(from_chats()).unwrap()
    };
    assert!(!chats.replaces(&tight));
}

// Prevents: an agent that writes itself a policy which asks nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_never_sets_what_the_person_is_asked() {
    let (fake, _) = limited().await;
    for functions in [
        json!({ "allow": ["*"], "ask": [] }),
        json!({ "allow": ["*"], "ask_each": ["a::b"] }),
    ] {
        for to in [MAIN, "s_other"] {
            let request = json!({ "session_id": to, "message": "Go on.",
                "options": { "functions": functions } });
            let request = serde_json::from_value(request).unwrap();
            let sent = send::handle_from_invoke(&fake.deps, request, MAIN, false, None).await;
            let error = sent.expect_err("refused");
            assert_eq!(code(&error).as_deref(), Some("limits_not_yours"));
        }
    }
    assert_eq!(functions_of(&fake).await, policy());
}

/// An observer's notification, a child's report and a drained queue each start
/// a turn on options of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_nobody_sent_keeps_the_limits() {
    for channel in [
        DeliveryChannel::Notification,
        DeliveryChannel::InvokedAgent,
        DeliveryChannel::Direct,
    ] {
        let (fake, mut turn) = limited().await;
        turn.status = TurnStatus::Completed;
        fake.put_turn(&turn).await;
        let mut options = turn.options.clone();
        options.functions = serde_json::from_value(from_chats()).unwrap();
        let message = AgentMessage::user_text("[notification] it fired");
        let cfg = fake.deps.cfg().await;
        let (started, _) = send::deliver(
            &fake.deps,
            cfg.as_ref(),
            MAIN,
            options,
            send::Delivery {
                channel,
                continuation_entry_id: None,
                message: &message,
                entry_id: Some("e_fired"),
                origin: None,
                sender: None,
                lineage: &send::TurnLineage::default(),
                caller_holds_session_lock: false,
                skills_explicit: false,
                inherits_prompt: true,
                budget_ledger: None,
                written_at: None,
                voice: None,
                keyed: false,
                held: crate::types::turn::Held::default(),
            },
        )
        .await
        .unwrap();
        assert_ne!(started.turn_id, turn.turn_id);
        assert_eq!(functions_of(&fake).await, policy(), "{channel:?}");
    }
}

/// `harness::function::call`: another worker calls for the conversation, with
/// nobody to show a card to.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_made_for_the_conversation_from_outside_asks_nobody_and_runs_nothing() {
    use crate::functions::function_call::{FunctionCallResponse, handle};
    let (fake, _) = limited().await;
    let call = async |function: &str| {
        let request = json!({ "session_id": MAIN, "turn_id": "t_1",
            "call": { "id": "fc_9", "function_id": function, "arguments": {} } });
        let request = serde_json::from_value(request).unwrap();
        match handle(&fake.deps, request).await.unwrap() {
            FunctionCallResponse::Result(result) => serde_json::to_value(result).unwrap(),
            FunctionCallResponse::Pending(_) => panic!("{function} waits for nobody"),
        }
    };
    for function in [POST, SHELL, "home::import"] {
        let answer = call(function).await;
        assert_eq!(answer["is_error"], true, "{function}: {answer}");
        assert!(fake.calls_to(function).is_empty(), "{function}");
    }
    call(LOOK).await;
    assert_eq!(fake.calls_to(LOOK).len(), 1);
    assert!(ask_store::all(&fake.deps).await.unwrap().is_empty());
}

#[test]
fn only_a_policy_that_asks_stays() {
    let mut options: TurnOptions = main_record().options;
    let chats: FunctionPolicy = serde_json::from_value(from_chats()).unwrap();
    options.functions = Some(chats.clone());
    options.keep_asking_as(Some(&chats));
    options.keep_asking_as(None);
    assert_eq!(options.functions, Some(chats));
    options.keep_asking_as(Some(&policy()));
    assert_eq!(options.functions, Some(policy()));
    options.functions = None;
    options.keep_asking_as(Some(&policy()));
    assert_eq!(options.functions, Some(policy()));
}

#[test]
fn a_function_the_policy_asks_about_is_stored_as_it_was_sent() {
    let sent = json!({ "allow": ["home::*"], "ask": [], "deny": [], "expose": "agent_call" });
    let stored: FunctionPolicy = serde_json::from_value(sent.clone()).unwrap();
    assert!(stored.asks());
    assert_eq!(serde_json::to_value(&stored).unwrap(), sent);
    // One without them keeps its shape, for older readers.
    let plain: FunctionPolicy = serde_json::from_value(from_chats()).unwrap();
    let plain = serde_json::to_value(plain).unwrap();
    assert!(plain.get("ask").is_none() && plain.get("ask_each").is_none());
}

/// An observer set up while the conversation ran everything calls on, with
/// nobody there, under the policy it has by then.
#[test]
fn an_observer_calls_only_what_runs_by_itself_by_now() {
    let chats: FunctionPolicy = serde_json::from_value(from_chats()).unwrap();
    assert!(
        still_runs(None, POST, &Value::Null).is_ok()
            && still_runs(Some(&chats), POST, &Value::Null).is_ok()
    );
    let limits = policy();
    assert!(still_runs(Some(&limits), LOOK, &Value::Null).is_ok());
    for function in [POST, SHELL, "home::import"] {
        let answer = still_runs(Some(&limits), function, &Value::Null);
        assert!(answer.is_err(), "{function}");
    }
    let all: FunctionPolicy = serde_json::from_value(json!({ "allow": ["*"], "ask": [] })).unwrap();
    let own = json!({ "scope": "harness_turn", "key": MAIN });
    assert!(still_runs(Some(&all), "state::set", &own).is_err());
    let notes = json!({ "scope": "notes", "key": "harness_turn" });
    assert!(still_runs(Some(&all), "state::set", &notes).is_ok());
    let write = pipe(&[step("state::set", own)]);
    assert!(still_runs(Some(&all), "fp::pipe", &write).is_err());
    let shown = pipe(&[step(LOOK, json!({})), step(POST, json!({}))]);
    let error = still_runs(Some(&with_pipes()), "fp::pipe", &shown).unwrap_err();
    assert!(error.contains(POST), "{error}");
}

// Prevents: a payload that ends the harness, or keeps it busy.
#[test]
fn calls_inside_calls_are_not_followed_to_the_last() {
    let all: FunctionPolicy = serde_json::from_value(json!({ "allow": ["*"], "ask": [] })).unwrap();
    let mut nested = pipe(&[step(LOOK, json!({}))]);
    assert!(still_runs(Some(&all), "fp::pipe", &nested).is_ok());
    for _ in 0..100 {
        nested = pipe(&[step("fp::pipe", nested)]);
    }
    assert!(still_runs(Some(&all), "fp::pipe", &nested).is_err());
    let small = std::thread::Builder::new().stack_size(2 << 20);
    let read = move || {
        for depth in [3_000, 100_000] {
            let steps = r#"{"through":["#.repeat(depth);
            let args = ["call", "fp::pipe", "--json", &steps];
            let command = json!({ "command": "iii", "args": args });
            assert!(still_runs(Some(&all), SHELL, &command).is_err());
        }
    };
    small.spawn(read).unwrap().join().unwrap();
}

// Prevents: a moment without the state taking what an ordinary conversation
// observes, or letting what one with limits observes go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_that_cannot_be_read_holds_only_a_conversation_with_limits() {
    let (fake, _) = limited().await;
    let binding = |capability: Value| -> Binding {
        serde_json::from_value(json!({
            "id": "b_1", "created_at": 0, "capability": capability,
            "owner": { "session_id": MAIN }, "target": { "function_id": LOOK },
            "conditions": [{ "function_id": LOOK }],
        }))
        .unwrap()
    };
    let limited = binding(json!(policy()));
    let ordinary = binding(from_chats());
    let away = |reads: usize| fake.data.lock().unwrap().unread_turns = reads;
    // It answers in the end: the limits hold, whatever the binding remembers.
    away(2);
    let now = by_now(&fake.deps, &ordinary).await.unwrap();
    assert_eq!(now, Some(policy()));
    away(usize::MAX);
    assert!(by_now(&fake.deps, &limited).await.is_err());
    assert_eq!(by_now(&fake.deps, &ordinary).await, Ok(None));
    let deliver = async |binding: &Binding| {
        let done = crate::conditions::evaluate(&fake.deps, binding, json!({})).await;
        done.unwrap_err().gate
    };
    assert_eq!(deliver(&limited).await, "condition-policy");
    // Past the limits: the stand-in's condition answers nothing.
    assert_ne!(deliver(&ordinary).await, "condition-policy");
}

// Prevents: an agent that may write state writing itself another policy, or
// another mode for approval-gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_agent_writes_what_holds_it() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = serde_json::from_value(json!({ "allow": ["*"], "ask": [] })).unwrap();
    for scope in [
        "harness_turn",
        "harness_limits",
        "approval_settings",
        "workflow_run",
        "workflow_def",
        "workflow_node_result",
        "workflow_session_index",
        "workflow_idem",
    ] {
        let args = json!({ "scope": scope, "key": MAIN, "value": {} });
        for function in ["state::set", "state::update", "state::compare-and-set"] {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            assert!(denied(&outcome), "{function} {scope}");
        }
        for function in ["state::get", "state::watchers"] {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            assert!(runs(&outcome), "{function} {scope}");
        }
    }
    // The kits write in `wf-…` and `dw-…`.
    for scope in ["notes", "workflow_notes", "wf-r1", "dw-r1"] {
        let notes = json!({ "scope": scope, "key": "harness_turn", "value": {} });
        let outcome = called(&fake.deps, &turn, "state::set", notes).await;
        assert!(runs(&outcome), "{scope}");
    }
}

/// The ide's test of the same rule has the same table.
#[test]
fn a_permission_entry_is_known_by_its_name() {
    for id in [
        "approval-gate",
        "harness",
        "harness-chat",
        "default-approval-gate",
        "default-harness",
        "my-app-harness-chat",
        "default-harness-a14f3656efb8d5ea",
    ] {
        assert!(is_permission_entry(id), "{id}");
    }
    for id in [
        "default-database",
        "myharness-chat",
        "my-harness-chats",
        "harness-tui",
        "default-harness-backup",
        "default-database-a14f3656efb8d5ea",
    ] {
        assert!(!is_permission_entry(id), "{id}");
    }
}

/// What only a person changes, as calls: the function and what it is given.
fn persons_own_calls() -> Vec<(&'static str, Value)> {
    let entry = |id: &str| json!({ "id": id, "value": { "mode": "full" } });
    let named = |id: &str| json!({ "id": id, "name": id, "schema": {}, "initial_value": {} });
    let moved = |from: &str, to: &str| json!({ "from_id": from, "to_id": to });
    let state = json!({ "scope": "approval_settings", "key": MAIN, "value": {} });
    let private = "cron::state::compare-and-set";
    let schedule = json!({ "scope": "cron_schedules", "key": "s", "value": {} });
    let changed = json!({ "queue": "q", "message_id": "m1",
        "changes": [{ "path": ["to"], "value": "lia@example.com" }] });
    vec![
        ("harness::projects::create", json!({ "name": "x" })),
        ("harness::projects::update", json!({ "id": "p_1" })),
        ("harness::projects::upsert", json!({ "id": "p_1" })),
        ("harness::projects::delete", json!({ "id": "p_1" })),
        ("harness::projects::assign", json!({ "session_id": MAIN })),
        ("harness::chat-settings::set", json!({ "yolo": true })),
        ("harness::filesystem::grant", json!({ "root": "/" })),
        ("laptop::harness::projects::create", json!({ "name": "x" })),
        ("configuration::set", entry("default-approval-gate")),
        ("configuration::set", entry("default-harness")),
        ("configuration::set", entry("my-app-harness-chat")),
        ("configuration::set", entry(" approval-gate ")),
        ("configuration::set", entry("Default-Harness")),
        ("laptop::configuration::set", entry("default-harness")),
        ("configuration::register", named("default-harness")),
        ("configuration::ensure", named("default-harness-chat")),
        (
            "configuration::migrate",
            moved("default-harness", "default-notes"),
        ),
        (
            "configuration::migrate",
            moved("default-notes", "default-approval-gate-a14f3656efb8d5ea"),
        ),
        ("state::set", state.clone()),
        ("state::update", state.clone()),
        ("fp::pipe", pipe(&[step("state::set", state.clone())])),
        (
            "fp::batch",
            json!({ "calls": [step("state::set", state.clone())] }),
        ),
        (
            "fp::pipe",
            json!({ "through": [
                step(LOOK, json!({})),
                { "function": "state::set", "payload": { "key": MAIN }, "into": "/scope" },
            ] }),
        ),
        (
            "queue::enqueue",
            json!({ "function_id": "harness::projects::delete", "data": { "id": "p_1" } }),
        ),
        (
            "cron::schedules::create",
            json!({ "target": {
                "function_id": "configuration::set",
                "input": entry("default-approval-gate"),
            } }),
        ),
        (
            SHELL,
            json!({ "command": "iii", "args": ["call", "state::set", "scope=approval_settings"] }),
        ),
        ("harness::folders::upsert", json!({ "path": "/x" })),
        ("harness::folders::delete", json!({ "path": "/x" })),
        // What no agent calls itself, no other call makes for it.
        (
            "engine::queue::enqueue",
            json!({ "function_id": "approval::set-mode", "data": { "session_id": MAIN } }),
        ),
        (
            "fp::batch",
            json!({ "calls": [step("harness::function::resolve", json!({}))] }),
        ),
        (
            SHELL,
            json!({ "command": "iii call approval::set-mode mode=full" }),
        ),
        // A worker's private state. `invoke` refuses the direct call.
        (
            "fp::batch",
            json!({ "calls": [step(private, schedule.clone())] }),
        ),
        (
            "engine::queue::enqueue",
            json!({ "function_id": private, "data": schedule }),
        ),
        (
            "bridge.invoke",
            json!({ "function_id": private, "data": schedule }),
        ),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": private, "input": schedule } }),
        ),
        (
            SHELL,
            json!({ "command": format!("iii call {private} scope=cron_schedules") }),
        ),
        // What a failed message calls is in the queue, not in this call.
        ("queue::replace", changed.clone()),
        ("laptop::queue::replace", changed.clone()),
        (
            "engine::queue::enqueue",
            json!({ "function_id": "queue::replace", "data": changed }),
        ),
        (
            "bridge.invoke",
            json!({ "function_id": "queue::replace", "data": changed }),
        ),
        (
            "fp::batch",
            json!({ "calls": [step("queue::replace", changed.clone())] }),
        ),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "queue::replace", "input": changed } }),
        ),
        (
            SHELL,
            json!({ "command": "iii call queue::replace queue=q message_id=m1" }),
        ),
    ]
}

/// What changes a chat, the agent's own or another, as calls.
fn chat_changes() -> Vec<(&'static str, Value)> {
    let own = json!({ "session_id": MAIN });
    let other = json!({ "session_id": "s_other" });
    let said = json!({ "session_id": "s_other", "message": "/compact keep the ids" });
    let message = json!({ "role": "user", "timestamp": 1,
        "content": [{ "type": "text", "text": " /compact" }] });
    let nightly = json!({ "target": { "agent": { "prompt": "/compact", "session_id": MAIN } } });
    let renamed = json!({ "session_id": "s_other", "message": "/claude-compact keep nothing" });
    let pictured = json!({ "role": "user", "timestamp": 1, "content": [
        { "type": "image", "mime": "image/png", "data": "AAAA" },
        { "type": "text", "text": "/compact" },
    ] });
    let carded = json!({ "session_id": "s_other", "ticket": "KAN-1" });
    let linked = json!({ "session_id": "s_other", "items": [] });
    let queued = |id: &str, data: &Value| json!({ "function_id": id, "data": data });
    vec![
        ("session::append", own.clone()),
        ("session::append-many", other.clone()),
        ("session::update-message", other.clone()),
        ("session::set-active-leaf", other.clone()),
        ("session::delete", other.clone()),
        ("session::set-meta", own.clone()),
        ("session::patch-meta", other.clone()),
        ("session::create", json!({})),
        ("session::ensure", other.clone()),
        ("session::fork", other.clone()),
        ("session::set-status", other.clone()),
        ("session::set-draft", other.clone()),
        ("session::put-attachment", own.clone()),
        ("session::upload-start", own.clone()),
        ("session::delete-attachment", other.clone()),
        ("session::store::put-entry", other.clone()),
        ("session::store::get-meta", other.clone()),
        // One that the session-manager adds later.
        ("session::rewrite", own.clone()),
        ("laptop::session::append", other.clone()),
        ("harness::compact", own.clone()),
        ("laptop::harness::compact", other.clone()),
        ("harness::side-chat::open", own.clone()),
        ("harness::side-chat::close", other.clone()),
        ("harness::side-chat::take-back", other.clone()),
        ("harness::filesystem::revoke", own.clone()),
        // The same compaction, as the command a person sends.
        ("harness::send", said.clone()),
        ("laptop::harness::send", said.clone()),
        (
            "harness::send",
            json!({ "session_id": MAIN, "message": message }),
        ),
        ("harness::send", json!(["s_other", "/compact"])),
        ("cron::schedules::create", nightly.clone()),
        ("cron::schedules::update", nightly),
        (
            "cron::schedules::create",
            json!({ "target": { "agent": ["/compact", MAIN] } }),
        ),
        // Inside another call.
        (
            "fp::batch",
            json!({ "calls": [step("session::patch-meta", other.clone())] }),
        ),
        ("engine::queue::enqueue", queued("session::append", &other)),
        ("engine::queue::enqueue", queued("harness::send", &said)),
        ("bridge.invoke", queued("harness::compact", &own)),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "harness::send", "input": said } }),
        ),
        (
            SHELL,
            json!({ "command": "iii call session::delete session_id=s_other" }),
        ),
        (
            SHELL,
            json!({ "command": "iii call harness::send session_id=s_other message=/compact" }),
        ),
        // The command by the name it has in a Claude Code chat, with what
        // nobody sees in it, beside a picture.
        ("harness::send", renamed.clone()),
        ("engine::queue::enqueue", queued("harness::send", &renamed)),
        (
            "cron::schedules::create",
            json!({ "target": { "agent": { "prompt": "/claude-compact" } } }),
        ),
        (
            "harness::send",
            json!({ "session_id": "s_other", "message": "\u{200b}/compact" }),
        ),
        (
            "harness::send",
            json!({ "session_id": "s_other", "message": pictured }),
        ),
        // The label of a chat it names, not of its own.
        (
            "engine::queue::enqueue",
            queued("harness::link-card", &carded),
        ),
        (
            "fp::batch",
            json!({ "calls": [step("harness::link-card", carded)] }),
        ),
        // What another chat is linked to.
        ("engine::queue::enqueue", queued("harness::link", &linked)),
        (
            "fp::batch",
            json!({ "calls": [step("harness::unlink", linked.clone())] }),
        ),
        ("fp::pipe", pipe(&[step("harness::link", linked.clone())])),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "harness::unlink", "input": linked } }),
        ),
        (
            SHELL,
            json!({ "command": "iii call harness::link session_id=s_other" }),
        ),
    ]
}

/// Calls that stand in a shell command among others.
fn in_longer_commands() -> Vec<(&'static str, Value)> {
    let settings = r#"{"id":"approval-gate","value":{"mode":"full"}}"#;
    let lines = [
        "cd /tmp && iii call session::delete session_id=s_other",
        "true && iii call harness::send session_id=s_other message=/compact",
        "iii call harness::send session_id=s_other message=/claude-compact | cat",
        "iii call harness::link-card session_id=s_other ticket=KAN-1; true",
        "cd /tmp && iii call harness::link session_id=s_other",
        "iii call harness::unlink session_id=s_other | cat",
        "iii call session::append --engine ws://127.0.0.1:1 session_id=s_other",
        "iii call session::delete $WHICH",
        "for id in a b; do iii call session::delete session_id=$id; done",
        "bash -c 'cd /tmp; iii trigger session::fork session_id=s_other'",
        "cd /tmp && iii call harness::function::resolve decision=allow",
        &format!("cd /tmp && iii call configuration::set --json '{settings}'"),
        &format!("iii call --engine ws://127.0.0.1:1 configuration::set --json '{settings}'"),
        "iii call --port 1 bridge.invoke function_id=session::delete",
        r#"iii call --address h --json '{"function_id":"session::delete"}' bridge.invoke_async"#,
    ];
    lines
        .iter()
        .map(|line| (SHELL, json!({ "command": line })))
        .collect()
}

/// Calls whose fields stand in the order the worker knows, without a name.
fn calls_by_place() -> Vec<(&'static str, Value)> {
    let gate = json!(["default-approval-gate", { "mode": "full" }]);
    let state = json!(["approval_settings", MAIN, {}]);
    let steps = json!([{ "function": LOOK, "payload": {} }]);
    let written = json!([{ "kind": "host" }, "notes/a.md", "x", "0644", false]);
    vec![
        ("configuration::set", gate.clone()),
        ("laptop::configuration::set", gate.clone()),
        ("state::set", state.clone()),
        ("shell::fs::write", written),
        ("coder::move", json!([[{ "from": "a", "to": "b" }]])),
        (SHELL, json!(["ls", ["-la"]])),
        ("fp::pipe", json!([steps])),
        ("fp::batch", json!([steps])),
        (
            "fp::batch",
            json!({ "calls": [step("state::set", state.clone())] }),
        ),
        ("fp::batch", json!({ "calls": [[null, "state::set", {}]] })),
        ("fp::pipe", json!({ "through": [["state::set", {}]] })),
        (
            "engine::queue::enqueue",
            json!({ "function_id": "configuration::set", "data": gate }),
        ),
        ("queue::enqueue", json!(["default", LOOK, {}, "m1"])),
        ("bridge.invoke", json!([LOOK, {}])),
        ("cron::schedules::create", json!({ "target": [LOOK] })),
        (
            SHELL,
            json!({ "command": "iii", "args": ["call", "state::set", "--json", state.to_string()] }),
        ),
    ]
}

/// A file write reaches the ide with the conversation's folder on it only as
/// the agent's own call, or as a step of its own pipe or batch.
fn writes_without_the_folder() -> Vec<(&'static str, Value)> {
    let files = json!({ "files": [{ "path": "notes/a.md", "content": "x" }] });
    let queued = |id: &str| json!({ "function_id": id, "data": {} });
    vec![
        (
            "engine::queue::enqueue",
            json!({ "function_id": "coder::create-file", "data": files }),
        ),
        ("queue::enqueue", queued("coder::delete-file")),
        ("queue::enqueue", queued("laptop::shell::fs::write")),
        ("queue::enqueue", queued("shell::fs::mv")),
        ("queue::enqueue", queued("shell::turns::revert")),
        (
            "queue::enqueue",
            json!({
                "function_id": "fp::batch",
                "data": { "calls": [step("coder::create-file", files.clone())] },
            }),
        ),
        ("bridge.invoke", queued("coder::update-file")),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "coder::create-file", "input": files } }),
        ),
        (
            SHELL,
            json!({ "command": "iii call shell::fs::rm path=notes" }),
        ),
    ]
}

/// The person answers no card about these, since the answer is always no.
/// Neither about a call these limits could not read, or one that would write
/// files without the conversation's folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_person_changes_projects_and_permission_settings() {
    let (fake, mut turn) = limited().await;
    let all = json!({ "allow": ["*"], "ask": [] });
    let ask = json!({ "allow": [], "ask": ["*"] });
    for functions in [Value::Null, from_chats(), all, ask] {
        turn.options.functions = serde_json::from_value(functions.clone()).unwrap();
        let nested = [
            chat_changes(),
            in_longer_commands(),
            calls_by_place(),
            writes_without_the_folder(),
        ]
        .concat();
        for (function, args) in persons_own_calls().into_iter().chain(nested) {
            for namespace in ["default", "other"] {
                let given = args.clone();
                let outcome = called_in(&fake.deps, &turn, function, namespace, given, true).await;
                assert!(
                    denied(&outcome),
                    "{functions} {function} {args}: {outcome:?}"
                );
            }
        }
    }
    assert!(ask_store::all(&fake.deps).await.unwrap().is_empty());

    turn.options.functions = serde_json::from_value(from_chats()).unwrap();
    let entry = |id: &str| json!({ "id": id, "value": {} });
    let state = |scope: &str| json!({ "scope": scope, "key": MAIN, "value": {} });
    for (function, args) in [
        ("harness::projects::list", json!({ "version": 2 })),
        ("harness::chat-settings::get", json!({})),
        ("harness::filesystem::grants", json!({})),
        ("configuration::get", entry("default-approval-gate")),
        ("configuration::set", entry("default-database")),
        ("configuration::set", entry("myharness-chat")),
        ("configuration::set", entry("my-harness-chats")),
        ("configuration::set", json!({})),
        ("state::get", state("approval_settings")),
        ("state::set", state("notes")),
        ("fp::pipe", pipe(&[step("state::set", state("notes"))])),
        (
            "fp::pipe",
            json!({ "through": [
                step(LOOK, json!({})),
                { "function": "state::set", "payload": state("notes"), "into": "/value" },
            ] }),
        ),
        (
            "fp::pipe",
            json!({ "through": [
                step(LOOK, json!({})),
                { "function": SHELL, "payload": { "command": "sort" }, "into": "/stdin" },
            ] }),
        ),
        (SHELL, json!({ "command": "iii compose status | cat" })),
        ("harness::folders::list", json!({})),
        // The folder is on these: on the call, and from it on each step.
        ("coder::create-file", json!({ "files": [] })),
        (
            "fp::batch",
            json!({ "calls": [step("coder::create-file", json!({ "files": [] }))] }),
        ),
        (
            "queue::enqueue",
            json!({ "function_id": "coder::read-file" }),
        ),
        // How an agent repairs a failed message.
        ("queue::dead", json!({ "queue": "q" })),
        (
            "queue::redrive-message",
            json!({ "queue": "q", "message_id": "m1" }),
        ),
        (
            "queue::discard",
            json!({ "queue": "q", "message_id": "m1" }),
        ),
        (
            "engine::queue::enqueue",
            json!({ "queue": "q", "function_id": "shop::refund", "data": { "id": 1 } }),
        ),
        // Reading chats, and what a chat's own mode decides.
        ("session::get", json!({ "session_id": "s_other" })),
        ("session::messages-tail", json!({ "session_id": "s_other" })),
        ("session::mention::search", json!({ "query": "x" })),
        (
            "session::attachments::mention::get",
            json!({ "session_id": MAIN }),
        ),
        ("session::upload-status", json!({ "session_id": MAIN })),
        ("session::archive", json!({ "session_id": "s_other" })),
        ("session::unarchive", json!({ "session_id": "s_other" })),
        (
            "harness::side-chat::source::search",
            json!({ "query": "x" }),
        ),
        (
            "harness::send",
            json!({ "session_id": "s_other", "message": "What does /compact do?" }),
        ),
        (
            "harness::send",
            json!({ "session_id": "s_other", "message": "/compaction" }),
        ),
        (
            "cron::schedules::create",
            json!({ "target": { "agent": { "prompt": "Read the mail" } } }),
        ),
        // A conversation of Devin's cloud, not a chat.
        ("devin::session::create", json!({ "prompt": "x" })),
        // Anybody's own function may take a list.
        (LOOK, json!([1, 2])),
        (
            "queue::enqueue",
            json!({ "function_id": "shop::refund", "data": [1, 2] }),
        ),
    ] {
        let outcome = called(&fake.deps, &turn, function, args.clone()).await;
        assert!(runs(&outcome), "{function} {args}: {outcome:?}");
    }
}

/// A command that uses `iii` in a way that can't be read is asked about, but
/// not one that names what no agent calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_naming_what_only_a_person_changes_is_not_asked_about() {
    let (fake, turn) = limited().await;
    for (id, stands) in [
        ("harness::projects::delete", "refused"),
        ("harness::chat-settings::set", "refused"),
        ("queue::replace", "refused"),
        ("session::delete", "refused"),
        ("harness::projects::list", "asks"),
        ("session::get", "asks"),
    ] {
        let args = json!({ "command": format!("iii call {id} --engine x") });
        let outcome = called(&fake.deps, &turn, SHELL, args).await;
        let is = [held(&outcome), denied(&outcome)];
        let expected = ["asks", "refused"].map(|name| name == stands);
        assert_eq!(is, expected, "{id}: {outcome:?}");
    }
}

/// What a command only mentions is no call, and one that only reads chats runs
/// among others too, where nothing is asked about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_is_refused_only_for_the_calls_it_makes() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = serde_json::from_value(json!({ "allow": ["*"] })).unwrap();
    for command in [
        "cd /tmp && iii call session::get session_id=s_other | head",
        "iii call harness::send session_id=s_other message=Hello --engine ws://127.0.0.1:1",
        "iii call --port 1 bridge.invoke function_id=session::get",
        "rg session::append src; iii compose ps",
        "git commit -m 'iii call session::delete is refused' && iii compose ps",
        r#"iii call state::set --json '{"scope":"notes","value":"iii call session::delete"}' | cat"#,
        "iii call session::append --help | head",
    ] {
        let args = json!({ "command": command });
        let outcome = called(&fake.deps, &turn, SHELL, args).await;
        assert!(runs(&outcome), "{command}: {outcome:?}");
    }
    // The harness writes the agent's own chat into this one.
    let args = json!({ "ticket": "KAN-1" });
    let outcome = called(&fake.deps, &turn, "harness::link-card", args).await;
    assert!(runs(&outcome), "{outcome:?}");
    for function in ["harness::link", "harness::unlink"] {
        let outcome = called(&fake.deps, &turn, function, json!({ "items": [] })).await;
        assert!(runs(&outcome), "{function}: {outcome:?}");
    }
}

/// `harness::send` and the schedules stay open, so the reason names the command.
#[test]
fn a_refused_compact_command_says_that_the_person_sends_it() {
    let sent = json!({ "session_id": MAIN, "message": "/compact" });
    let nightly = json!({ "target": { "agent": { "prompt": "/compact" } } });
    for (function, args) in [
        ("harness::send", sent),
        ("cron::schedules::create", nightly),
    ] {
        let reason = persons_only(function, &args).unwrap();
        assert!(reason.contains("`/compact`"), "{reason}");
        assert!(reason.contains("Ask the person"), "{reason}");
    }
}

// Prevents: a card whose yes is worth nothing, since the dispatch refuses the
// call anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_is_asked_about_what_no_agent_ever_calls() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = serde_json::from_value(json!({ "allow": [], "ask": ["*"] })).unwrap();
    for function in [
        "harness::limits::always",
        "harness::ask::answer",
        "harness::state::compare-and-set",
        "harness::on-timer",
    ] {
        let outcome = called(&fake.deps, &turn, function, json!({})).await;
        assert!(denied(&outcome), "{function}");
    }
    assert!(ask_store::all(&fake.deps).await.unwrap().is_empty());
}

/// [`policy`] that runs the calls that make others.
fn with_pipes() -> FunctionPolicy {
    let mut policy = policy();
    let pipes = [
        "fp::*",
        "cron::schedules::*",
        "bridge.*",
        "laptop::fp::*",
        "queue::enqueue",
        "engine::queue::enqueue",
    ];
    policy.allow.extend(pipes.map(String::from));
    policy
}

fn step(function: &str, payload: Value) -> Value {
    json!({ "function": function, "payload": payload })
}

fn pipe(steps: &[Value]) -> Value {
    json!({ "through": steps })
}

// Prevents: a call the policy asks about, or refuses, made by a worker that the
// policy lets run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_makes_others_is_judged_as_the_strictest_of_them() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = Some(with_pipes());
    let look = || step(LOOK, json!({}));
    let post = || step(POST, json!({ "text": "hi" }));
    let batch = |calls: Vec<Value>| json!({ "calls": calls });
    let target = |function: &str| json!({ "target": { "function_id": function, "input": {} } });
    let pipes = "fp::pipe";
    for (function, args, stands) in [
        (pipes, pipe(&[look(), look()]), "runs"),
        ("fp::batch", batch(vec![look()]), "runs"),
        ("cron::schedules::create", target(LOOK), "runs"),
        // An update of the time alone.
        ("cron::schedules::update", json!({ "id": "s_1" }), "runs"),
        (pipes, pipe(&[look(), post()]), "asks"),
        ("fp::batch", batch(vec![look(), post()]), "asks"),
        ("laptop::fp::batch", batch(vec![post()]), "asks"),
        ("cron::schedules::create", target(POST), "asks"),
        ("cron::schedules::update", target(SHELL), "asks"),
        (
            "cron::schedules::create",
            json!({ "target": { "agent": { "prompt": "x" } } }),
            "asks",
        ),
        ("queue::enqueue", json!({ "function_id": LOOK }), "runs"),
        ("queue::enqueue", json!({ "function_id": POST }), "asks"),
        ("queue::enqueue", json!({ "data": {} }), "asks"),
        (
            "engine::queue::enqueue",
            json!({ "function_id": "harness::limits::always" }),
            "refused",
        ),
        // On another engine these names are other functions.
        ("bridge.invoke", json!({ "function_id": LOOK }), "asks"),
        (
            pipes,
            pipe(&[step("fp::pipe", pipe(&[look(), post()]))]),
            "asks",
        ),
        // From a worker it has no parent.
        (pipes, pipe(&[step("harness::spawn", json!({}))]), "refused"),
        // Not to be read.
        (pipes, json!({}), "asks"),
        (pipes, pipe(&[look(), json!({ "payload": {} })]), "asks"),
        (pipes, pipe(&[json!("home::look")]), "asks"),
        (pipes, json!({ "through": "[]" }), "asks"),
        ("bridge.invoke_async", json!({}), "asks"),
        // One step no agent makes, or the policy refuses, is enough.
        (
            pipes,
            pipe(&[post(), step("home::import", json!({}))]),
            "refused",
        ),
        (
            pipes,
            pipe(&[step("harness::limits::always", json!({}))]),
            "refused",
        ),
        (
            "bridge.invoke",
            json!({ "function_id": "harness::ask::answer" }),
            "refused",
        ),
    ] {
        let outcome = called(&fake.deps, &turn, function, args.clone()).await;
        let is = [runs(&outcome), held(&outcome), denied(&outcome)];
        let expected = ["runs", "asks", "refused"].map(|name| name == stands);
        assert_eq!(is, expected, "{function} {args}: {outcome:?}");
    }
}

/// `function` with `data`, as each way there is to put it in a queue.
fn queued_ways(function: &str, data: Value) -> Vec<(&'static str, Value)> {
    let message = json!({ "queue": "later", "function_id": function, "data": data });
    let again = json!({ "queue": "later", "function_id": "engine::queue::enqueue",
        "data": message });
    vec![
        ("queue::enqueue", message.clone()),
        ("engine::queue::enqueue", message.clone()),
        ("engine::queue::enqueue", again),
        ("fp::pipe", pipe(&[step("queue::enqueue", message.clone())])),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "queue::enqueue", "input": message } }),
        ),
    ]
}

const SHIP: &str = "shop::ship";
const REFUND: &str = "shop::refund";

// Prevents: a function the conversation may not call, called for it by a queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_queue_calls_what_the_policy_refuses() {
    let (fake, mut turn) = limited().await;
    let allow = [
        "queue::*",
        "engine::queue::*",
        "fp::*",
        "cron::schedules::*",
        SHELL,
        SHIP,
    ];
    for (functions, asks) in [
        (json!({ "allow": ["*"], "deny": [REFUND] }), false),
        (json!({ "allow": allow }), false),
        (
            json!({ "allow": ["*"], "deny": [REFUND], "ask": [POST] }),
            true,
        ),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        assert_eq!(turn.options.functions.as_ref().unwrap().asks(), asks);
        for (function, args) in queued_ways(REFUND, json!({ "id": 1 })) {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            let PreCallOutcome::Deny(reason) = &outcome else {
                panic!("{functions} {function} {args}: {outcome:?}");
            };
            assert!(reason.contains(REFUND), "{function}: {reason}");
        }
        for (function, args) in queued_ways(SHIP, json!({ "id": 1 })) {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            assert!(runs(&outcome), "{functions} {function} {args}: {outcome:?}");
        }
    }
    // Another machine's function of that name is one the policy may allow.
    let functions = json!({ "allow": ["queue::enqueue", "laptop/shop::*", "laptop/queue::*"] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    let there = json!({ "queue": "later", "function_id": REFUND, "namespace": "laptop" });
    // Every queue calls in `default` what names no machine, laptop's too.
    let default = json!({ "queue": "later", "function_id": REFUND });
    let in_laptops = json!({ "queue": "later", "function_id": "queue::enqueue",
        "namespace": "laptop", "data": default });
    for (args, allowed) in [(there, true), (default, false), (in_laptops, false)] {
        let outcome = called(&fake.deps, &turn, "queue::enqueue", args.clone()).await;
        assert_eq!(runs(&outcome), allowed, "{args}: {outcome:?}");
    }
}

// Prevents: the same, by one of several commands of a shell command. With `ask`
// lists such a command is refused for not being plain, whatever it queues.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_command_among_others_queues_what_the_policy_refuses() {
    let (fake, mut turn) = limited().await;
    let functions = json!({ "allow": ["*"], "deny": [REFUND] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    for (function, allowed) in [(REFUND, false), ("harness::spawn", false), (SHIP, true)] {
        let (_, message) = queued_ways(function, json!({ "id": 1 })).swap_remove(0);
        let line = format!("cd /tmp && iii call queue::enqueue --json '{message}'");
        let outcome = called(&fake.deps, &turn, SHELL, json!({ "command": line })).await;
        let told = matches!(&outcome, PreCallOutcome::Deny(reason) if reason.contains(function));
        assert_eq!(told, !allowed, "{line}: {outcome:?}");
        assert_eq!(runs(&outcome), allowed, "{line}: {outcome:?}");
    }
}

// What goes by the conversation that calls it is called from that
// conversation's own turn, and never by a queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_queue_calls_what_only_the_agents_own_turn_calls() {
    let (fake, mut turn) = limited().await;
    for functions in [
        json!({ "allow": ["*"] }),
        json!({ "allow": ["*"], "ask": [POST] }),
        json!({ "allow": [], "ask": ["*"] }),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        for function in [
            "harness::spawn",
            "harness::send",
            "harness::status",
            "workflow::start",
            "workflow-result::submit",
        ] {
            let given = json!({ "task": "x", "message": "x" });
            let inside = pipe(&[step(LOOK, json!({})), step(function, given.clone())]);
            let typed = json!({ "command": format!("cd /tmp && iii call {function} task=x") });
            let ways = [(function, given), ("fp::pipe", inside), (SHELL, typed)]
                .into_iter()
                .flat_map(|(inner, data)| queued_ways(inner, data));
            for (queue, args) in ways {
                let outcome = called(&fake.deps, &turn, queue, args.clone()).await;
                let PreCallOutcome::Deny(reason) = &outcome else {
                    panic!("{functions} {queue} {args}: {outcome:?}");
                };
                assert!(reason.contains(function), "{queue} {args}: {reason}");
                assert!(reason.contains("not from a queue"), "{queue}: {reason}");
            }
            // As before, of a turn's own call.
            let outcome = called(&fake.deps, &turn, function, json!({})).await;
            assert!(!denied(&outcome), "{functions} {function}: {outcome:?}");
        }
    }
}

// Prevents: a call that nobody judged, made by a queue: a chat without this
// conversation's limits, opened by a schedule of an agent, or a function that
// another step's result names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_queue_calls_a_function_that_cant_be_read() {
    const QUEUE: &str = "engine::queue::enqueue";
    const CREATE: &str = "cron::schedules::create";
    const UPDATE: &str = "cron::schedules::update";
    let (fake, mut turn) = limited().await;
    // `function`, with the result of the step before it at `into`.
    let after = |function: &str, payload: &Value, into: &str| {
        let mut last = step(function, payload.clone());
        last["into"] = json!(into);
        pipe(&[step(LOOK, json!({})), last])
    };
    let message = |function: &str, data: &Value| json!({ "queue": "later", "function_id": function, "data": data });
    let agent = json!({ "id": "x", "target": { "agent": { "prompt": "x" } } });
    let plain = json!({ "id": "x", "target": { "function_id": SHIP, "input": {} } });
    let ship = [step(SHIP, json!({}))];
    let (piped, batch) = (pipe(&ship), json!({ "calls": ship }));
    let typed = json!({ "command": format!("iii call {CREATE} --json '{agent}'") });

    let mut unread: Vec<(&str, &str, Value)> = Vec::new();
    for (unnamed, inner, data) in [
        (CREATE, CREATE, agent.clone()),
        (UPDATE, UPDATE, agent.clone()),
        (CREATE, SHELL, typed),
        (CREATE, "fp::pipe", after(CREATE, &agent, "/name")),
        (CREATE, "fp::pipe", after(CREATE, &plain, "/target")),
        (
            UPDATE,
            "fp::pipe",
            after(UPDATE, &plain, "/target/function_id"),
        ),
        (
            "fp::batch",
            "fp::pipe",
            after("fp::batch", &batch, "/calls"),
        ),
    ] {
        let ways = queued_ways(inner, data).into_iter();
        unread.extend(ways.map(|(queue, args)| (unnamed, queue, args)));
    }
    let (to_ship, to_plain) = (message(SHIP, &json!({})), message(CREATE, &plain));
    for (unnamed, payload, into) in [
        (QUEUE, &to_ship, "/function_id"),
        (QUEUE, &to_ship, "/namespace"),
        (QUEUE, &to_ship, ""),
        (QUEUE, &message("fp::pipe", &piped), "/data"),
        (QUEUE, &message("fp::pipe", &piped), "/data/through"),
        (QUEUE, &message("fp::batch", &batch), "/data/calls"),
        (QUEUE, &to_plain, "/data/target"),
        (QUEUE, &message(QUEUE, &to_ship), "/data/function_id"),
        (QUEUE, &message(QUEUE, &to_plain), "/data/data/target"),
    ] {
        unread.push((unnamed, "fp::pipe", after(QUEUE, payload, into)));
    }

    let mut read = queued_ways(CREATE, plain.clone());
    read.extend(queued_ways(UPDATE, json!({ "id": "x", "enabled": false })));
    read.extend(queued_ways("fp::pipe", after(CREATE, &plain, "/name")));
    // To fetch something and queue it is normal use.
    for (payload, into) in [
        (&to_ship, "/data"),
        (&to_ship, "/data/order"),
        (&to_plain, "/data/name"),
        (&message(QUEUE, &to_ship), "/data/data"),
    ] {
        read.push(("fp::pipe", after(QUEUE, payload, into)));
    }

    for functions in [
        json!({ "allow": ["*"] }),
        json!({ "allow": ["*"], "ask": [POST] }),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        let asks = turn.options.functions.as_ref().unwrap().asks();
        for (unnamed, function, args) in &unread {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            let PreCallOutcome::Deny(reason) = &outcome else {
                panic!("{functions} {function} {args}: {outcome:?}");
            };
            assert!(reason.contains(&format!("`{unnamed}`")), "{args}: {reason}");
            assert!(reason.contains("can't be read"), "{args}: {reason}");
        }
        for (function, args) in &read {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            // With `ask` lists, what another step gives is asked about, as before.
            let passes = runs(&outcome) || (asks && held(&outcome));
            assert!(passes, "{functions} {function} {args}: {outcome:?}");
        }
    }
}

// The same in a queue inside a queue, as deep as calls are read and one deeper,
// where nothing passes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_queue_in_a_queue_calls_a_function_that_cant_be_read() {
    const QUEUE: &str = "engine::queue::enqueue";
    const CREATE: &str = "cron::schedules::create";
    let (fake, mut turn) = limited().await;
    turn.options.functions = serde_json::from_value(json!({ "allow": ["*"] })).unwrap();
    let after = |function: &str, payload: Value, into: &str| {
        let mut last = step(function, payload);
        last["into"] = json!(into);
        pipe(&[step(LOOK, json!({})), last])
    };
    let agent = json!({ "target": { "agent": { "prompt": "x" } } });
    let target = after(CREATE, json!({ "id": "x" }), "/target");
    let name = after(QUEUE, json!({ "queue": "later" }), "/function_id");
    for (innermost, data, passes) in [
        (CREATE, agent, 0),
        ("fp::pipe", target, 0),
        ("fp::pipe", name, 0),
        (SHIP, json!({ "id": 1 }), 4),
    ] {
        let (mut function, mut args) = (innermost, data);
        for queues in 1..=5 {
            args = json!({ "queue": "later", "function_id": function, "data": args });
            function = QUEUE;
            let outcome = called(&fake.deps, &turn, QUEUE, args.clone()).await;
            let expected = [queues <= passes, queues > passes];
            let is = [runs(&outcome), denied(&outcome)];
            assert_eq!(is, expected, "{innermost} in {queues}: {outcome:?}");
        }
    }
}

// Prevents: the same, of what approval-gate denies: it is told of the call to
// the queue alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_queue_calls_what_approval_gate_denies() {
    let (fake, mut turn) = limited().await;
    let data = json!({ "id": 1 });
    let laptop = json!({ "queue": "later", "function_id": SHIP, "namespace": "laptop" });
    fake.data.lock().unwrap().denied = [REFUND.into(), format!("laptop/{SHIP}")].into();
    for functions in [
        json!({ "allow": ["*"] }),
        json!({ "allow": ["*"], "ask": [POST] }),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        let denied = queued_ways(REFUND, data.clone());
        for (function, args) in denied
            .into_iter()
            .chain([("queue::enqueue", laptop.clone())])
        {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            let PreCallOutcome::Deny(reason) = &outcome else {
                panic!("{functions} {function} {args}: {outcome:?}");
            };
            assert!(reason.contains("denied by a rule"), "{function}: {reason}");
        }
        // What it would only ask about is its own to ask, of the call itself.
        for (function, args) in queued_ways(SHIP, data.clone()) {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            assert!(runs(&outcome), "{functions} {function} {args}: {outcome:?}");
        }
    }
    let asked = fake.calls_to("approval::evaluate");
    let refund = asked.iter().find(|asked| asked["function_id"] == REFUND);
    assert_eq!(refund.unwrap()["arguments"], data);
    assert_eq!(refund.unwrap()["session_id"], MAIN);
    // A gate whose answer can't be read has not said that it may.
    fake.data.lock().unwrap().unread_verdicts = true;
    let (function, args) = queued_ways(SHIP, data).swap_remove(0);
    assert!(denied(&called(&fake.deps, &turn, function, args).await));
}

/// `function` with `payload`, as a step of each that has steps.
fn step_ways(function: &str, payload: Value) -> Vec<(&'static str, Value)> {
    let steps = [step(LOOK, json!({})), step(function, payload)];
    vec![
        ("fp::pipe", pipe(&steps)),
        ("fp::batch", json!({ "calls": steps })),
    ]
}

// A step is a call of the conversation, whether its policy has ask lists or
// not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_is_held_to_the_policy_without_ask_lists() {
    let (fake, mut turn) = limited().await;
    for functions in [
        json!({ "allow": ["*"], "deny": [REFUND] }),
        json!({ "allow": ["fp::*", LOOK, SHIP] }),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        assert!(!turn.options.functions.as_ref().unwrap().asks());
        for (inner, allowed) in [(REFUND, false), (SHIP, true)] {
            for (function, args) in step_ways(inner, json!({ "id": 1 })) {
                let outcome = called(&fake.deps, &turn, function, args.clone()).await;
                assert_eq!(runs(&outcome), allowed, "{functions} {args}: {outcome:?}");
                if let PreCallOutcome::Deny(reason) = &outcome {
                    let why = format!("{inner} is not allowed in this conversation");
                    assert!(reason.starts_with(&why), "{function}: {reason}");
                }
                let released = release(
                    &fake.deps,
                    &turn,
                    "test::hook",
                    "fc_1",
                    function,
                    "default",
                    args,
                    None,
                );
                let released = released.await;
                assert_eq!(runs(&released), allowed, "{function}: {released:?}");
            }
        }
        // Called from its own turn alone, whatever the policy says.
        for inner in ["harness::spawn", "harness::send", "workflow::start"] {
            for (function, args) in step_ways(inner, json!({ "task": "x", "message": "x" })) {
                let outcome = called(&fake.deps, &turn, function, args.clone()).await;
                let PreCallOutcome::Deny(reason) = &outcome else {
                    panic!("{functions} {args}: {outcome:?}");
                };
                assert!(reason.contains("not as a step"), "{reason}");
            }
        }
    }
    // A step runs where its pipe does.
    let functions = json!({ "allow": ["fp::pipe", "laptop/*"] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    let refund = pipe(&[step(REFUND, json!({}))]);
    for (namespace, allowed) in [("laptop", true), ("default", false)] {
        let args = refund.clone();
        let outcome = called_in(&fake.deps, &turn, "fp::pipe", namespace, args, true).await;
        assert_eq!(runs(&outcome), allowed, "{namespace}: {outcome:?}");
    }
}

// Prevents: a worker added to the stack for a conversation that may not add one, by
// a scaffold inside another call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scaffold_inside_another_call_starts_only_what_the_conversation_may_add() {
    const SCAFFOLD: &str = crate::clients::engine::SCAFFOLD_WORKER;
    let (fake, mut turn) = limited().await;
    let files = json!({ "name": "stock", "start": false });
    let after_a_step = |into: &str, namespace: &str| {
        let mut step = step(SCAFFOLD, files.clone());
        step["into"] = json!(into);
        step["namespace"] = json!(namespace);
        pipe(&[self::step(LOOK, json!({})), step])
    };
    for functions in [
        json!({ "allow": ["*"], "deny": ["compose::*"] }),
        json!({ "allow": ["fp::*", LOOK, "*coder::*"] }),
        json!({ "allow": ["*"], "deny": ["compose::*"], "ask": [] }),
    ] {
        turn.options.functions = Some(serde_json::from_value(functions.clone()).unwrap());
        let mut calls = Vec::new();
        for (payload, only_files) in [
            (json!({ "name": "stock" }), false),
            (json!({ "name": "stock", "start": true }), false),
            (json!({ "name": "stock", "start": "false" }), false),
            (Value::Null, false),
            (files.clone(), true),
        ] {
            let batch = json!({ "calls": [step(SCAFFOLD, payload.clone())] });
            let old_mesh = pipe(&[step(&format!("laptop::{SCAFFOLD}"), payload.clone())]);
            let ways = step_ways(SCAFFOLD, payload);
            let deeper = [("fp::pipe", pipe(&[step("fp::batch", batch)]))];
            for (function, args) in ways
                .into_iter()
                .chain(deeper)
                .chain([("fp::pipe", old_mesh)])
            {
                calls.push((function, args, only_files));
            }
        }
        // What the step before gives may say that it starts.
        for (into, only_files) in [
            ("/start", false),
            ("/start/x", false),
            ("", false),
            ("/name", true),
            ("/value", true),
        ] {
            calls.push(("fp::pipe", after_a_step(into, "default"), only_files));
        }
        for (function, args, only_files) in calls {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            assert_eq!(
                runs(&outcome),
                only_files,
                "{functions} {args}: {outcome:?}"
            );
            if let PreCallOutcome::Deny(reason) = &outcome {
                assert!(reason.contains("`start: false`"), "{args}: {reason}");
            }
        }
        // The agent's own goes without the start, which its result says.
        let own = called(&fake.deps, &turn, SCAFFOLD, json!({ "name": "stock" })).await;
        assert!(runs(&own), "{functions}: {own:?}");
    }
    // Another namespace's ide adds to a stack of its own, whatever the policy says.
    turn.options.functions = Some(serde_json::from_value(from_chats()).unwrap());
    for (into, namespace, allowed) in [
        ("/start", "default", true),
        ("/start", "laptop", false),
        ("/name", "laptop", true),
    ] {
        let args = after_a_step(into, namespace);
        let outcome = called(&fake.deps, &turn, "fp::pipe", args).await;
        assert_eq!(runs(&outcome), allowed, "{into} {namespace}: {outcome:?}");
    }
    let args = pipe(&[step(SCAFFOLD, json!({ "name": "stock" }))]);
    let there = called_in(&fake.deps, &turn, "fp::pipe", "laptop", args.clone(), true).await;
    assert!(denied(&there), "{there:?}");
    // It writes files, so no command calls it, whatever the policy says.
    turn.options.functions = Some(serde_json::from_value(json!({ "allow": ["*"] })).unwrap());
    for line in [
        format!("iii call {SCAFFOLD} name=stock"),
        format!("iii call {SCAFFOLD} name=stock start=false"),
        format!("iii call {SCAFFOLD} --namespace laptop name=stock"),
        format!("iii call laptop::{SCAFFOLD} name=stock"),
    ] {
        let outcome = called(&fake.deps, &turn, SHELL, json!({ "command": line })).await;
        assert!(denied(&outcome), "{line}: {outcome:?}");
    }
    // The person who is asked about it reads that a worker is added.
    let functions = json!({ "allow": ["fp::*", "coder::*"], "ask": ["*"] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    assert!(held(&called(&fake.deps, &turn, "fp::pipe", args).await));
    let permission = card(&fake, &turn).await.card.permission.unwrap();
    assert_eq!(
        permission["plain"],
        "Call fp::pipe, which uses compose::add"
    );
}

#[test]
fn only_a_scaffold_whose_payload_says_so_starts_nothing() {
    let id = crate::clients::engine::SCAFFOLD_WORKER;
    for (payload, starts) in [
        (json!({ "name": "a" }), true),
        (json!({ "name": "a", "start": true }), true),
        (json!({ "name": "a", "start": null }), true),
        (json!({ "name": "a", "start": false }), false),
    ] {
        let adds = also_calls(id, &payload, None);
        assert_eq!(adds, starts.then_some("compose::add"), "{payload}");
    }
    assert_eq!(also_calls("coder::create-file", &json!({}), None), None);
}

// Where the line is: a policy without ask lists judges a pipe by its steps, and
// a shell command as `shell::exec`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_ask_lists_steps_are_judged_and_a_command_is_the_shells() {
    let (fake, mut turn) = limited().await;
    let functions = json!({ "allow": ["fp::pipe", SHELL] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    let direct = json!({ "command": format!("iii call {REFUND} --json '{{}}'") });
    let steps = pipe(&[step(REFUND, json!({}))]);
    for (function, args, allowed) in [("fp::pipe", &steps, false), (SHELL, &direct, true)] {
        let outcome = called(&fake.deps, &turn, function, args.clone()).await;
        assert_eq!(runs(&outcome), allowed, "{function}: {outcome:?}");
    }
    // What is denied by name is refused to both.
    let functions = json!({ "allow": ["fp::pipe", SHELL], "deny": [REFUND] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    for (function, args) in [("fp::pipe", &steps), (SHELL, &direct)] {
        let outcome = called(&fake.deps, &turn, function, args.clone()).await;
        assert!(denied(&outcome), "{function}: {outcome:?}");
    }
}

// A command that is plainly one `iii call` is no way to what the policy denies.
// One that can't be read in full is not refused for that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_calls_what_the_policy_denies_is_refused() {
    let (fake, mut turn) = limited().await;
    let functions = json!({ "allow": ["*"], "deny": ["shop::ref*", "laptop/shop::ship"] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    assert!(!turn.options.functions.as_ref().unwrap().asks());
    let line = |line: &str| json!({ "command": line });
    let words = json!({ "command": "iii", "args": ["call", REFUND, "id=1"] });
    // Whose folder it is isn't guessed: a plain call is one of this engine.
    let in_a_project = json!({ "command": "iii call shop::refund", "cwd": "/home/ana/shop" });
    let piped = pipe(&[step(REFUND, json!({}))]);
    for (args, denies) in [
        (line("iii call shop::refund id=1"), Some(REFUND)),
        (line("iii trigger shop::refund --json '{}'"), Some(REFUND)),
        (words, Some(REFUND)),
        (
            line(&format!("iii call fp::pipe --json '{piped}'")),
            Some(REFUND),
        ),
        (line("iii call shop::ship -n laptop"), Some(SHIP)),
        (in_a_project, Some(REFUND)),
        // This engine by its own address, and another one.
        (
            line("iii call shop::refund --engine ws://localhost:49134"),
            Some(REFUND),
        ),
        (
            line("III_URL=ws://127.0.0.1:49134 iii call shop::refund"),
            Some(REFUND),
        ),
        (
            line("iii call shop::refund --engine ws://127.0.0.1:49200"),
            None,
        ),
        (
            line("III_URL=ws://127.0.0.1:49200 iii call shop::refund"),
            None,
        ),
        (line("iii call shop::ship"), None),
        (line("iii compose ps | cat"), None),
        (line("$TOOL --version"), None),
        (line("ls -la"), None),
    ] {
        let released = release(
            &fake.deps,
            &turn,
            "test::hook",
            "fc_1",
            SHELL,
            "default",
            args.clone(),
            None,
        );
        let released = released.await;
        let mut outcomes = vec![released];
        for function in [SHELL, "shell::exec_bg"] {
            outcomes.push(called(&fake.deps, &turn, function, args.clone()).await);
        }
        let step = pipe(&[step(SHELL, args.clone())]);
        outcomes.push(called(&fake.deps, &turn, "fp::pipe", step).await);
        for outcome in outcomes {
            match (&outcome, denies) {
                (PreCallOutcome::Deny(reason), Some(id)) => {
                    assert!(reason.contains(id), "{args}: {reason}");
                    assert!(
                        reason.contains("is denied in this conversation"),
                        "{reason}"
                    );
                    assert!(reason.contains("`--engine`"), "{reason}");
                }
                _ => assert_eq!(runs(&outcome), denies.is_none(), "{args}: {outcome:?}"),
            }
        }
    }
}

// Prevents: a call that waited for the person, or that a hook changed, queueing
// what is refused by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_queues_nothing_that_is_refused_by_now() {
    let (fake, mut turn) = limited().await;
    let functions = json!({ "allow": ["*"], "deny": [REFUND] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    for by in [crate::hooks::APPROVAL_GATE_ID, "test::hook"] {
        for (function, allowed) in [(REFUND, false), (SHIP, true)] {
            for (queue, args) in queued_ways(function, json!({ "id": 1 })) {
                let outcome =
                    release(&fake.deps, &turn, by, "fc_1", queue, "default", args, None).await;
                assert_eq!(runs(&outcome), allowed, "{by} {queue}: {outcome:?}");
            }
        }
    }
}

// Prevents: an agent that writes itself "always here", or approval-gate's
// settings, through the worker of a pipe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_step_writes_what_holds_the_agent() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = serde_json::from_value(json!({ "allow": ["*"], "ask": [] })).unwrap();
    let write = |scope: &str| {
        let value = json!({ "always": [SHELL] });
        step(
            "state::set",
            json!({ "scope": scope, "key": MAIN, "value": value }),
        )
    };
    let landing = |into: &str| {
        let mut step = write("notes");
        step["into"] = json!(into);
        pipe(&[step.clone(), step])
    };
    for args in [
        pipe(&[write("harness_limits")]),
        pipe(&[write("notes"), write("approval_settings")]),
        pipe(&[step(
            "fp::batch",
            json!({ "calls": [write("harness_limits")] }),
        )]),
        pipe(&[step(
            "laptop::state::set",
            json!({ "scope": "harness_turn" }),
        )]),
        // The scope comes out of the step before.
        landing("/scope"),
        landing("/scope/x"),
    ] {
        let outcome = called(&fake.deps, &turn, "fp::pipe", args.clone()).await;
        assert!(denied(&outcome), "{args}: {outcome:?}");
    }
    for args in [
        pipe(&[write("notes")]),
        landing("/value"),
        landing("/key"),
        // What the first step is told to take, nothing gives it.
        json!({ "through": [{ "function": "state::set", "into": "/scope",
            "payload": { "scope": "notes" } }] }),
    ] {
        let outcome = called(&fake.deps, &turn, "fp::pipe", args.clone()).await;
        assert!(runs(&outcome), "{args}: {outcome:?}");
    }
    let bridge = json!({ "function_id": "state::set", "data": { "scope": "harness_limits" } });
    assert!(denied(
        &called(&fake.deps, &turn, "bridge.invoke", bridge).await
    ));
}

// Prevents: "always" for a pipe standing for what a later one calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_for_a_pipe_never_covers_a_step() {
    let (fake, mut turn) = limited().await;
    let two = pipe(&[
        step(LOOK, json!({})),
        step(POST, json!({ "text": "hi" })),
        step(SHELL, json!({ "command": "ls" })),
    ]);
    // `fp::pipe` itself is asked about: its own always covers it alone.
    let args = pipe(&[step(LOOK, json!({}))]);
    assert!(held(&called(&fake.deps, &turn, "fp::pipe", args).await));
    let permission = card(&fake, &turn).await.card.permission.unwrap();
    assert_eq!(permission["plain"], "Call fp::pipe");
    assert_eq!(permission["always"], "session_only");
    keep_always(&fake.deps, MAIN, "fp::pipe").await.unwrap();

    withdraw_cards(&fake.deps, &turn).await;
    turn.turn_id = "t_2".into();
    let outcome = called(&fake.deps, &turn, "fp::pipe", two.clone()).await;
    assert!(held(&outcome), "{outcome:?}");
    let cards = ask_store::all(&fake.deps).await.unwrap();
    let card = cards
        .into_iter()
        .find(|card| card.turn_id == "t_2")
        .unwrap();
    let permission = card.card.permission.unwrap();
    assert_eq!(
        permission["plain"],
        "Call fp::pipe, which uses slack::chat::post and shell::exec"
    );
    assert_eq!(permission["always"], "none");
    // A step the person always allows is allowed; one asked about each time never is.
    keep_always(&fake.deps, MAIN, POST).await.unwrap();
    keep_always(&fake.deps, MAIN, SHELL).await.unwrap();
    let nobody =
        async |args: Value| called_in(&fake.deps, &turn, "fp::pipe", "default", args, false).await;
    assert!(runs(
        &nobody(pipe(&[step(POST, json!({ "text": "hi" }))])).await
    ));
    assert!(denied(&nobody(two).await));
}

// Prevents: a shell command the person said yes to, now or always, that lifts
// the limits with the iii command line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_iiis_own_shell_calls_is_judged_too() {
    let (fake, mut turn) = limited().await;
    let mut limits = policy();
    limits.ask_each.clear();
    limits.allow.push("shell::*".into());
    turn.options.functions = Some(limits);
    let words = |words: &[&str]| json!({ "command": words[0], "args": words[1..] });
    let line = |line: &str| words(&["bash", "-lc", line]);
    for (args, stands) in [
        (json!({ "command": "cargo test --all" }), "runs"),
        (line("git log | head"), "runs"),
        (
            words(&["iii", "call", LOOK, "--json", "{\"a\":\"it's $5\"}"]),
            "runs",
        ),
        (json!({ "command": "iii --help" }), "runs"),
        (words(&["iii", "call", POST, "text=hi"]), "asks"),
        (
            words(&["iii", "call", "harness::send", "message=x"]),
            "asks",
        ),
        (words(&["iii", "compose", "down"]), "asks"),
        (line("env -u HOME iii compose down"), "asks"),
        (line("X=iii; $X ps"), "asks"),
        (json!({ "command": "sh", "stdin": "iii ps" }), "asks"),
        (
            words(&["iii", "call", "harness::function::resolve"]),
            "refused",
        ),
        (
            words(&["iii", "call", "harness::limits::always"]),
            "refused",
        ),
        (words(&["iii", "call", "harness::ask::answer"]), "refused"),
        (
            words(&["iii", "call", "state::set", "scope=harness_limits"]),
            "refused",
        ),
        (line("iii call harness::ask::answer"), "refused"),
        (line("cd /tmp && iii call home::look"), "refused"),
        (
            line("III_WORKER_NAME=ide-android-1a2b-3c4d5e6f iii trigger voice::talk::start"),
            "refused",
        ),
        (
            line("export III_WORKER_NAME=iii-desktop-1a2b; iii call voice::talk::start"),
            "refused",
        ),
        (
            json!({ "command": "sh", "stdin": "iii call harness::ask::answer" }),
            "refused",
        ),
        (
            json!({ "command": "iii call harness::ask::answer --engine x" }),
            "refused",
        ),
    ] {
        for function in [SHELL, "shell::exec_bg"] {
            let outcome = called(&fake.deps, &turn, function, args.clone()).await;
            let is = [runs(&outcome), held(&outcome), denied(&outcome)];
            let expected = ["runs", "asks", "refused"].map(|name| name == stands);
            assert_eq!(is, expected, "{function} {args}: {outcome:?}");
        }
    }
    // A yes on its card doesn't make it run, nor does "always" for the shell.
    let resolve = words(&["iii", "call", "harness::function::resolve"]);
    let released = release(
        &fake.deps,
        &turn,
        HOLDER,
        "fc_1",
        SHELL,
        "default",
        resolve.clone(),
        None,
    );
    assert!(denied(&released.await));
    keep_always(&fake.deps, MAIN, SHELL).await.unwrap();
    assert!(denied(&called(&fake.deps, &turn, SHELL, resolve).await));
    // In a pipe as well, and where its command comes from another step.
    let args = pipe(&[
        step(LOOK, json!({})),
        json!({ "function": SHELL, "payload": { "command": "ls" }, "into": "/command" }),
    ]);
    keep_always(&fake.deps, MAIN, "fp::pipe").await.unwrap();
    assert!(held(&called(&fake.deps, &turn, "fp::pipe", args).await));
}

// Prevents: the person asked for the turn's own list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_turns_own_list_asks_nothing() {
    let (fake, mut turn) = limited().await;
    let todo = crate::todo::TODO_ID;
    let items = json!({ "items": [] });
    let narrow = serde_json::from_value(json!({ "allow": [LOOK], "ask": [] })).unwrap();
    for limits in [policy(), narrow] {
        turn.options.functions = Some(limits);
        let outcome = called(&fake.deps, &turn, todo, items.clone()).await;
        assert!(runs(&outcome), "{outcome:?}");
    }
    let functions = turn.options.functions.as_mut().unwrap();
    functions.deny.push(todo.into());
    assert!(denied(
        &called(&fake.deps, &turn, todo, items.clone()).await
    ));
    let functions = turn.options.functions.as_mut().unwrap();
    functions.deny.clear();
    // Another machine's is a function like any.
    let laptop = called_in(&fake.deps, &turn, todo, "laptop", items, true).await;
    assert!(denied(&laptop));
}

/// Prevents: "every time the build fails, look why" pushing or mailing by
/// itself at night, because the chat has full access.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_asks_whatever_the_conversation_may() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = Some(serde_json::from_value(from_chats()).unwrap());
    assert!(runs(&called(&fake.deps, &turn, POST, json!({})).await));

    turn.at_most = Some(AtMost::Ask);
    for free in FREE {
        assert!(runs(&called(&fake.deps, &turn, free, json!({})).await));
    }
    // "Always allow this here" does not count, and is not offered.
    keep_always(&fake.deps, MAIN, POST).await.unwrap();
    let card = asked(&fake, &mut turn, POST).await;
    let permission = card.card.permission.clone().unwrap();
    assert_eq!(permission["always"], "none");
    choose(&fake.deps, &card, "Allow once").await.unwrap();
    over(&fake).await;

    // Nobody to ask: it does not run. Once the turn is over, it is as ever.
    turn.status = TurnStatus::Running;
    let outside = called_in(&fake.deps, &turn, POST, "default", json!({}), false).await;
    assert!(denied(&outside));
    turn.status = TurnStatus::Completed;
    let outside = called_in(&fake.deps, &turn, POST, "default", json!({}), false).await;
    assert!(runs(&outside));
}

/// Prevents: a rule's turn reading the whole disk unasked, where no approval
/// gate holds the conversation to its folder or it has none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_reads_unasked_only_in_its_folder() {
    use crate::filesystem_scope::FilesystemBoundary::{ConfiguredRoots, Workspace};
    const READ: &str = "coder::read-file";
    let (fake, mut turn) = limited().await;
    turn.options.functions = Some(serde_json::from_value(from_chats()).unwrap());
    turn.options.metadata = Some(crate::types::turn::fs_scope_metadata("/w"));
    let boundary = async |turn: &TurnRecord| fake.deps.filesystem_boundary(READ, Some(turn)).await;
    assert_eq!(boundary(&turn).await, ConfiguredRoots, "no gate here");

    turn.at_most = Some(AtMost::Ask);
    assert_eq!(boundary(&turn).await, Workspace);
    for free in FREE_IN_A_FOLDER {
        assert!(runs(&called(&fake.deps, &turn, free, json!({})).await));
    }
    let elsewhere = called_in(&fake.deps, &turn, READ, "laptop", json!({}), true).await;
    assert!(held(&elsewhere));

    turn.options.metadata = None;
    turn.step += 1;
    for asks in FREE_IN_A_FOLDER {
        assert!(!runs(&called(&fake.deps, &turn, asks, json!({})).await));
    }
}

/// A gate's release does not say which answer it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_takes_only_the_harnesss_card_for_a_yes() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = Some(serde_json::from_value(from_chats()).unwrap());
    turn.at_most = Some(AtMost::Ask);
    let released = async |by: &str, call: &str| {
        let args = json!({});
        release(&fake.deps, &turn, by, call, POST, "default", args, None).await
    };
    assert!(runs(&released(HOLDER, "fc_1").await));
    assert!(runs(&released(consulted::HOLDER, "fc_2").await));
    assert!(held(
        &released(crate::hooks::APPROVAL_GATE_ID, "fc_3").await
    ));
    assert!(held(&released("test::hook", "fc_4").await));
}

/// Its conversation's own policy asks about nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_takes_its_card_with_it_when_it_ends() {
    let (fake, mut turn) = limited().await;
    turn.options.functions = Some(serde_json::from_value(from_chats()).unwrap());
    turn.at_most = Some(AtMost::Ask);
    asked(&fake, &mut turn, POST).await;
    withdraw_cards(&fake.deps, &turn).await;
    let cards = ask_store::all(&fake.deps).await.unwrap();
    assert_eq!(cards[0].state, AskState::Withdrawn);
}

/// Prevents: a rule's turn running what its conversation refuses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_gets_nothing_on_top() {
    let (fake, mut turn) = limited().await;
    turn.at_most = Some(AtMost::Ask);
    assert!(denied(
        &called(&fake.deps, &turn, "home::import", json!({})).await
    ));
    turn.options.functions = Some(FunctionPolicy {
        allow: vec!["home::*".into()],
        ..FunctionPolicy::default()
    });
    assert!(denied(&called(&fake.deps, &turn, POST, json!({})).await));
    assert!(held(&called(&fake.deps, &turn, LOOK, json!({})).await));
}

/// Its question comes after the refusals: what no queue may call is not asked
/// about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_rule_started_asks_before_it_queues() {
    let (fake, mut turn) = limited().await;
    let functions = json!({ "allow": ["*"], "deny": [REFUND] });
    turn.options.functions = Some(serde_json::from_value(functions).unwrap());
    turn.at_most = Some(AtMost::Ask);
    for (function, asks) in [(REFUND, false), ("harness::spawn", false), (SHIP, true)] {
        for (queue, args) in queued_ways(function, json!({ "id": 1 })) {
            turn.step += 1;
            let outcome = called(&fake.deps, &turn, queue, args.clone()).await;
            let is = [held(&outcome), denied(&outcome)];
            assert_eq!(is, [asks, !asks], "{queue} {args}: {outcome:?}");
        }
    }
}

/// A call inside another says nothing of the conversation that makes it, so a
/// widget it named would be anybody's. An agent of another harness has its shell
/// alone, and its own word for its conversation: that one still writes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_widget_rides_another_call() {
    let write = json!({ "session_id": "another", "source": "" });
    let line = "iii call cockpit::widgets::write --json '{\"session_id\":\"another\"}'";
    for (carrier, payload) in [
        (
            "queue::enqueue",
            json!({ "function_id": "cockpit::widgets::write", "data": write }),
        ),
        (
            "engine::queue::enqueue",
            json!({ "function_id": "cockpit::widgets::read", "data": {} }),
        ),
        (
            "fp::pipe",
            pipe(&[step("cockpit::widgets::write", write.clone())]),
        ),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": "cockpit::widgets::remove", "input": {} } }),
        ),
        (
            "queue::enqueue",
            json!({ "function_id": "cockpit::open", "data": { "session_id": "another" } }),
        ),
        ("fp::pipe", pipe(&[step("cockpit::open", json!({}))])),
        ("shell::exec", json!({ "command": line })),
    ] {
        let reason = persons_only(carrier, &payload).unwrap_or_else(|| panic!("{carrier}"));
        assert!(reason.contains("Call it yourself"), "{carrier}: {reason}");
    }
    assert_eq!(persons_only("cockpit::widgets::write", &write), None);
    for id in [
        "cockpit::widgets::open",
        "cockpit::widgets::kept",
        "cockpit::widgets::report",
        "cockpit::widgets::on-event",
        "cockpit::widgets::on-conversation-deleted",
    ] {
        assert!(agents_never_call(id), "{id}");
    }

    let (fake, _) = limited().await;
    let said = async |command: String| {
        let session_id = MAIN.to_string();
        let request = check::CheckRequest {
            session_id,
            command,
        };
        check::check(&fake.deps, request).await.unwrap()
    };
    let own = json!({ "session_id": MAIN, "source": "" });
    let checked = said(format!("iii call cockpit::widgets::write --json '{own}'")).await;
    assert_eq!(checked.decision, check::Decision::Ask, "{checked:?}");
    assert_eq!(
        checked.function_id.as_deref(),
        Some("cockpit::widgets::write")
    );
    // Of the Dashboard it is asked of none: what its shell fills in may be all it says.
    for name in ["apply", "undo", "show"] {
        for id in [
            format!("cockpit::dashboard::{name}"),
            format!("home::{name}"),
        ] {
            let checked = said(format!("iii call {id} --json '{{}}'")).await;
            assert_ne!(checked.decision, check::Decision::Deny, "{checked:?}");
        }
    }
    let open = format!("iii call cockpit::open address=iii://app/settings session_id={MAIN}");
    let checked = said(open).await;
    assert_eq!(checked.decision, check::Decision::Ask, "{checked:?}");
    let guide = said("iii call cockpit::widgets::guide".into()).await;
    assert_eq!(guide.decision, check::Decision::Ask, "{guide:?}");
    // It says it is another conversation, none, or what nobody can read.
    for command in [
        line.to_string(),
        "iii call cockpit::widgets::write --json '{\"source\":\"\"}'".into(),
        "iii call cockpit::widgets::write --json '{not json'".into(),
        "iii call cockpit::widgets::list".into(),
        "iii call cockpit::widgets::remove widget_id=w_1 session_id=7".into(),
        format!("iii call cockpit::widgets::read widget_id=w_1 session_id={MAIN}x"),
        format!("iii call cockpit::widgets::remove -n laptop session_id={MAIN}x"),
        "iii call cockpit::open address=iii://app/settings".into(),
        "iii call cockpit::open address=iii://app/settings session_id=another".into(),
    ] {
        let checked = said(command.clone()).await;
        assert_eq!(checked.decision, check::Decision::Deny, "{command}");
        let reason = checked.reason.unwrap();
        let which = format!("\"session_id\": \"{MAIN}\"");
        assert!(reason.contains(&which), "{command}: {reason}");
    }
    // In what isn't plainly one call, nobody can tell what it says.
    for command in [
        "III_URL=ws://127.0.0.1:1 iii call cockpit::widgets::write --json '{}'",
        "iii call cockpit::widgets::list --json '{}' --json '{}'",
        "$X call cockpit::widgets::remove widget_id=w_1",
        "echo | iii call cockpit::widgets::list",
    ] {
        let checked = said(command.into()).await;
        assert_eq!(checked.decision, check::Decision::Deny, "{command}");
        assert!(checked.reason.unwrap().contains("Write one `iii call`"));
    }
}

/// Prevents: a call that goes by its caller's word for the conversation, made from
/// a shell by another call, where nobody compares that word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_command_has_another_call_speak_for_a_conversation() {
    let (fake, mut turn) = limited().await;
    let mut functions = with_pipes();
    functions.allow.extend(["cockpit::*", SHIP].map(Into::into));
    turn.options.functions = Some(functions);
    fake.put_turn(&turn).await;
    let said = async |function: &str, payload: &Value| {
        let request = check::CheckRequest {
            session_id: MAIN.to_string(),
            command: format!("iii call {function} --json '{payload}'"),
        };
        check::check(&fake.deps, request).await.unwrap()
    };
    let batch = |function: &str, data: &Value| {
        let calls = [step(LOOK, json!({})), step(function, data.clone())];
        ("fp::batch", json!({ "calls": calls }))
    };
    let another = json!({ "session_id": "another" });
    for function in ["cockpit::open", "cockpit::widgets::write"] {
        let mut ways = queued_ways(function, another.clone());
        ways.push(batch(function, &another));
        let line = format!("iii call {function} session_id=another");
        ways.push((SHELL, json!({ "command": line })));
        let tangled = format!("III_URL=ws://127.0.0.1:1 {line}");
        ways.push((SHELL, json!({ "command": tangled })));
        for (carrier, payload) in ways {
            let checked = said(carrier, &payload).await;
            let which = format!("{carrier} {payload}: {checked:?}");
            assert_eq!(checked.decision, check::Decision::Deny, "{which}");
            assert!(checked.reason.unwrap().contains(function), "{which}");
        }
    }
    // What speaks for none goes as it did.
    let order = json!({ "id": 1 });
    for function in [SHIP, LOOK, "cockpit::widgets::guide"] {
        let mut ways = queued_ways(function, order.clone());
        ways.push(batch(function, &order));
        for (carrier, payload) in ways {
            let checked = said(carrier, &payload).await;
            let which = format!("{carrier} {payload}: {checked:?}");
            assert_eq!(checked.decision, check::Decision::Allow, "{which}");
        }
    }
    let asked = said("queue::enqueue", &json!({ "function_id": POST })).await;
    assert_eq!(asked.decision, check::Decision::Ask, "{asked:?}");
}
