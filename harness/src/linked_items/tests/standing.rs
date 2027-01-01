//! The harness's own record of how linked items stand: what goes there and
//! what stays in the metadata, what an earlier version left, and the answer for
//! many chats.

use super::*;
use crate::linked_items::standing::{
    ChatStanding, LinksChangedEvent, StandingRequest, move_out_of_metadata, purge, standing,
};

fn read_as(n: u64, title: &str) -> LinkedItem {
    let mut item = pr(n, LinkSource::Agent);
    item.title = Some(title.into());
    item.state = Some(ItemState {
        category: StateCategory::Open,
        name: Some("In review".into()),
    });
    item.stack = stack("shop-7", 2, Some(1));
    item
}

async fn link_as(fixture: &Fixture, title: &str, state: bool, source: LinkSource) -> LinkedItem {
    let mut request = request("s", &[PR], source);
    request.items[0].title = Some(title.into());
    request.items[0].state = read_as(1, "").state.filter(|_| state);
    let linked = link(&fixture.deps, request).await.unwrap();
    linked.items[0].clone()
}

fn stored_title(fixture: &Fixture) -> Value {
    fixture.metadata("s")[LINKED_ITEMS_KEY][0]["title"].clone()
}

#[tokio::test]
async fn the_metadata_keeps_a_title_given_by_hand_and_nothing_that_was_read() {
    for source in [LinkSource::Manual, LinkSource::Agent] {
        let fixture = fixture(&[("s", json!({}))]).await;
        let linked = link_as(&fixture, "The till", true, source).await;
        assert_eq!(linked.title.as_deref(), Some("The till"));
        assert!(linked.state.is_some());
        assert_eq!(stored_title(&fixture), "The till");
        let entry = &fixture.metadata("s")[LINKED_ITEMS_KEY][0];
        assert!(entry.get("state").is_none(), "{entry}");
        assert!(fixture.row("s")["items"][&linked.id].get("title").is_none());
    }
    // Nobody gave this one a title: who linked it had read it.
    for source in [LinkSource::Created, LinkSource::Branch] {
        let fixture = fixture(&[("s", json!({}))]).await;
        let linked = link_as(&fixture, "Fix the till", true, source).await;
        assert_eq!(linked.title.as_deref(), Some("Fix the till"));
        assert_eq!(stored_title(&fixture), Value::Null);
    }
}

#[tokio::test]
async fn a_title_given_after_the_reading_is_shown_until_the_next_one() {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture.give("s", &[read_as(1, "Fix the till")]);
    let linked = link_as(&fixture, "Mine", false, LinkSource::Manual).await;
    assert_eq!(linked.title.as_deref(), Some("Mine"));
    assert_eq!(
        linked.state,
        read_as(1, "").state,
        "what it doesn't say stays"
    );
    // One that a worker read goes over it, and leaves it where it is.
    let linked = link_as(&fixture, "Fix the till", false, LinkSource::Branch).await;
    assert_eq!(linked.title.as_deref(), Some("Fix the till"));
    assert_eq!(stored_title(&fixture), "Mine");
}

#[tokio::test]
async fn unlinking_an_item_and_deleting_its_chat_drop_how_it_stood() {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture.give("s", &[read_as(1, "One"), read_as(2, "Two")]);
    let off = |n: u64| UnlinkRequest {
        session_id: "s".into(),
        items: vec![pr(n, LinkSource::Manual).id],
    };
    unlink(&fixture.deps, off(1)).await.unwrap();
    let left = fixture.row("s")["items"].clone();
    let left: Vec<&String> = left.as_object().unwrap().keys().collect();
    assert_eq!(left, [&pr(2, LinkSource::Manual).id]);
    unlink(&fixture.deps, off(2)).await.unwrap();
    assert_eq!(fixture.row("s"), Value::Null);
    // Linked again it starts anew.
    let linked = fixture.link("s", &[PR], LinkSource::Manual).await;
    assert_eq!(
        linked.items,
        [LinkedItem {
            linked_at_ms: linked.items[0].linked_at_ms,
            ..pr(1, LinkSource::Manual)
        }]
    );

    fixture.give("s", &[read_as(1, "One")]);
    purge(&fixture.deps, "s").await.unwrap();
    assert_eq!(fixture.row("s"), Value::Null);
}

