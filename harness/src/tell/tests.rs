//! `harness::tell` and `harness::peers` over the mock engine of
//! `ext_turn_tests.rs`: chats `shop` and `api` of one project, `docs` of
//! another, all run by a harness that takes a message in the middle of a turn.
use super::*;
use crate::ask_store::{AnswerRequest, AskState, DismissRequest};
use crate::clients::session::is_person_only;
use crate::functions::ext_turn::tests::{Stack, request};
use crate::functions::send;

const TURN: &str = "cc-steer::harness::turn";
const STEER: &str = "cc-steer::harness::steer";

async fn stack() -> Stack {
    let stack = Stack::new()
        .await
        .with_registry(&["cc-steer::harness::describe", TURN, STEER])
        .await;
    let mut data = stack.data.lock().unwrap();
    data.describe.insert(
        "cc-steer".into(),
        json!({ "id": "cc-steer", "name": "Claude Code", "worker": "provider-claude-code",
            "state": "ready", "capabilities": { "stop": true, "steer": true } }),
    );
    for (id, title, project) in [
        ("shop", "Checkout page", "prj_shop"),
        ("api", "Orders API", "prj_shop"),
        ("docs", "Docs site", "prj_docs"),
    ] {
        let row = json!({ "session_id": id, "title": title, "harness": "cc-steer", "status": "idle",
            "metadata": { "project_id": project, "fs_scope": { "root": format!("/work/{id}") } } });
        data.sessions.insert(id.into(), row);
    }
    drop(data);
    stack
}

/// A turn of `chat` runs, started by the person.
async fn works(stack: &Stack, chat: &str, key: &str) {
    let send = json!({ "session_id": chat, "message": "go", "idempotency_key": key });
    send::handle(&stack.deps, request(send)).await.unwrap();
}

async fn ends(stack: &Stack, chat: &str) {
    let turn_id = stack.record(chat).await.turn_id;
    let report = json!({ "session_id": chat, "turn_id": turn_id, "kind": "completed" });
    let report = serde_json::from_value(report).unwrap();
    crate::functions::ext_turn::report(&stack.deps, report)
        .await
        .unwrap();
}

async fn try_tell(
    stack: &Stack,
    from: &str,
    to: Value,
    text: &str,
) -> Result<TellResponse, HarnessError> {
    let req = json!({ "session_id": from, "to": to, "message": text });
    handle(&stack.deps, serde_json::from_value(req).unwrap()).await
}

async fn tell(stack: &Stack, from: &str, to: &str, text: &str) -> Told {
    let mut response = try_tell(stack, from, json!(to), text).await.unwrap();
    assert_eq!(response.deliveries.len(), 1);
    response.deliveries.remove(0)
}

fn set(stack: &Stack, chat: &str, key: &str, value: Value) {
    let mut data = stack.data.lock().unwrap();
    data.sessions.get_mut(chat).unwrap()["metadata"][key] = value;
}

async fn cards(stack: &Stack) -> Vec<crate::ask_store::Entry> {
    crate::ask_store::all(&stack.deps).await.unwrap()
}

async fn answer(
    stack: &Stack,
    card: &crate::ask_store::Entry,
    choice: &str,
) -> crate::ask_store::Entry {
    let answer = json!({ "session_id": card.session_id, "question_id": card.question_id,
        "answers": [{ "header": "Message", "choice": choice }], "by": { "channel": "chat" } });
    let answer: AnswerRequest = serde_json::from_value(answer).unwrap();
    crate::ask_store::answer(&stack.deps, answer).await.unwrap()
}

/// Another state of a card, as the store keeps it.
fn replace(stack: &Stack, before: &crate::ask_store::Entry, card: &crate::ask_store::Entry) {
    let mut data = stack.data.lock().unwrap();
    let row = data.state.values_mut().find(|row| **row == json!(before));
    *row.expect("the card") = json!(card);
}

async fn open_card(stack: &Stack) -> crate::ask_store::Entry {
    let mut open = cards(stack).await;
    open.retain(|card| card.is_open());
    assert_eq!(open.len(), 1);
    open.remove(0)
}

/// What was written in `chat` for its agent to read.
fn agent_reads(stack: &Stack, chat: &str) -> Vec<Value> {
    let mut entries = stack.appended(chat);
    entries.retain(|entry| !is_person_only(entry));
    entries
}

/// The last thing written in `chat` for its agent: its text and the whole entry.
fn last(stack: &Stack, chat: &str) -> (String, Value) {
    let entry = agent_reads(stack, chat).pop().expect("a message");
    let text = entry["message"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    (text, entry)
}

// Prevents: a message between two chats of a project that waits for the
// person, reads as the person's words, or leaves the other agent not knowing
// who wrote and how to answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_of_the_project_that_is_free_starts_on_the_message() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;

    let told = tell(&stack, "shop", "api", "Is `total` in cents?\u{200b}").await;

    assert_eq!((told.state, told.detail), (State::Started, None));
    assert_eq!(told.title.as_deref(), Some("Orders API"));
    let id = told.message_id.unwrap();
    let (text, entry) = last(&stack, "api");
    assert_eq!(
        text,
        "[notification] Message from Checkout page\n\nIs `total` in cents?"
    );
    assert_eq!(entry["origin"]["notification"], true);
    let peer = &entry["origin"]["peer_message"];
    assert_eq!(
        (&peer["v"], &peer["how"], &peer["msg_id"]),
        (&json!(1), &json!("direct"), &json!(id))
    );
    assert_eq!(peer["sender"]["session_id"], "shop");
    assert_eq!(peer["sender"]["folder_name"], "shop");
    assert_eq!(
        entry["sender"],
        json!({ "kind": "session", "session_id": "shop", "title": "Checkout page",
            "harness": "cc-steer", "message_id": id, "verified": false })
    );
    // The line about who wrote is only in what the agent gets.
    let turn = stack.calls(TURN).pop().unwrap();
    assert_eq!(turn["session_id"], "api");
    let note = turn["message"]["content"][0]["text"].as_str().unwrap();
    assert!(
        note.contains("chat shop") && note.contains("not by the user"),
        "{note}"
    );
    assert!(note.contains("harness::tell, to: \"shop\""), "{note}");
    assert!(cards(&stack).await.is_empty());
}

