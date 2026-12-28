use serde_json::{Value, json};

use super::limits::RESULT_CAP_TOKENS;
use super::*;
use crate::context_snapshot::ContextSnapshotV1;

fn entries(rows: Vec<Value>) -> Vec<LoadedEntry> {
    serde_json::from_value(Value::Array(rows)).unwrap()
}

fn user(id: &str, text: &str) -> Value {
    json!({ "entry_id": id, "message": {
        "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 } })
}

fn compaction(id: &str) -> Value {
    json!({ "entry_id": id, "custom": {
        "custom_type": "compaction", "data": { "summary": "s", "tail_start_entry_id": null } } })
}

fn result(id: &str, text: String) -> Value {
    json!({ "entry_id": id, "message": {
        "role": "function_result", "function_call_id": "c1", "function_id": "shell::exec",
        "content": [{ "type": "text", "text": text }], "details": null, "is_error": false,
        "timestamp": 1 } })
}

fn summary(tail: Option<&str>, head_tokens: u64) -> Summary {
    Summary {
        text: "x".repeat(4_000),
        tail_start_entry_id: tail.map(str::to_string),
        tokens_before: head_tokens,
        tokens_after: None,
        previous: None,
        read_up_to: Some("u3".into()),
        files: Default::default(),
    }
}

fn prepared(path: &[LoadedEntry], tail: Option<&str>) -> Prepared {
    let summary = summary(tail, 100_000);
    Prepared {
        id: "cmp_1".into(),
        model: "m".into(),
        covers: covered("s", path, &summary)
            .iter()
            .map(|entry| entry.entry_id.clone())
            .collect(),
        contents: contents_of(covered("s", path, &summary)),
        instructions: None,
        read_to: path.last().map(|entry| entry.entry_id.clone()),
        record: latest_record(path).map(str::to_string),
        summary,
    }
}

fn path() -> Vec<LoadedEntry> {
    entries(vec![user("u1", "a"), user("u2", "b"), user("u3", "c")])
}

#[test]
fn it_holds_while_the_conversation_only_grows() {
    let prepared = prepared(&path(), Some("u3"));
    assert_eq!(prepared.covers, ["u1", "u2", "u3"]);
    let mut grown = path();
    grown.extend(entries(vec![user("u4", "d")]));
    assert!(prepared.still_holds(&grown));
    // What a step reads can have the frozen runtime context in front.
    let mut fronted = entries(vec![user("aid", "")]);
    fronted.extend(grown);
    assert!(prepared.still_holds(&fronted));
}

#[test]
fn an_edit_of_what_it_covers_drops_it_and_a_later_one_does_not() {
    let prepared = prepared(&path(), Some("u2"));
    let edited = |rows| prepared.still_holds(&entries(rows));
    assert!(!edited(vec![user("u1", "a"), user("u2-again", "b")]));
    assert!(!edited(vec![user("u1-again", "a")]));
    assert!(!edited(vec![user("u1", "a")]), "rolled back into the head");
    assert!(edited(vec![
        user("u1", "a"),
        user("u2", "b"),
        user("u3-again", "c")
    ]));
}

/// `session::update-message` keeps the entry's id.
#[test]
fn a_message_it_covers_that_was_rewritten_drops_it() {
    let prepared = prepared(&path(), Some("u2"));
    let edited = |rows| prepared.still_holds(&entries(rows));
    assert!(!edited(vec![
        user("u1", "a, corrected"),
        user("u2", "b"),
        user("u3", "c")
    ]));
    assert!(edited(vec![
        user("u1", "a"),
        user("u2", "b"),
        user("u3", "c, corrected")
    ]));
}

#[test]
fn another_compaction_drops_it() {
    let prepared = prepared(&path(), Some("u3"));
    let mut compacted = path();
    compacted.extend(entries(vec![compaction("r1")]));
    assert!(!prepared.still_holds(&compacted));
}

fn order(id: &str, after: &str, moved: &str) -> Value {
    json!({ "entry_id": id, "custom": {
        "custom_type": "message_order", "data": { "after": after, "moved": [moved] } } })
}

/// The window is cut in the order the model saw: with u3 behind r4, a tail
/// from u3 would no longer hold a4 and r4.
#[test]
fn a_message_it_covers_that_moved_since_drops_it() {
    let prepared = prepared(&path(), Some("u3"));
    let grown = |moved: &str| {
        let mut grown = path();
        grown.extend(entries(vec![
            user("a4", "d"),
            user("r4", "e"),
            user("u5", "f"),
            order("o1", "r4", moved),
        ]));
        grown
    };
    assert!(!prepared.still_holds(&grown("u3")));
    assert!(prepared.still_holds(&grown("u5")), "after what it covers");
}

#[test]
fn with_moved_messages_it_covers_everything_that_was_read() {
    let mut moved = path();
    moved.extend(entries(vec![order("o1", "u3", "u2"), user("u4", "d")]));
    let prepared = prepared(&moved, Some("u2"));
    assert_eq!(prepared.covers, ["u1", "u2", "u3", "o1", "u4"]);
    assert!(prepared.still_holds(&moved), "moved before it was started");
}

#[test]
fn it_updates_the_record_it_was_written_on() {
    let on_record = entries(vec![
        user("u1", "a"),
        compaction("r1"),
        user("u2", "b"),
        user("u3", "c"),
    ]);
    let prepared = prepared(&on_record, None);
    assert_eq!(prepared.record.as_deref(), Some("r1"));
    assert_eq!(prepared.covers, ["u2", "u3"], "from the window's start");
    assert!(prepared.still_holds(&on_record));
}

#[test]
fn the_limits_follow_the_setting_and_keep_a_margin_below_the_model() {
    let at = |setting, usable| {
        let limits = limits(setting, usable);
        (limits.due, limits.hard)
    };
    assert_eq!(at(Some(160_000), 1_000_000), (160_000, 180_000));
    assert_eq!(at(None, 200_000), (190_000, 190_000));
    // Above the model's limit the setting does not count, near it the margin does.
    assert_eq!(at(Some(400_000), 200_000), (190_000, 190_000));
    assert_eq!(at(Some(195_000), 200_000), (190_000, 190_000));
    assert_eq!(starts_at(160_000), 136_000);
}

#[test]
fn only_what_came_after_the_last_reply_is_added() {
    let last: ContextSnapshotV1 = serde_json::from_value(json!({
        "session_id": "s", "turn_id": "t", "step": 2, "model": "m", "usable": 1,
        "effective_max_output_tokens": 1, "total": 0, "free": 0, "compacted": false,
        "categories": { "system_prompt": 0, "tools": 0, "overhead": 0,
            "messages": { "user": 0, "assistant": 0, "function_result": 0, "custom": 0 } },
        "timestamp": 1,
    }))
    .unwrap();
    let mut path = vec![
        user("u1", &"a".repeat(9_000)),
        user("e_t_2_assistant", "ok"),
    ];
    path.push(user("u2", &"b".repeat(1_000)));
    assert_eq!(added_since(&entries(path.clone()), &last), 500);
    path.push(result("r", "c".repeat(400_000)));
    assert_eq!(
        added_since(&entries(path), &last),
        500 + RESULT_CAP_TOKENS,
        "a result counts what context-manager lets through"
    );
    assert_eq!(added_since(&super::tests::path(), &last), 0);
}

#[test]
fn it_is_used_only_when_it_makes_room() {
    let prepared = prepared(&path(), Some("u3"));
    assert!(prepared.makes_room(160_000, 160_000));
    // The words kept after it fill the context by themselves.
    assert!(!prepared.makes_room(270_000, 160_000));
    let mut small = prepared;
    small.summary.tokens_before = 5_000;
    assert!(!small.makes_room(160_000, 160_000), "under 10 %");
}

#[tokio::test]
async fn one_is_written_at_a_time_and_a_dropped_one_is_not_kept() {
    let ahead = Ahead::default();
    let claim = ahead.claim("s", 100, "m").unwrap();
    assert!(ahead.claim("s", 100, "m").is_none(), "one at a time");
    let Some(Slot::Writing { ended, .. }) = ahead.get("s") else {
        panic!("it is being written");
    };
    ahead.forget("s");
    // Nobody goes on waiting for one that was dropped.
    written(ended).await;
    let next = ahead.claim("s", 100, "m").unwrap();
    assert!(
        !claim.end(Slot::Ready(Arc::new(prepared(&path(), Some("u3"))))),
        "the first one was dropped"
    );
    assert!(matches!(ahead.get("s"), Some(Slot::Writing { .. })));
    drop(next);
    assert!(ahead.get("s").is_none(), "a task that died frees it");
}

#[test]
fn a_ready_one_is_taken_once_and_a_failed_one_rests() {
    let ahead = Ahead::default();
    let ready = Slot::Ready(Arc::new(prepared(&path(), Some("u3"))));
    assert!(ahead.claim("s", 100, "m").unwrap().end(ready));
    assert!(ahead.claim("s", 100, "m").is_none(), "one is waiting");
    assert!(!ahead.take("s", "cmp_other"));
    assert!(ahead.take("s", "cmp_1"));
    assert!(!ahead.take("s", "cmp_1"));

    assert!(
        ahead
            .claim("s", 100, "m")
            .unwrap()
            .end(rest_after(100, 200))
    );
    assert!(ahead.claim("s", 119, "m").is_none());
    assert!(ahead.claim("s", 120, "m").is_some());
}