/// The record's write can fail after the metadata's.
#[tokio::test]
async fn what_is_left_of_an_unlinked_item_is_not_put_on_it_when_it_is_linked_again() {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture.give("s", &[read_as(1, "One")]);
    fixture.readers.lock().unwrap().full = true;
    let off = UnlinkRequest {
        session_id: "s".into(),
        items: vec![PR.into()],
    };
    assert!(unlink(&fixture.deps, off).await.is_err());
    fixture.readers.lock().unwrap().full = false;
    assert_ne!(fixture.row("s"), Value::Null);
    let linked = fixture.link("s", &[PR], LinkSource::Manual).await;
    assert_eq!(linked.items[0].title, None);
    assert_eq!(fixture.row("s"), Value::Null);
}

/// An agent that may call everything.
async fn agent_calls(fixture: &Fixture, function_id: &str, arguments: Value) -> String {
    let live = &fixture.deps.liveness;
    live.remember_live("s", live.stamp());
    let policy = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec![],
        ..Default::default()
    }));
    let engine = fixture.deps.engine().await;
    let (deps, call) = (&fixture.deps, crate::functions::observe::invoke);
    let result = call(
        deps,
        &engine,
        &policy,
        function_id,
        None,
        &arguments,
        "s",
        false,
        None,
    )
    .await;
    assert!(result.is_error, "{function_id}: {result:?}");
    format!("{result:?}")
}

#[tokio::test]
async fn the_record_answers_no_state_call_of_an_agent() {
    let fixture = fixture(&[("s", json!({}))]).await;
    link_as(&fixture, "Fix the till", true, LinkSource::Branch).await;
    assert!(fixture.row("s").to_string().contains("Fix the till"));
    for function_id in ["state::get", "state::list"] {
        let said = agent_calls(&fixture, function_id, json!({ "scope": SCOPE, "key": "s" })).await;
        assert!(said.contains("RESERVED_SCOPE"), "{function_id}: {said}");
        assert!(!said.contains("Fix the till"), "{function_id}: {said}");
    }
}

#[tokio::test]
async fn an_agent_observes_no_change_of_linked_items() {
    let fixture = fixture(&[("s", json!({}))]).await;
    for arguments in [
        json!({ "function_id": ON_CHANGED_ID }),
        json!({ "function_id": ON_CHANGED_ID, "target": { "function_id": "agent::fetch" },
                "filters": { "input.session_id": { "$eq": "s" } } }),
    ] {
        let said = agent_calls(&fixture, crate::functions::observe::OBSERVE_ID, arguments).await;
        assert!(said.contains("cannot observe harness function"), "{said}");
    }
}

// ── an earlier version's ──

/// The chat `s` as an earlier version kept it: one item that was read, one
/// with a title given by hand. And its side chat, with a copy.
async fn earlier() -> Fixture {
    let mut by_hand = pr(2, LinkSource::Manual);
    by_hand.title = Some("Mine".into());
    let items = json!([read_as(1, "Fix the till"), by_hand]);
    fixture(&[
        ("s", json!({ "tenant": "acme", LINKED_ITEMS_KEY: items })),
        (
            "side",
            json!({ "side_chat_of": "s", LINKED_ITEMS_KEY: items }),
        ),
        (
            "alone",
            json!({ "side_chat_of": "gone", LINKED_ITEMS_KEY: items }),
        ),
        (
            "other",
            json!({ LINKED_ITEMS_KEY: [pr(3, LinkSource::Agent)] }),
        ),
    ])
    .await
}

async fn whole(fixture: &Fixture, session: &str) -> Vec<LinkedItem> {
    let session_id = session.to_string();
    links(&fixture.deps, LinksRequest { session_id })
        .await
        .unwrap()
        .items
}