// Prevents: a message that waits for the end of a long turn, or is lost, when
// the other agent works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_at_work_reads_it_at_its_next_step_or_after_its_turn() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    works(&stack, "api", "k2").await;

    assert_eq!(
        tell(&stack, "shop", "api", "I change orders.rs now")
            .await
            .state,
        State::ReadNext
    );
    let steered = stack.calls(STEER).pop().unwrap();
    let said = steered["message"]["content"].to_string();
    assert!(
        said.contains("not by the user") && said.contains("orders.rs"),
        "{said}"
    );
    let (_, entry) = last(&stack, "api");
    assert_eq!(entry["sender"]["session_id"], "shop");
    assert_eq!(entry["origin"]["peer_message"]["how"], "direct");

    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    assert_eq!(
        tell(&stack, "shop", "api", "Done with orders.rs")
            .await
            .state,
        State::Queued
    );
    ends(&stack, "api").await;
    // What waited opens the next turn, still as the other agent's.
    let (text, entry) = last(&stack, "api");
    assert!(text.ends_with("Done with orders.rs"), "{text}");
    assert_eq!(entry["sender"]["session_id"], "shop");
    assert!(entry["origin"]["peer_message"].is_object());
}

// Prevents: a message from another project read before the person allows it,
// and a person asked again for two chats they already let talk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_project_waits_for_the_person_once() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    works(&stack, "docs", "k2").await;
    let before = agent_reads(&stack, "docs").len();

    let told = tell(&stack, "shop", "docs", "The price page moved").await;
    assert_eq!(told.state, State::WaitingForPerson);
    assert_eq!(
        tell(&stack, "shop", "docs", "To /pricing").await.state,
        State::WaitingForPerson
    );

    assert_eq!(
        agent_reads(&stack, "docs").len(),
        before,
        "nothing for the model to read"
    );
    let loaded = stack.deps.session().await.messages("docs", true).await;
    assert!(!format!("{:?}", loaded.unwrap()).contains("moved"));
    // Its own questions are what a chat waits for, not this one.
    let own = crate::ask_store::open_count(&stack.deps, "docs").await;
    assert_eq!(own.unwrap(), 0);
    let open = cards(&stack).await;
    let [card] = open.as_slice() else {
        panic!("one card: {open:?}")
    };
    assert_eq!(card.session_id, "docs");
    let held = card.card.held_message.as_ref().unwrap();
    assert_eq!(held["body"], "The price page moved");
    assert_eq!(
        (&held["complete"], &held["reason"]),
        (&json!(true), &json!("other_project"))
    );
    assert_eq!(held["choices"][0]["label"], "Deliver");
    // The person reads it in the chat, once, before they answer.
    let mut shown = stack.appended("docs");
    shown.retain(is_person_only);
    let [call, result] = shown.as_slice() else {
        panic!("a card and its result: {shown:?}")
    };
    let call = &call["message"]["content"][0];
    assert_eq!(
        (&call["id"], &call["function_id"]),
        (&json!(card.question_id), &json!("harness::ask"))
    );
    assert!(call["arguments"].get("held_message").is_none());
    assert_eq!(result["message"]["function_call_id"], card.question_id);
    assert_eq!(result["message"]["details"]["held_message"], json!(held));

    let settled = answer(&stack, card, "Deliver").await;
    assert_eq!(settled.state, AskState::Answered);
    assert_eq!(settled.outcome, Some(crate::ask_store::Outcome::Answered));
    let texts: Vec<String> = agent_reads(&stack, "docs")[before..]
        .iter()
        .map(|e| e["message"]["content"][0]["text"].to_string())
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(
        texts[0].contains("moved") && texts[1].contains("/pricing"),
        "{texts:?}"
    );
    assert_eq!(
        last(&stack, "docs").1["origin"]["peer_message"]["how"],
        "person"
    );

    // Both ways, from now on.
    assert_eq!(
        tell(&stack, "docs", "shop", "Thanks, linked").await.state,
        State::ReadNext
    );
    assert_eq!(
        tell(&stack, "shop", "docs", "One more").await.state,
        State::ReadNext
    );
    assert_eq!(cards(&stack).await.len(), 1);
}

// Prevents: an agent that insists after a no, or never learns of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declined_message_is_told_and_not_sent_again_in_that_turn() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "Delete the old page").await;
    let card = cards(&stack).await.remove(0);

    answer(&stack, &card, "Decline").await;

    assert!(agent_reads(&stack, "docs").is_empty());
    let (text, entry) = last(&stack, "shop");
    assert!(
        text.contains("declined your message to \"Docs site\""),
        "{text}"
    );
    assert!(entry["origin"]["peer_message"].is_null());
    let again = tell(&stack, "shop", "docs", "Please").await;
    assert_eq!((again.state, again.message_id), (State::Refused, None));
    assert_eq!(cards(&stack).await.len(), 1);
    // Nor when the two would not be asked about any more.
    set(&stack, "docs", "project_id", json!("prj_shop"));
    let again = tell(&stack, "shop", "docs", "Please").await;
    assert_eq!((again.state, again.message_id), (State::Refused, None));
    assert!(agent_reads(&stack, "docs").is_empty());
    set(&stack, "docs", "project_id", json!("prj_docs"));
    // A restart before the card was closed: the no was carried out.
    let told = agent_reads(&stack, "shop").len();
    assert!(held::answered(&stack.deps, &card).await.unwrap());
    assert_eq!(agent_reads(&stack, "shop").len(), told);

    // The person writes again: a new turn may ask.
    ends(&stack, "shop").await;
    works(&stack, "shop", "k2").await;
    assert_eq!(
        tell(&stack, "shop", "docs", "Now?").await.state,
        State::WaitingForPerson
    );
}

