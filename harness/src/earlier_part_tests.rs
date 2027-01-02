use super::*;
use crate::turn_loop::compaction_anchor;

fn loaded(value: Value) -> LoadedEntry {
    serde_json::from_value(value).unwrap()
}
fn user(id: &str) -> LoadedEntry {
    loaded(
        json!({"entry_id": id, "message": {"role": "user", "timestamp": 1,
        "content": [{"type": "text", "text": id}]}}),
    )
}
/// A reply of `provider`'s that calls `function`, and the result of the call.
fn called(id: &str, provider: &str, function: &str) -> [LoadedEntry; 2] {
    [
        loaded(
            json!({"entry_id": id, "message": {"role": "assistant", "timestamp": 1,
            "content": [{"type": "function_call", "id": format!("c_{id}"),
                "function_id": function, "arguments": {}}],
            "stop_reason": "function_call", "model": "m", "provider": provider}}),
        ),
        loaded(
            json!({"entry_id": format!("r_{id}"), "message": {"role": "function_result",
            "function_call_id": format!("c_{id}"), "function_id": function, "timestamp": 1,
            "content": [{"type": "text", "text": "ok"}], "details": null, "is_error": false}}),
        ),
    ]
}
fn line(id: &str, from: &str, to: &str) -> LoadedEntry {
    loaded(
        json!({"entry_id": id, "message": {"role": "custom", "timestamp": 1,
        "custom_type": "harness_switch", "content": [{"type": "text", "text": "moved"}],
        "details": {"from": from, "to": to, "state": "handing_over"}}}),
    )
}
fn custom(id: &str, custom_type: &str, data: Value) -> LoadedEntry {
    loaded(json!({"entry_id": id, "custom": {"custom_type": custom_type, "data": data}}))
}
fn text(id: &str) -> LoadedEntry {
    custom(
        id,
        MODEL_NOTICE,
        json!({"kind": KIND, "text": "the part before"}),
    )
}
fn path(parts: &[&[LoadedEntry]]) -> Vec<LoadedEntry> {
    parts.concat()
}
/// What the model reads of `path`, by entry.
fn read(path: &[LoadedEntry]) -> Vec<String> {
    let anchor = compaction_anchor("s", path);
    let window = crate::window::build("s", path, anchor.window_start, &anchor.files, None, None);
    window.candidate.into_iter().map(|(id, _)| id).collect()
}

// Prevents: iii's model taking another agent's calls for its own, in the first
// turn after the move or in any later one, and the text told twice.
#[test]
fn the_window_opens_at_the_text_and_holds_no_call_of_the_other_agent() {
    let codex = called("a1", "acp-codex", "acp-codex::exec");
    let first = path(&[
        &[user("u1")],
        &codex,
        &[line("move", "acp-codex", "iii"), user("u2"), text("text")],
    ]);
    assert_eq!(
        read(&first),
        ["text", "u2"],
        "before the message it came with"
    );
    let own = called("a2", "anthropic", "shell::exec");
    let later = path(&[&first, &own, &[user("u3")]]);
    assert_eq!(read(&later), ["text", "u2", "a2", "r_a2", "u3"]);
    // Two messages waited for the turn that wrote it.
    let two = path(&[
        &codex,
        &[
            line("move", "acp-codex", "iii"),
            user("u2"),
            user("u3"),
            text("text"),
        ],
    ]);
    assert_eq!(read(&two), ["text", "u2", "u3"]);
}

// Prevents: what the old agent writes after it was let go read as iii's own, or
// the message it lands behind left unread.
#[test]
fn what_the_old_agent_still_writes_is_never_iiis_own() {
    let codex = called("a1", "acp-codex", "acp-codex::exec");
    let late = called("a2", "acp-codex", "acp-codex::exec");
    let moved = [line("move", "acp-codex", "iii")];
    // Before iii's first message it is in the text.
    let before = path(&[&codex, &moved, &late, &[user("u2")]]);
    let end = end_on(&before).unwrap().unwrap();
    assert_eq!(border(&before, end), "u2");
    let read_then = path(&[&before, &[text("text")]]);
    assert_eq!(read(&read_then), ["text", "u2"]);
    // Behind it, it is in neither: the message is what iii answers.
    let behind = path(&[&codex, &moved, &[user("u2")], &late, &[user("u3")]]);
    let end = end_on(&behind).unwrap().unwrap();
    assert_eq!(border(&behind, end), "move");
    let read_then = path(&[&behind, &[text("text")]]);
    assert_eq!(read(&read_then), ["text", "u2", "u3"]);
    // iii's own reply ends it: a second text stands before nothing of it.
    let own = called("a3", "anthropic", "shell::exec");
    let later = path(&[&read_then, &own, &[user("u4")]]);
    assert_eq!(read(&later), ["text", "u2", "u3", "a3", "r_a3", "u4"]);
    // No message yet, as for a compaction right after the move.
    let none = path(&[&codex, &moved, &late]);
    let end = end_on(&none).unwrap().unwrap();
    assert_eq!(border(&none, end), "");
}