#[tokio::test]
async fn what_an_earlier_version_kept_in_the_metadata_is_moved_once() {
    let fixture = earlier().await;
    let before = whole(&fixture, "s").await;
    assert_eq!(before[0], read_as(1, "Fix the till"));
    assert_eq!(before[1].title.as_deref(), Some("Mine"));

    move_out_of_metadata(&fixture.deps).await;
    assert_eq!(whole(&fixture, "s").await, before);
    for session in ["s", "side", "alone"] {
        let kept = &fixture.metadata(session)[LINKED_ITEMS_KEY];
        let titles = [&kept[0]["title"], &kept[1]["title"]];
        assert_eq!(titles, [&Value::Null, &json!("Mine")], "{session}");
        assert!(!kept.to_string().contains("In review"), "{session}");
    }
    assert_eq!(fixture.metadata("s")["tenant"], "acme");
    let patches = fixture.patches.lock().unwrap().clone();
    assert!(patches.iter().all(|patch| patch["touch"] == json!(false)));
    // Only the chat itself has a record.
    assert_eq!(
        fixture.rows.lock().unwrap().keys().collect::<Vec<_>>(),
        ["s"]
    );
    let counts = (patches.len(), fixture.recorded.lock().unwrap().len());
    assert_eq!(counts, (3, 1));

    move_out_of_metadata(&fixture.deps).await;
    let again = (
        fixture.patches.lock().unwrap().len(),
        fixture.recorded.lock().unwrap().len(),
    );
    assert_eq!(again, counts);
}

#[tokio::test]
async fn a_move_that_stops_halfway_loses_nothing() {
    let fixture = earlier().await;
    let before = whole(&fixture, "s").await;
    for halfway in [
        |readers: &mut Readers| readers.full = true,
        |readers: &mut Readers| (readers.full, readers.old_sessions) = (false, true),
        |readers: &mut Readers| readers.old_sessions = false,
    ] {
        halfway(&mut fixture.readers.lock().unwrap());
        move_out_of_metadata(&fixture.deps).await;
        assert_eq!(whole(&fixture, "s").await, before);
    }
    assert!(!fixture.links("s").outdated);
}

#[tokio::test]
async fn a_link_moves_them_too_and_the_record_wins() {
    let fixture = earlier().await;
    let newer = json!({ "title": "Newer", "state": { "category": "merged" }, "read_at_ms": 9 });
    let id = pr(1, LinkSource::Agent).id;
    let row = json!({ "session_id": "s", "items": { id: newer } });
    fixture.rows.lock().unwrap().insert("s".into(), row);
    fixture.link("s", &[ISSUE_URL], LinkSource::Agent).await;
    let items = whole(&fixture, "s").await;
    assert_eq!(items[0].title.as_deref(), Some("Newer"));
    assert_eq!(items.len(), 3);
    assert!(!fixture.links("s").outdated);
}

// ── many chats ──

async fn ask(fixture: &Fixture, sessions: &[&str]) -> Vec<ChatStanding> {
    let session_ids = sessions.iter().map(|id| id.to_string()).collect();
    let answer = standing(&fixture.deps, StandingRequest { session_ids }).await;
    answer.unwrap().sessions
}

#[tokio::test]
async fn many_chats_are_answered_with_one_call_and_only_those_that_were_read() {
    let fixture = fixture(&[
        ("a", json!({})),
        ("b", json!({})),
        ("named", json!({})),
        ("empty", json!({})),
        ("side", json!({ "side_chat_of": "a" })),
        ("child", json!({ "parent_session_id": "a" })),
    ])
    .await;
    // The newest first, as the console may order them, and one nobody read.
    fixture.give(
        "a",
        &[
            read_as(2, "Two"),
            pr(9, LinkSource::Manual),
            read_as(1, "One"),
        ],
    );
    fixture.give("b", &[read_as(1, "One")]);
    fixture.give("named", &[pr(1, LinkSource::Manual)]);
    fixture.give("side", &[read_as(1, "One")]);
    let gone = json!({ "session_id": "gone", "items": fixture.row("b")["items"] });
    fixture.rows.lock().unwrap().insert("gone".into(), gone);

    let asked = [
        "b", "a", "gone", "named", "empty", "side", "child", "unknown", "b",
    ];
    let answer = json!(ask(&fixture, &asked).await);
    let one = |n: u64, title: &str| {
        json!({ "id": pr(n, LinkSource::Agent).id, "title": title, "read_at_ms": 1,
                "state": { "category": "open", "name": "In review" },
                "stack": { "id": "shop-7", "size": 2, "position": 1 } })
    };
    assert_eq!(
        answer,
        json!([
            { "session_id": "b", "items": [one(1, "One")] },
            { "session_id": "a", "items": [one(2, "Two"), one(1, "One")] },
        ])
    );
    for session_ids in [Vec::new(), vec!["a".to_string(); 201]] {
        let error = standing(&fixture.deps, StandingRequest { session_ids }).await;
        assert_eq!(error.unwrap_err().code(), "harness/invalid_request");
    }
}