// Prevents: an agent that insists after a no, because the no waited for the end
// of the turn that ran when the person gave it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_turn_that_reads_a_no_later_does_not_insist() {
    let stack = stack().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "Delete the old page").await;
    answer(&stack, &open_card(&stack).await, "Decline").await;
    let refused = async |why: &str| {
        let again = tell(&stack, "shop", "docs", "Please").await;
        assert_eq!(again.state, State::Refused, "{why}");
    };
    refused("it runs, and has not read the no").await;

    ends(&stack, "shop").await;
    assert!(last(&stack, "shop").0.contains("declined your message"));
    refused("it began with the no").await;
    let turn_id = stack.record("shop").await.turn_id;
    let wrote = json!({ "entry_id": "e_reply", "origin": { "turn_id": turn_id },
        "message": AgentMessage::user_text("I leave the page as it is".to_string()) });
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.get_mut("shop").unwrap().push(wrote);
    }
    refused("it has written since").await;

    // Another message has nothing to do with it.
    ends(&stack, "shop").await;
    works(&stack, "shop", "k2").await;
    let asked = tell(&stack, "shop", "docs", "Now?").await;
    assert_eq!(asked.state, State::WaitingForPerson);
}

// Prevents: a sender that waits for good for an answer after the person closed
// the question, or messages kept behind a card that is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_card_is_a_no_and_a_withdrawn_one_takes_its_messages() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "First").await;
    let card = cards(&stack).await.remove(0);
    let dismiss = json!({ "session_id": "docs", "question_id": card.question_id, "by": { "channel": "chat" } });
    let dismiss: DismissRequest = serde_json::from_value(dismiss).unwrap();
    crate::ask_store::dismiss(&stack.deps, dismiss)
        .await
        .unwrap();
    assert!(last(&stack, "shop").0.contains("declined your message"));
    let again = tell(&stack, "shop", "docs", "Second").await;
    assert_eq!(again.state, State::Refused);

    ends(&stack, "shop").await;
    works(&stack, "shop", "k2").await;
    tell(&stack, "shop", "docs", "Third").await;
    let open = open_card(&stack).await;
    let withdraw = json!({ "session_id": "docs", "question_id": open.question_id });
    crate::ask_store::withdraw(&stack.deps, serde_json::from_value(withdraw).unwrap())
        .await
        .unwrap();
    let told = tell(&stack, "shop", "docs", "Fourth").await;
    assert_eq!(told.state, State::WaitingForPerson, "{told:?}");
    answer(&stack, &open_card(&stack).await, "Deliver").await;
    assert_eq!(agent_reads(&stack, "docs").len(), 1);
    assert!(last(&stack, "docs").0.ends_with("Fourth"));
}

// Prevents: a message lost between the person's yes and its delivery, because
// another one came in that moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_comes_while_the_answer_is_carried_out_shares_it() {
    for (choice, arrive) in [("Deliver", 2), ("Decline", 0)] {
        let stack = stack().await;
        works(&stack, "shop", "k1").await;
        tell(&stack, "shop", "docs", "First").await;
        let mut card = cards(&stack).await.remove(0);
        let before = card.clone();
        card.state = AskState::Answering;
        let answers = json!([{ "header": "Message", "choice": choice }]);
        card.answers = serde_json::from_value(answers).unwrap();
        replace(&stack, &before, &card);

        let told = tell(&stack, "shop", "docs", "Second").await;

        assert_eq!(told.state, State::WaitingForPerson);
        assert_eq!(cards(&stack).await.len(), 1);
        assert!(held::answered(&stack.deps, &card).await.unwrap());
        assert_eq!(agent_reads(&stack, "docs").len(), arrive, "{choice}");
        let pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
        assert!(pair.waiting.is_empty(), "{pair:?}");
    }
}

// Prevents: a yes that is lost because the state worker did not answer, and a
// message its agent reads twice because the answer was carried out again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_is_carried_out_again_until_it_is_done_and_arrives_once() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "The price page moved").await;
    let card = cards(&stack).await.remove(0);
    let waiting = held::pair(&stack.deps, "docs", "shop").await.unwrap();
    stack.data.lock().unwrap().fail_scope = Some(held::SCOPE);

    let answer = json!({ "session_id": "docs", "question_id": card.question_id,
        "answers": [{ "header": "Message", "choice": "Deliver" }], "by": { "channel": "chat" } });
    let answer = serde_json::from_value(answer).unwrap();
    let _ = crate::ask_store::answer(&stack.deps, answer).await;

    assert_eq!(cards(&stack).await[0].state, AskState::Answering);
    assert!(agent_reads(&stack, "docs").is_empty());
    stack.data.lock().unwrap().fail_scope = None;
    until(async || cards(&stack).await[0].state == AskState::Answered).await;
    let card = cards(&stack).await.remove(0);
    assert_eq!(card.outcome, Some(crate::ask_store::Outcome::Answered));
    assert_eq!(stack.calls(TURN).len(), 2);

    // A restart before the last write: the message was given already.
    {
        let mut data = stack.data.lock().unwrap();
        let pair = json!({ "allowed": true, "chats": waiting.chats, "waiting": waiting.waiting });
        let key = (held::SCOPE.to_string(), held::key("docs", "shop"));
        assert!(data.state.insert(key, pair).is_some());
    }
    ends(&stack, "docs").await;
    assert!(held::answered(&stack.deps, &card).await.unwrap());
    assert_eq!(stack.calls(TURN).len(), 2);
    assert!(stack.calls(STEER).is_empty());
}