// Prevents: iii's own turns from before the other agent told as text and as
// calls, or two texts at once.
#[test]
fn a_chat_that_comes_back_a_second_time_opens_at_its_last_text() {
    let there_and_back = path(&[
        &[user("u1")],
        &called("a1", "anthropic", "shell::exec"),
        &[line("out", "iii", "acp-codex"), user("u2")],
        &called("a2", "acp-codex", "acp-codex::exec"),
        &[line("in", "acp-codex", "iii"), user("u3"), text("text")],
        &called("a3", "anthropic", "shell::exec"),
    ]);
    assert_eq!(read(&there_and_back), ["text", "u3", "a3", "r_a3"]);
    let again = path(&[
        &there_and_back,
        &[line("out2", "iii", "acp-codex"), user("u4")],
        &called("a4", "acp-codex", "acp-codex::exec"),
        &[line("in2", "acp-codex", "iii")],
    ]);
    assert_eq!(end_on(&again), Ok(Some(End::Line(again.len() - 1))));
    let again = path(&[&again, &[user("u5"), text("text2")]]);
    assert_eq!(read(&again), ["text2", "u5"]);
    assert_eq!(end_on(&again), Ok(None), "told once");
}

// Prevents: a compaction that brings back what the text stands for, or drops
// the message after it.
#[test]
fn a_compaction_after_the_move_starts_from_the_text() {
    let turn = path(&[
        &called("a1", "acp-codex", "acp-codex::exec"),
        &[line("move", "acp-codex", "iii"), user("u2"), text("text")],
        &called("a2", "anthropic", "shell::exec"),
        &[user("u3")],
    ]);
    let compacted = |tail: Value| {
        let record = json!({"summary": "S", "tail_start_entry_id": tail});
        path(&[&turn, &[custom("k", COMPACTION, record), user("u4")]])
    };
    assert_eq!(read(&compacted(json!("u3"))), ["u3", "u4"]);
    assert_eq!(
        read(&compacted(json!("u2"))),
        ["u2", "a2", "r_a2", "u3", "u4"]
    );
    assert_eq!(read(&compacted(Value::Null)), ["u4"]);
    // One nobody can place opens the window at the text, never at the root.
    let lost = ["text", "u2", "a2", "r_a2", "u3", "u4"];
    assert_eq!(read(&compacted(json!("gone"))), lost);
    assert_eq!(end_on(&compacted(json!("u3"))), Ok(None));
}

// Prevents: the part ending somewhere else than at the move.
#[test]
fn the_part_ends_at_the_line_of_the_move() {
    let moved = path(&[
        &[user("u1")],
        &called("a1", "acp-codex", "acp-codex::exec"),
        &[
            user("unanswered"),
            line("move", "acp-codex", "iii"),
            user("u2"),
        ],
    ]);
    let end = end_on(&moved).unwrap().unwrap();
    assert_eq!(end, End::Line(4));
    assert_eq!(border(&moved, end), "move");
    // One of before is a custom entry and names the two harnesses alone.
    let old = custom(
        "move",
        "harness_switch",
        json!({"from": "acp-codex", "to": "iii"}),
    );
    let moved = path(&[&called("a1", "acp-codex", "x"), &[old, user("u2")]]);
    assert_eq!(end_on(&moved), Ok(Some(End::Line(2))));
    // A move that failed is none.
    let mut failed = line("no", "iii", "acp-codex");
    if let Some(AgentMessage::Custom(message)) = &mut failed.message {
        message.custom_type = handoff::SWITCH_FAILED_ENTRY.into();
    }
    assert_eq!(end_on(&[user("u1"), failed]), Ok(None));
}

// Prevents: another agent's calls read as iii's own in a chat that went back to
// a message from that agent's time, or in a copy made at one.
#[test]
fn a_chat_that_went_back_into_the_other_agents_part_ends_it_before_the_new_message() {
    let started_there = path(&[
        &[user("u1")],
        &called("a1", "acp-codex", "acp-codex::exec"),
        &[user("edited")],
    ]);
    assert_eq!(
        end_on(&started_there),
        Err(()),
        "only its metadata can tell"
    );
    assert_eq!(border(&started_there, End::LastBorder), "edited");
    let past = |first: &str| {
        let list = json!([{"harness": first}, {"harness": "acp-codex"}]);
        Map::from_iter([(PAST_KEY.to_string(), list)])
    };
    assert!(began_elsewhere(&past("acp-codex")));
    assert!(!began_elsewhere(&past("iii")));
    assert!(!began_elsewhere(&Map::new()));
    let started_here = path(&[
        &called("a0", "anthropic", "shell::exec"),
        &[line("out", "iii", "acp-codex")],
        &started_there,
    ]);
    assert_eq!(end_on(&started_here), Ok(Some(End::LastBorder)));
    assert_eq!(border(&started_here, End::LastBorder), "edited");
    // Nothing came after it yet.
    assert_eq!(border(&started_there[..3], End::LastBorder), "");
    assert_eq!(end_on(&[user("u1")]), Ok(None), "nobody has answered");
}