#[tokio::test]
async fn a_chat_that_cannot_be_read_is_not_taken_for_one_that_is_gone() {
    let fixture = fixture(&[("s", json!({}))]).await;
    link_as(&fixture, "Tills", true, LinkSource::Branch).await;
    assert_eq!(ask(&fixture, &["s"]).await.len(), 1);
    fixture.readers.lock().unwrap().no_sessions = true;
    let session_ids = vec!["s".to_string()];
    let answer = standing(&fixture.deps, StandingRequest { session_ids }).await;
    assert!(answer.is_err(), "{answer:?}");
    // Gone for real, it is left out.
    fixture.readers.lock().unwrap().no_sessions = false;
    fixture.sessions.lock().unwrap().remove("s");
    assert!(ask(&fixture, &["s"]).await.is_empty());
}

#[tokio::test]
async fn an_agent_is_answered_for_its_own_chat_and_for_what_it_could_ask_itself() {
    // Its own chat is `s`, with one item of GitHub and one of GitLab.
    let fixture = seeing::chat(&["github::linked-items::read"], None).await;
    let mut other = fixture.sessions.lock().unwrap()["s"].clone();
    other["session_id"] = json!("other");
    fixture
        .sessions
        .lock()
        .unwrap()
        .insert("other".into(), other);
    let mut row = fixture.row("s");
    row["session_id"] = json!("other");
    fixture.rows.lock().unwrap().insert("other".into(), row);

    let told = seeing::as_agent(ask(&fixture, &["other", "s"])).await;
    let [chat] = told.as_slice() else {
        panic!("its own chat only: {told:?}")
    };
    assert_eq!(chat.session_id, "s");
    let ids: Vec<&str> = chat.items.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, [pr(1, LinkSource::Manual).id]);
    // The person's console has both chats with both items.
    let console = ask(&fixture, &["other", "s"]).await;
    assert!(console.iter().map(|chat| chat.items.len()).eq([2, 2]));
}

#[tokio::test]
async fn a_link_and_an_unlink_are_told_by_their_ids() {
    let fixture = fixture(&[("s", json!({}))]).await;
    link_as(&fixture, "The till", true, LinkSource::Manual).await;
    link_as(&fixture, "The till", true, LinkSource::Manual).await;
    let off = UnlinkRequest {
        session_id: "s".into(),
        items: vec![PR.into()],
    };
    unlink(&fixture.deps, off).await.unwrap();
    let id = pr(1, LinkSource::Manual).id;
    let mut events = fixture.told().await;
    assert_eq!(events.len(), 2);
    assert_ne!(events[0]["event_id"], events[1]["event_id"]);
    for event in &mut events {
        assert!(event["timestamp"].take().is_i64());
        let id = event["event_id"].take();
        assert!(id.as_str().is_some_and(|id| !id.is_empty()));
    }
    let one = json!({ "session_id": "s", "item_ids": [id], "timestamp": null, "event_id": null });
    assert_eq!(events, [one.clone(), one]);
}

#[tokio::test]
async fn telling_the_same_change_again_keeps_its_id() {
    let fixture = fixture(&[("s", json!({}))]).await;
    link_as(&fixture, "The till", true, LinkSource::Manual).await;
    let first = fixture.told().await.remove(0);
    let change: LinksChangedEvent = serde_json::from_value(first.clone()).unwrap();
    change.announce(&fixture.deps).await;
    assert_eq!(fixture.told().await, [first.clone(), first]);
}