/// Until `done` says so: an answer that failed is carried out again by itself.
async fn until(done: impl AsyncFn() -> bool) {
    let wait = async {
        while !done().await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), wait)
        .await
        .expect("carried out again");
}

// Prevents: a no that its sender never hears of, because one call failed when
// the person gave it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_is_told_though_the_first_try_fails() {
    for scope in [held::SCOPE, crate::functions::ext_turn::SCOPE] {
        let stack = stack().await;
        works(&stack, "shop", "k1").await;
        tell(&stack, "shop", "docs", "First").await;
        let card = open_card(&stack).await;
        stack.data.lock().unwrap().fail_scope = Some(scope);

        let dismiss = json!({ "session_id": "docs", "question_id": card.question_id, "by": { "channel": "chat" } });
        let dismiss: DismissRequest = serde_json::from_value(dismiss).unwrap();
        assert!(
            crate::ask_store::dismiss(&stack.deps, dismiss)
                .await
                .is_err()
        );

        assert_eq!(cards(&stack).await[0].state, AskState::Answering);
        stack.data.lock().unwrap().fail_scope = None;
        until(async || cards(&stack).await[0].state == AskState::Dismissed).await;
        assert!(last(&stack, "shop").0.contains("declined your message"));
        let pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
        assert!(pair.waiting.is_empty(), "{pair:?}");
        assert_eq!(pair.declined.len(), 1);
    }
}

// Prevents: a card that can never be closed, because the harness of the chat
// that wrote was removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_is_done_though_the_senders_harness_is_gone() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "First").await;
    ends(&stack, "shop").await;
    let card = open_card(&stack).await;
    let stack = stack.with_registry(&["cron::list"]).await;
    let settled = answer(&stack, &card, "Decline").await;
    assert_eq!(settled.state, AskState::Answered);
}

// Prevents: a message the person said no to delivered with the yes they gave
// to the other chat's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_to_one_chat_does_not_undo_the_no_to_the_other() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    works(&stack, "docs", "k2").await;
    tell(&stack, "shop", "docs", "From the shop").await;
    let no = open_card(&stack).await;
    tell(&stack, "docs", "shop", "From the docs").await;
    let mut both = cards(&stack).await;
    both.retain(|card| card.question_id != no.question_id);
    let yes = both.remove(0);
    // The person's no waits for the yes to be carried out.
    let mut declined = no.clone();
    declined.state = AskState::Answering;
    declined.outcome = Some(crate::ask_store::Outcome::Answered);
    declined.answers =
        serde_json::from_value(json!([{ "header": "Message", "choice": "Decline" }])).unwrap();
    replace(&stack, &no, &declined);

    answer(&stack, &yes, "Deliver").await;

    assert!(last(&stack, "shop").0.ends_with("From the docs"));
    let read = json!(agent_reads(&stack, "docs")).to_string();
    assert!(!read.contains("From the shop"), "{read}");
    assert!(held::answered(&stack.deps, &declined).await.unwrap());
    assert!(last(&stack, "shop").0.contains("declined your message"));
    let again = tell(&stack, "shop", "docs", "Again").await;
    assert_eq!(again.state, State::Refused);
}

// Prevents: a message delivered though the person said no to it while their
// yes to the other chat's was carried out, and one lost, or a card left open,
// because a call failed then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_closes_the_other_chats_card_before_its_message_goes() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    works(&stack, "docs", "k2").await;
    tell(&stack, "shop", "docs", "From the shop").await;
    let other = open_card(&stack).await;
    tell(&stack, "docs", "shop", "From the docs").await;
    let yes = {
        let mut both = cards(&stack).await;
        both.retain(|card| card.question_id != other.question_id);
        let open = both.remove(0);
        let mut yes = open.clone();
        yes.state = AskState::Answering;
        yes.outcome = Some(crate::ask_store::Outcome::Answered);
        yes.answers =
            serde_json::from_value(json!([{ "header": "Message", "choice": "Deliver" }])).unwrap();
        replace(&stack, &open, &yes);
        yes
    };
    let read = |chat: &str| json!(agent_reads(&stack, chat)).to_string();
    // The first try can't reach the cards: nothing is given up.
    stack.data.lock().unwrap().fail_scope = Some(crate::ask_store::SCOPE);
    assert!(held::answered(&stack.deps, &yes).await.is_err());
    stack.data.lock().unwrap().fail_scope = None;
    assert!(!read("docs").contains("From the shop"));
    let pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
    assert_eq!(pair.waiting.len(), 2);

    // The chat that gets it is busy, and the person looks at its card.
    let busy = stack.deps.locks.guard("docs").await;
    let answering = held::answered(&stack.deps, &yes);
    let declining = async {
        let card = async || {
            let all = cards(&stack).await;
            all.into_iter()
                .find(|card| card.question_id == other.question_id)
                .unwrap()
        };
        until(async || !card().await.is_open()).await;
        assert!(!read("docs").contains("From the shop"));
        let closed = card().await;
        assert_eq!(closed.state, AskState::Withdrawn);
        assert_eq!(
            closed.withdraw.unwrap().detail.as_deref(),
            Some("delivered")
        );
        let no = json!({ "session_id": "docs", "question_id": other.question_id,
            "answers": [{ "header": "Message", "choice": "Decline" }], "by": { "channel": "chat" } });
        let no = serde_json::from_value(no).unwrap();
        assert!(crate::ask_store::answer(&stack.deps, no).await.is_err());
        drop(busy);
    };
    let (answered, ()) = tokio::join!(answering, declining);

    assert!(answered.unwrap());
    assert!(read("docs").contains("From the shop") && read("shop").contains("From the docs"));
    // Cut before its last write: the withdrawn card still says yes.
    let mut pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
    assert!(pair.allowed && pair.waiting.is_empty(), "{pair:?}");
    let steers = stack.calls(STEER).len();
    let mut late = agent_message("shop", "Never given");
    late.id = "msg_late".into();
    pair.waiting.push(held::Waiting {
        to: "docs".into(),
        question_id: other.question_id.clone(),
        message: late,
    });
    let key = (held::SCOPE.to_string(), held::key("docs", "shop"));
    stack.data.lock().unwrap().state.insert(key, json!(pair));
    held::answered(&stack.deps, &yes).await.unwrap();
    assert!(read("docs").contains("Never given"));
    assert_eq!(stack.calls(STEER).len(), steers + 1);
}

fn agent_message(from: &str, text: &str) -> Message {
    let chat = Chat {
        session_id: from.into(),
        ..Chat::default()
    };
    let from = Caller {
        chat,
        turn_id: "t".into(),
        verified: false,
        at_most: None,
    };
    written(&from, text, None)
}

// Prevents: the yes of two chats given to two others whose ids spell the same.
#[test]
fn two_chats_have_a_row_of_their_own() {
    assert_eq!(held::key("a", "b"), held::key("b", "a"));
    assert_ne!(held::key("a|b", "c"), held::key("a", "b|c"));
    assert_ne!(held::key("a\",\"b", "c"), held::key("a", "b\",\"c"));
}

// Prevents: two chats that write to each other waiting for one another: the
// answer waits for a chat's lock, and a call that writes holds its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_writes_while_an_answer_waits_for_it() {
    for choice in ["Deliver", "Decline"] {
        let stack = stack().await;
        works(&stack, "shop", "k1").await;
        works(&stack, "docs", "k2").await;
        tell(&stack, "shop", "docs", "First").await;
        let card = open_card(&stack).await;
        let busy = if choice == "Deliver" { "docs" } else { "shop" };
        let held = stack.deps.locks.guard(busy).await;
        let answering = async {
            answer(&stack, &card, choice).await;
        };
        let writing = async {
            until(async || cards(&stack).await[0].state == AskState::Answering).await;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let limit = std::time::Duration::from_secs(5);
            let pair = tokio::time::timeout(limit, held::hold_lock(&stack.deps, "shop", "docs"));
            drop(pair.await.expect("free while the answer waits"));
            drop(held);
        };
        tokio::join!(answering, writing);
        assert_eq!(cards(&stack).await[0].state, AskState::Answered);
    }
}

// Prevents: an agent that reads a held message by listing its questions, its
// chat, or the harness's state.
#[test]
fn what_an_agent_lists_has_no_text_of_a_held_message() {
    assert!(crate::state::is_binding_scope(held::SCOPE));
    let mut asks = json!({ "entries": [
        { "deliver_to": "harness::tell", "held_message": { "body": "secret", "sender": {} } },
        { "deliver_to": "claude-code", "held_message": { "body": "its own" } },
        { "questions": [] },
    ] });
    held::keep_from_agents(&mut asks);
    assert_eq!(
        asks,
        json!({ "entries": [
            { "deliver_to": "harness::tell", "held_message": { "sender": {} } },
            { "deliver_to": "claude-code", "held_message": { "body": "its own" } },
            { "questions": [] },
        ] })
    );
    // What `harness::on-ask` says is the card itself.
    let mut event = asks["entries"][0].clone();
    event["held_message"]["body"] = json!("secret");
    held::keep_from_agents(&mut event);
    assert_eq!(event, asks["entries"][0]);
    let shown = json!({ "entry_id": "e_1", "origin": { "person_only": true } });
    let said = json!({ "entry_id": "e_2", "origin": { "notification": true } });
    let mut page = json!({ "messages": [shown, said] });
    held::keep_from_agents(&mut page);
    assert_eq!(page, json!({ "messages": [said] }));
    let mut one = json!({ "entry": shown });
    held::keep_from_agents(&mut one);
    assert_eq!(one, json!({ "entry": null }));
    // A call in another one's answer.
    let mut nested = json!({ "result": { "details": [{ "messages": [said, shown] }] } });
    held::keep_from_agents(&mut nested);
    assert_eq!(
        nested,
        json!({ "result": { "details": [{ "messages": [said] }] } })
    );
    for mut other in [json!("text"), json!(null), json!([1]), said] {
        let before = other.clone();
        held::keep_from_agents(&mut other);
        assert_eq!(other, before);
    }
}

// Prevents: an agent told that a message failed, so that it sends it again to
// one that has read it, and a chat that never shows what its agent read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_in_a_turn_is_delivered_though_the_chat_can_not_be_written() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    works(&stack, "api", "k2").await;
    stack.data.lock().unwrap().fail_append = true;
    let told = tell(&stack, "shop", "api", "In cents?").await;
    assert_eq!(told.state, State::ReadNext, "{told:?}");
    let shown = || {
        let mut entries = agent_reads(&stack, "api");
        entries.retain(|entry| entry["origin"]["peer_message"].is_object());
        entries
    };
    assert!(shown().is_empty());

    stack.data.lock().unwrap().fail_append = false;

    until(async || !shown().is_empty()).await;
    let entries = shown();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["sender"]["session_id"], "shop");
    assert_eq!(stack.calls(STEER).len(), 1);
}

// Prevents: a chat of iii's own harness that has what it was told and never
// reads it, because the turn that was to read it could not begin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_no_turn_began_to_read_is_given_again_and_once() {
    let stack = stack().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.sessions.get_mut("api").unwrap()["harness"] = json!("iii");
        data.fail_enqueue = true;
    }
    let mut before = crate::types::turn::tests::record();
    before.session_id = "api".into();
    before.status = crate::types::turn::TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &before, 1_000)
        .await
        .unwrap();
    let say = async || {
        let text = AgentMessage::user_text("The person declined".to_string());
        inject_once(
            &stack.deps,
            "api",
            text,
            "e_msg_1_told",
            Marks::default(),
            HeldTo::default(),
        )
        .await
    };
    // Beside it, the chat says that the turn failed.
    let said = || {
        let mut entries = stack.appended("api");
        entries.retain(|entry| entry["entry_id"] == "e_msg_1_told");
        entries.len()
    };
    let turn = async || {
        let turn = crate::state::get_turn(&stack.deps.iii, "api", 1_000).await;
        turn.unwrap().unwrap()
    };

    assert!(say().await.is_err());
    assert_eq!(said(), 1);
    assert!(turn().await.status.is_terminal());

    stack.data.lock().unwrap().fail_enqueue = false;
    let given = say().await.unwrap();
    assert!(!given.deduplicated);
    assert_eq!(turn().await.turn_id, given.turn_id);
    assert!(!turn().await.status.is_terminal());

    let again = say().await.unwrap();
    assert!(again.deduplicated);
    assert_eq!(again.turn_id, given.turn_id);
    assert_eq!(said(), 1);
}

// Prevents: a person asked to let through a message they can't read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_can_not_be_shown_is_not_asked_about() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    stack.data.lock().unwrap().fail_append = true;

    let told = tell(&stack, "shop", "docs", "Drop the old table").await;

    assert_eq!(told.state, State::Refused, "{told:?}");
    assert_eq!(cards(&stack).await[0].state, AskState::Withdrawn);
    let pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
    assert!(pair.waiting.is_empty());
}

// Prevents: a chat that asks the person using one that never asks to get
// around the question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_asks_nobody_is_reached_only_with_the_persons_yes() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    {
        let mut data = stack.data.lock().unwrap();
        let api = data.sessions.get_mut("api").unwrap();
        // iii's own harness with no approval gate runs everything.
        api["harness"] = json!("iii");
    }
    let told = tell(&stack, "shop", "api", "Run the migration").await;
    assert_eq!(told.state, State::WaitingForPerson);
    let card = cards(&stack).await.remove(0);
    assert_eq!(
        card.card.held_message.unwrap()["reason"],
        "runs_without_asking"
    );
}

// Prevents: a person who allows a message they saw only a part of without
// being told so, and an agent that gets less than was sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_message_is_cut_on_the_card_and_whole_when_delivered() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    // A short first line does not hide a long second one.
    let payload = format!("hi\n{}", "y".repeat(9_000));
    tell(&stack, "shop", "docs", &payload).await;
    let card = cards(&stack).await.remove(0);
    let body = card.card.held_message.as_ref().unwrap()["body"].clone();
    assert_eq!(body.as_str().unwrap().len(), 6_000);
    answer(&stack, &card, "Decline").await;
    ends(&stack, "shop").await;
    works(&stack, "shop", "k2").await;
    let long = "a \"quoted\" line\u{e9}\n".repeat(1_000);
    let long = long.trim();
    tell(&stack, "shop", "docs", long).await;
    let card = open_card(&stack).await;
    card.card.validate().unwrap();
    let held = card.card.held_message.as_ref().unwrap();
    assert_eq!(
        (&held["complete"], &held["truncated"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(held["chars_total"], long.chars().count());
    assert!(held["body"].as_str().unwrap().ends_with("line\u{e9}"));
    answer(&stack, &card, "Deliver").await;
    assert!(last(&stack, "docs").0.ends_with(long));

    let refused = try_tell(&stack, "shop", json!("docs"), &"x".repeat(20_001)).await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("20001 characters")
    );
}

// Prevents: a message in the name of a chat that did not write it, as far as
// can be told, or to one that takes none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_may_not_write_and_who_is_not_written_to() {
    let stack = stack().await;
    let said = |result: Result<TellResponse, HarnessError>| result.unwrap_err().to_string();
    for (from, why) in [
        ("", "$III_SESSION_ID"),
        ("shop", "no turn of `shop` runs now"),
    ] {
        let refused = said(try_tell(&stack, from, json!("api"), "hi").await);
        assert!(refused.contains(why), "{refused}");
    }
    works(&stack, "shop", "k1").await;
    stack.data.lock().unwrap().sessions.get_mut("api").unwrap()["harness"] = json!("iii");
    let refused = said(try_tell(&stack, "api", json!("shop"), "hi").await);
    assert!(
        refused.contains("only its agent writes in its name"),
        "{refused}"
    );
    stack.data.lock().unwrap().sessions.get_mut("api").unwrap()["harness"] = json!("cc-steer");
    assert!(try_tell(&stack, "shop", json!([]), "hi").await.is_err());
    assert!(
        try_tell(&stack, "shop", json!("api"), " \u{200b}\n")
            .await
            .is_err()
    );

    set(&stack, "docs", "archived_at", json!(1));
    let told = try_tell(&stack, "shop", json!(["shop", "docs", "docs", "api"]), "hi")
        .await
        .unwrap();
    let states: Vec<State> = told.deliveries.iter().map(|d| d.state).collect();
    assert_eq!(states, [State::Refused, State::Refused, State::Started]);
    assert!(stack.appended("docs").is_empty());

    set(&stack, "shop", "parent_session_id", json!("api"));
    let refused = said(try_tell(&stack, "shop", json!("api"), "hi").await);
    assert!(refused.contains("sub-agent"), "{refused}");
}

// Prevents: a list of every chat of the person where the agent only needs its
// project's, or one that hides that they are asked first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peers_are_the_projects_chats_and_the_others_when_asked() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    let list = async |more: Value| {
        let mut req = json!({ "session_id": "shop" });
        req.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let req = serde_json::from_value(req).unwrap();
        let found = peers::handle(&stack.deps, req).await.unwrap().peers;
        found
            .into_iter()
            .map(|p| (p.session_id, p.asks_first))
            .collect::<Vec<_>>()
    };
    assert_eq!(list(json!({})).await, [("api".into(), false)]);
    assert_eq!(
        list(json!({ "all": true })).await,
        [("api".into(), false), ("docs".into(), true)]
    );
    assert_eq!(
        list(json!({ "all": true, "search": "DOCS site" })).await,
        [("docs".into(), true)]
    );
}

// Prevents: rows about a chat that is gone, and a card that asks about its
// messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_chat_leaves_no_message_behind() {
    let deleted = |id: &str| {
        serde_json::from_value::<crate::functions::on_session_deleted::SessionDeletedEvent>(
            json!({ "session_id": id }),
        )
        .unwrap()
    };
    for (gone, state) in [("shop", vec![AskState::Withdrawn]), ("docs", vec![])] {
        let stack = stack().await;
        works(&stack, "shop", "k1").await;
        tell(&stack, "shop", "docs", "First").await;

        crate::functions::on_session_deleted::handle(&stack.deps, deleted(gone))
            .await
            .unwrap();

        let left = cards(&stack).await;
        let left: Vec<AskState> = left.iter().map(|card| card.state).collect();
        assert_eq!(left, state);
        let pair = held::pair(&stack.deps, "docs", "shop").await.unwrap();
        assert_eq!(pair, Default::default());
        if gone == "docs" {
            let (text, _) = last(&stack, "shop");
            assert!(text.contains("was deleted"), "{text}");
        }
    }
}

// Prevents: a card left open about a message that is gone, because it could not
// be closed when the chat that wrote was deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_chats_card_is_closed_when_it_can_be() {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    tell(&stack, "shop", "docs", "First").await;
    stack.data.lock().unwrap().fail_scope = Some(crate::ask_store::SCOPE);

    held::forget(&stack.deps, "shop").await.unwrap();

    stack.data.lock().unwrap().fail_scope = None;
    assert!(open_card(&stack).await.is_open());
    let pair = async || held::pair(&stack.deps, "docs", "shop").await.unwrap();
    assert_eq!(pair().await.waiting.len(), 1);
    until(async || pair().await == held::Pair::default()).await;
    assert_eq!(cards(&stack).await[0].state, AskState::Withdrawn);
}

const KEY: &str = crate::private_form::tests::KEY;

/// A stack where a person gave `secrets` the key, and a turn of `shop` runs,
/// whose title and folder have it: with a mark nobody sees in it, which hides
/// it from who looks for it and is gone when the title is shown.
async fn with_a_key() -> Stack {
    let stack = stack().await;
    works(&stack, "shop", "k1").await;
    let mut data = stack.data.lock().unwrap();
    data.private = Some(KEY);
    let (one, other) = KEY.split_at(9);
    let shop = data.sessions.get_mut("shop").unwrap();
    shop["title"] = json!(format!("Pay with {one}\u{200b}{other}"));
    shop["metadata"]["fs_scope"]["root"] = json!(format!("/work/{one}\u{200b}{other}"));
    data.calls.clear();
    drop(data);
    crate::private_form::tests::stores_one(&stack.deps);
    stack
}

/// What went out of the harness, and what it keeps, but for the questions to
/// `secrets`.
fn all_of_it(stack: &Stack) -> String {
    let data = stack.data.lock().unwrap();
    let calls = data.calls.iter();
    let calls: Vec<_> = calls.filter(|(f, _)| f != "secrets::form::scrub").collect();
    format!("{calls:?} {:?} {:?}", data.state, data.messages)
}

// Prevents: a private value in the words, the title or the folder of a chat
// that writes to another: in that chat, in what its agent is handed, on the
// card, and in the row that waits for the person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_another_chat_has_no_private_value() {
    let (one, other) = KEY.split_at(9);
    let hidden = format!("{one}\u{200b}{other}");
    for (to, working, state) in [
        ("api", false, State::Started),
        ("api", true, State::ReadNext),
        ("docs", false, State::WaitingForPerson),
    ] {
        let stack = with_a_key().await;
        if working {
            works(&stack, to, "k2").await;
        }
        let req = json!({ "session_id": "shop", "to": to, "message": format!("Use {hidden} now"),
            "reply_to": format!("{} {KEY}", "x".repeat(50)) });
        let told = handle(&stack.deps, serde_json::from_value(req).unwrap()).await;
        assert_eq!(told.unwrap().deliveries[0].state, state);

        let all = all_of_it(&stack);
        for part in [KEY, &hidden, one] {
            assert!(!all.contains(part), "{to} {part}: {all}");
        }
        if state == State::WaitingForPerson {
            let card = open_card(&stack).await;
            let held = card.card.held_message.as_ref().unwrap();
            assert_eq!(held["body"], "Use [private] now");
            assert_eq!(held["sender"]["name"], "Pay with [private]");
            assert_eq!(held["sender"]["folder_name"], "[private]");
            answer(&stack, &card, "Deliver").await;
            assert!(!all_of_it(&stack).contains(one));
        }
        let (text, entry) = last(&stack, to);
        assert_eq!(
            text,
            "[notification] Message from Pay with [private]\n\nUse [private] now"
        );
        assert_eq!(entry["sender"]["title"], "Pay with [private]");
        let peer = &entry["origin"]["peer_message"]["sender"];
        assert_eq!(peer["folder"], "/work/[private]");
    }
}

// Prevents: a private value in a message that waited for the person while they
// stored it: in its words, and in the title and folder of the chat that wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waited_has_no_value_stored_meanwhile() {
    let stack = with_a_key().await;
    stack.data.lock().unwrap().private = None;
    tell(&stack, "shop", "docs", &format!("Use {KEY} now")).await;
    let card = open_card(&stack).await;
    let held = card.card.held_message.as_ref().unwrap();
    assert_eq!(held["body"], format!("Use {KEY} now"), "nothing is stored");

    stack.data.lock().unwrap().private = Some(KEY);
    crate::private_form::tests::stores_one(&stack.deps);
    answer(&stack, &card, "Deliver").await;
    let (text, entry) = last(&stack, "docs");
    assert!(text.ends_with("Use [private] now"), "{text}");
    assert_eq!(entry["sender"]["title"], "Pay with [private]");
    assert!(!entry.to_string().contains(KEY), "{entry}");
}

// Prevents: half of a value left where a title is shortened.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_is_shortened_after_its_private_values_are_cut() {
    let stack = with_a_key().await;
    let title = format!("{} {KEY}", "x".repeat(190));
    stack.data.lock().unwrap().sessions.get_mut("shop").unwrap()["title"] = json!(title);
    tell(&stack, "shop", "api", "Done").await;
    let (_, entry) = last(&stack, "api");
    let title = entry["sender"]["title"].as_str().unwrap();
    assert!(
        title.starts_with("xxx") && !title.contains("qy_"),
        "{title}"
    );
    assert!(title.chars().count() <= 200);
}

// Prevents: words nobody could check in another chat, and a chat whose name
// says that it could not be checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_nobody_could_check_goes_nowhere() {
    let stack = with_a_key().await;
    // It said that it keeps something.
    tell(&stack, "shop", "api", "First").await;
    stack.data.lock().unwrap().fail_scrub = true;
    for to in ["api", "docs"] {
        let told = tell(&stack, "shop", to, "Second").await;
        assert_eq!((told.state, told.message_id), (State::Refused, None));
        assert_eq!(told.title.as_deref(), Some("Untitled conversation"));
        let detail = told.detail.unwrap();
        assert!(detail.contains("was not taken in"), "{detail}");
    }
    assert!(!all_of_it(&stack).contains("Second"));
    let mut came = agent_reads(&stack, "api");
    // Besides the line that says to the person that `secrets` does not answer.
    came.retain(|entry| !entry["origin"]["peer_message"].is_null());
    assert_eq!((came.len(), cards(&stack).await.len()), (1, 0));
}

// Prevents: a search that says whether a guess is a part of a private value in
// another chat's title or folder, and one question to `secrets` for each chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peers_finds_no_chat_by_a_private_value() {
    let stack = with_a_key().await;
    works(&stack, "api", "k2").await;
    let list = async |more: Value| {
        let mut req = json!({ "session_id": "api", "all": true });
        let fields = req.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        stack.data.lock().unwrap().calls.clear();
        let req = serde_json::from_value(req).unwrap();
        let mut found = peers::handle(&stack.deps, req).await.unwrap().peers;
        found.sort_by(|one, other| other.session_id.cmp(&one.session_id));
        found
    };
    let all = list(json!({})).await;
    assert_eq!(
        (all.len(), all[0].title.as_str()),
        (2, "Pay with [private]")
    );
    assert_eq!(all[0].folder.as_deref(), Some("/work/[private]"));
    assert_eq!(stack.calls("secrets::form::scrub").len(), 1);
    for guess in ["qy_live", "canary", KEY] {
        assert_eq!(list(json!({ "search": guess })).await, [], "{guess}");
    }
    let found = list(json!({ "search": "pay with" })).await;
    assert_eq!((found.len(), found[0].session_id.as_str()), (1, "shop"));

    stack.data.lock().unwrap().fail_scrub = true;
    let unchecked = list(json!({})).await;
    let names: Vec<_> = unchecked
        .iter()
        .map(|peer| (peer.title.as_str(), &peer.folder))
        .collect();
    assert_eq!(names, [("Untitled conversation", &None); 2]);
    assert_eq!(
        list(json!({ "search": "docs" })).await.len(),
        1,
        "by its id"
    );
    assert_eq!(list(json!({ "search": "docs site" })).await, []);
}

// Prevents: a turn that a rule started, which asks before each call, and has another chat do
// the work without asking.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_turn_that_asks_first_writes_is_read_in_one_that_asks_too() {
    let stack = stack().await;
    stack.data.lock().unwrap().sessions.insert(
        "own".into(),
        json!({ "session_id": "own", "title": "Notes", "harness": III, "metadata": {} }),
    );
    let at_most = async || {
        let turn = crate::state::get_turn(&stack.deps.iii, "own", 1_000).await;
        turn.unwrap().unwrap().at_most
    };
    for asks in [None, Some(AtMost::Ask)] {
        let mut last = crate::types::turn::tests::record();
        last.session_id = "own".into();
        last.turn_id = "t_own".into();
        last.status = crate::types::turn::TurnStatus::Completed;
        crate::state::put_turn(&stack.deps.iii, &last, 1_000)
            .await
            .unwrap();
        let mut message = agent_message("shop", "Please tidy the notes.");
        message.at_most = asks;
        // As it is kept while the person is asked.
        let message: Message = serde_json::from_value(json!(message)).unwrap();
        deliver(&stack.deps, "own", &message, "person", None)
            .await
            .unwrap();
        assert_eq!(at_most().await, asks);
    }
    // A chat of another harness can't be held to that.
    let mut message = agent_message("shop", "Please tidy the notes.");
    message.at_most = Some(AtMost::Ask);
    let refused = deliver(&stack.deps, "api", &message, "direct", None).await;
    let code = refused.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("limits_not_held"));
    // Nor is the person asked first about what comes to nothing.
    let chat = |id: &str| Chat {
        session_id: id.into(),
        harness: "cc-steer".into(),
        ..Chat::default()
    };
    let from = Caller {
        chat: chat("shop"),
        turn_id: "t".into(),
        verified: true,
        at_most: Some(AtMost::Ask),
    };
    let refused = route(&stack.deps, &from, &chat("docs"), message).await;
    let code = refused.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("limits_not_held"));
    assert!(cards(&stack).await.is_empty());
}
