#![cfg(feature = "test-fixtures")]
//! `history::from_replay`: the earlier messages an agent replays on
//! `session/load` become the rows a live turn writes; `load_history` collects
//! that replay in a short-lived process.

mod support;

use std::time::{Duration, Instant};

use acp_client::history::{
    FRAMING, HOOK_NOTE, History, Loaded, MAX_UPDATE_BYTES, Replay, SAID_ALOUD, batches,
    from_replay, strip_iii,
};
use acp_client::turn::{
    NOTE_HEAD, NOTE_TAIL, NOTE_TAIL_BEFORE_CONTEXT, iii_cli_note, iii_cli_note_before_context,
};
use serde_json::{Value, json};
use support::replays::{
    agent_chunk, antigravity_replay, opencode_replay, pi_replay, thought_chunk, untimed,
    untimed_rows, user_chunk,
};
use support::{Started, boot, fast_run};

const NOW: i64 = 7;
const TRUNCATED: &str = "\n… [truncated]";
const NO_RESULT: &str = "The agent did not report a result for this call.";

fn note() -> String {
    iii_cli_note(Duration::from_secs(600), None)
}

fn history(updates: Vec<Value>) -> History {
    let mut replay = Replay::default();
    for update in updates {
        replay.push(update);
    }
    from_replay(replay, "acp-opencode", NOW)
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t})
}

fn user(t: &str) -> Value {
    json!({"role": "user", "content": [text(t)], "timestamp": NOW})
}

fn reply(content: Value, stop: &str) -> Value {
    json!({"role": "assistant", "content": content, "stop_reason": stop, "agent": "acp-opencode",
           "provider": "acp-opencode", "model": "acp-opencode", "timestamp": NOW})
}

fn result(call: &str, out: &str, is_error: bool) -> Value {
    json!({"role": "function_result", "function_call_id": call, "function_id": "agent::read",
           "content": [text(out)], "details": null, "is_error": is_error, "timestamp": NOW})
}

fn call(id: &str, kind: &str, status: &str) -> Value {
    json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": kind, "kind": kind, "status": status})
}

fn with_content(mut update: Value, out: &str) -> Value {
    update["content"] = json!([{"type": "content", "content": {"type": "text", "text": out}}]);
    update
}

fn read_block(id: &str) -> Value {
    json!({"type": "function_call", "id": id, "function_id": "agent::read",
           "arguments": {"title": "read", "kind": "read"}})
}

#[test]
fn opencode_replay_becomes_the_rows_a_live_turn_writes() {
    let read = json!({"type": "function_call", "id": "call_1", "function_id": "agent::read", "arguments": {
        "title": "read", "kind": "read", "locations": [{"path": "/work/app/notes.txt"}],
        "input": {"path": "/work/app/notes.txt"}}});
    let h = history(opencode_replay(&note()));
    assert_eq!(
        h.rows,
        vec![
            user("Remember the word cobalt for later."),
            reply(json!([text("Noted.")]), "end"),
            user("Which word did I give you?"),
            reply(
                json!([{"type": "thinking", "text": "The person asks for the word."}, text("cobalt")]),
                "end"
            ),
            user("Read notes.txt in this folder."),
            reply(json!([read]), "function_call"),
            result("call_1", "granite", false),
            reply(json!([text("The file says granite.")]), "end"),
        ]
    );
    assert_eq!((h.cut, h.messages), (false, 6));
    assert_eq!(
        h.first_message.as_deref(),
        Some("Remember the word cobalt for later.")
    );
}

#[test]
fn the_note_constants_are_the_builders_own() {
    let d = Duration::from_secs(600);
    let plain = iii_cli_note(d, None);
    let before = iii_cli_note_before_context(d, None, None);
    assert!(plain.starts_with(NOTE_HEAD) && plain.ends_with(NOTE_TAIL));
    assert!(before.starts_with(NOTE_HEAD) && before.ends_with(NOTE_TAIL_BEFORE_CONTEXT));
    let body = plain.strip_suffix(NOTE_TAIL).unwrap();
    assert!(!body.contains(NOTE_TAIL) && !body.contains(NOTE_TAIL_BEFORE_CONTEXT));
}

#[test]
fn antigravity_replay_becomes_the_same_conversation() {
    let read = json!({"type": "function_call", "id": "call_9", "function_id": "agent::read", "arguments": {
        "title": "File notes.txt", "kind": "read", "locations": [{"path": "/work/app/notes.txt"}],
        "input": {"Path": "/work/app/notes.txt"}}});
    let h = history(antigravity_replay(&note()));
    assert_eq!(
        h.rows,
        vec![
            user("Remember the word cobalt for later."),
            reply(json!([text("Noted.")]), "end"),
            user("Which word did I give you?"),
            reply(json!([text("cobalt")]), "end"),
            user("Read notes.txt in this folder."),
            reply(json!([read]), "function_call"),
            result("call_9", "\"1: granite\"", false),
            reply(json!([text("The file says granite.")]), "end"),
        ]
    );
    assert_eq!(h.messages, 6);
}

#[test]
fn pi_replay_shows_each_shell_commands_output_and_each_tools_text() {
    let read = json!({"type": "function_call", "id": "call_3", "function_id": "agent::read", "arguments": {
        "title": "read", "kind": "read", "locations": [{"path": "/work/app/notes.txt"}],
        "input": {"path": "notes.txt"}}});
    let shell = |id: &str, command: &str| {
        json!({"type": "function_call", "id": id, "function_id": "agent::execute",
               "arguments": {"title": command, "kind": "execute", "input": {"command": command}}})
    };
    let output = |id: &str, out: &str, is_error: bool| {
        json!({"role": "function_result", "function_call_id": id, "function_id": "agent::execute",
               "content": [text(out)], "details": null, "is_error": is_error, "timestamp": NOW})
    };
    let h = history(pi_replay());
    assert_eq!(
        h.rows,
        vec![
            user("List the files, then run the tests."),
            reply(
                json!([text("Listing."), shell("call_1", "ls")]),
                "function_call"
            ),
            output("call_1", "a.txt\nb.txt\n", false),
            reply(json!([shell("call_2", "make test")]), "function_call"),
            output("call_2", "boom\n\nCommand exited with code 2", true),
            reply(json!([read]), "function_call"),
            result("call_3", "granite", false),
            reply(json!([text("The tests fail.")]), "end"),
        ]
    );
}

// Prevents: a record of a voice talk shown as the person's words, in a chat
// that goes on from the agent's own session.
#[test]
fn what_was_said_aloud_is_known_by_the_harnesss_own_words() {
    let harness = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../harness/src/said.rs"
    ));
    let head = format!("const HEAD: &str = \"{SAID_ALOUD}");
    assert!(harness.contains(&head), "{head}");
    let hooks = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../harness/src/hooks/prompt_note.rs"
    ));
    let head = format!("const HEAD: &str = \"{HOOK_NOTE}");
    assert!(hooks.contains(&head), "{head}");
}

#[test]
fn the_note_and_the_earlier_conversation_are_stripped() {
    let d = Duration::from_secs(600);
    let plain = iii_cli_note(d, None);
    let before = iii_cli_note_before_context(d, None, None);
    let context = &format!(
        "{FRAMING}\n<earlier_conversation>\n[person] the old ask\n</earlier_conversation>"
    );
    let left_out = "Items left out for size: 3 (entries e_1 to e_3).";
    assert_eq!(strip_iii(&format!("{plain}\nhello")), "hello");
    assert_eq!(
        strip_iii(&format!("{before}\n{context}\n{left_out}\nhello")),
        "hello"
    );
    assert_eq!(strip_iii(&format!("{before}\n{context}\nhello")), "hello");
    for only_iii in [
        plain.clone(),
        before.clone(),
        context.to_string(),
        format!("{context}\n{left_out}"),
        format!("{NOTE_HEAD}\na note cut short"),
        format!("{SAID_ALOUD}the last message you got.]\nSaid aloud: hi"),
        format!("{HOOK_NOTE}not from the person.]\nAna likes rye."),
    ] {
        assert_eq!(strip_iii(&only_iii), "");
    }
    let late = format!("a{context}"); // the block not at the start is the person's
    assert_eq!(strip_iii(&late), late);
    assert_eq!(strip_iii("  hello\n"), "  hello\n");
    // Antigravity: note, block and message as three chunks of one message.
    assert_eq!(
        history(vec![
            user_chunk(&before, None),
            user_chunk(context, None),
            user_chunk("hello", None)
        ])
        .rows,
        vec![user("hello")]
    );
}

#[test]
fn a_block_without_its_tag_is_stripped_too() {
    // The harness kept nothing of the earlier conversation: framing and the left-out line only.
    let before = iii_cli_note_before_context(Duration::from_secs(600), None, None);
    let block = format!("{FRAMING}\nItems left out for size: 3 (entries e_1 to e_3).");
    assert_eq!(strip_iii(&format!("{block}\nhello")), "hello");
    assert_eq!(strip_iii(&format!("{before}\n{block}\nhello")), "hello");
    assert_eq!(strip_iii(&block), "");
    assert!(history(vec![user_chunk(&block, None)]).rows.is_empty());
    let quoted = format!("hello, you said: {FRAMING}");
    assert_eq!(strip_iii(&quoted), quoted);
}

// Prevents: iii's own blocks shown as the end of what the person wrote, in a
// chat that goes on from the agent's session.
#[test]
fn what_iii_put_beside_a_message_is_not_glued_to_it() {
    let beside = [
        format!("{SAID_ALOUD}the last message you got.]\nSaid aloud: hi"),
        format!("{HOOK_NOTE}not from the person.]\nAna likes rye."),
    ];
    let h = history(vec![
        user_chunk("bake bread", Some("m1")),
        user_chunk(&beside[0], Some("m1")),
        user_chunk(&beside[1], Some("m1")),
    ]);
    assert_eq!(h.rows.len(), 1);
    let row = serde_json::to_string(&h.rows).unwrap();
    assert!(row.contains("bake bread"), "{row}");
    assert!(!row.contains("aloud") && !row.contains("rye"), "{row}");
}

// Prevents: the same where the agent keeps a prompt's texts as one, and a
// person's own words about such a block cut.
#[test]
fn what_iii_put_after_the_words_in_one_text_is_cut() {
    let aloud = format!("{SAID_ALOUD}the last message you got.]\nSaid aloud: hi");
    let note = format!("{HOOK_NOTE}not from the person.]\nAna likes rye.\n\nAnd plums.");
    for beside in [aloud.clone(), note.clone(), format!("{aloud}\n{note}")] {
        let glued = format!("bake bread\nfor two\n{beside}");
        let rows = history(vec![user_chunk(&glued, Some("m1"))]).rows;
        assert_eq!(rows, vec![user("bake bread\nfor two")], "{beside}");
    }
    for said in [
        format!("what is \"{HOOK_NOTE}not from the person.]\" in my chat?"),
        format!("I read:\n{HOOK_NOTE}and so on\nwhat is it?"),
    ] {
        let rows = history(vec![user_chunk(&said, Some("m1"))]).rows;
        assert_eq!(rows, vec![user(&said)]);
    }
}

#[test]
fn a_left_out_line_glued_to_the_persons_text_keeps_the_text() {
    let before = iii_cli_note_before_context(Duration::from_secs(600), None, None);
    let left_out = "Items left out for size: 3 (entries e_1 to e_3).";
    let tagged =
        format!("{FRAMING}\n<earlier_conversation>\nx\n</earlier_conversation>\n{left_out}");
    let tagless = format!("{FRAMING}\n{left_out}");
    for block in [tagged, tagless] {
        // One message id: the agent glues the prompt's blocks with no separator.
        let h = history(vec![
            user_chunk(&before, Some("m1")),
            user_chunk(&block, Some("m1")),
            user_chunk("hello\nworld", Some("m1")),
        ]);
        assert_eq!(h.rows, vec![user("hello\nworld")], "{block}");
        assert_eq!(h.first_message.as_deref(), Some("hello\nworld"));
    }
}

#[test]
fn a_persons_text_that_mentions_the_block_stays_whole() {
    for said in [
        "what does the <earlier_conversation> tag do?".to_string(),
        "is <earlier_conversation>this</earlier_conversation> kept?".to_string(),
        format!("hello, you wrote:\n{FRAMING}\n<earlier_conversation>\nx\n</earlier_conversation>"),
    ] {
        assert_eq!(strip_iii(&said), said);
        assert_eq!(
            history(vec![user_chunk(&said, None)]).rows,
            vec![user(&said)]
        );
    }
}

#[test]
fn an_oversized_persons_chunk_is_stripped_before_it_is_cut() {
    let before = iii_cli_note_before_context(Duration::from_secs(600), None, None);
    let body = "x".repeat(300 * 1024);
    let chunk = format!(
        "{before}\n{FRAMING}\n<earlier_conversation>\n{body}\n</earlier_conversation>\nhello"
    );
    assert_eq!(
        history(vec![user_chunk(&chunk, None)]).rows,
        vec![user("hello")]
    );
}

#[test]
fn a_picture_only_message_starts_a_turn_of_its_own() {
    let picture = || {
        json!({"sessionUpdate": "user_message_chunk",
               "content": {"type": "image", "mimeType": "image/png", "data": "AAAA"}})
    };
    let h = history(vec![
        user_chunk("a", None),
        agent_chunk("Noted.", None),
        picture(),
        agent_chunk("The screenshot shows a form.", None),
    ]);
    assert_eq!(
        h.rows,
        vec![
            user("a"),
            reply(json!([text("Noted.")]), "end"),
            reply(json!([text("The screenshot shows a form.")]), "end"),
        ]
    );
    let h = history(vec![
        user_chunk("a", None),
        picture(),
        user_chunk("b", None),
    ]);
    assert_eq!(h.rows, vec![user("a\n\nb")]);
    // A picture that opens a message with an id: the text after it with that id is kept.
    let mut marked = picture();
    marked["messageId"] = json!("m1");
    let h = history(vec![marked, user_chunk("see this", Some("m1"))]);
    assert_eq!(h.rows, vec![user("see this")]);
}

#[test]
fn a_message_that_is_only_the_note_writes_no_row_and_still_splits_the_replies() {
    for ids in [false, true] {
        let id = |s: &'static str| ids.then_some(s);
        let h = history(vec![
            user_chunk("first", id("u1")),
            agent_chunk("one", id("a1")),
            user_chunk(&note(), id("u2")),
            agent_chunk("two", id("a2")),
        ]);
        assert_eq!(
            h.rows,
            vec![
                user("first"),
                reply(json!([text("one")]), "end"),
                reply(json!([text("two")]), "end"),
            ],
            "ids: {ids}"
        );
    }
}

#[test]
fn chunks_without_an_id_are_one_message_until_another_kind() {
    let image = json!({"sessionUpdate": "user_message_chunk",
                       "content": {"type": "image", "mimeType": "image/png", "data": "AAAA"}});
    let h = history(vec![
        user_chunk("a", None),
        image,
        user_chunk("b", None),
        agent_chunk("x", None),
        user_chunk("c", None),
        user_chunk("d", Some("m1")),
        user_chunk("e", Some("m1")),
        user_chunk("f", Some("m2")),
    ]);
    assert_eq!(
        h.rows,
        vec![
            user("a\n\nb"),
            reply(json!([text("x")]), "end"),
            user("c"),
            user("de"),
            user("f"),
        ]
    );
}

#[test]
fn an_update_for_an_unknown_call_and_non_text_chunks_add_nothing() {
    let ghost = with_content(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "ghost", "status": "completed"}),
        "boo",
    );
    let image = json!({"sessionUpdate": "agent_message_chunk",
                       "content": {"type": "image", "mimeType": "image/png", "data": "AAAA"}});
    let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
    let h = history(vec![
        ghost,
        image,
        usage,
        thought_chunk("", None),
        user_chunk("hi", None),
    ]);
    assert_eq!(h.rows, vec![user("hi")]);
}

#[test]
fn a_call_the_replay_never_finished_shows_as_failed() {
    let h = history(vec![user_chunk("go", None), call("c1", "read", "pending")]);
    assert_eq!(h.rows[2], result("c1", NO_RESULT, true));
}

#[test]
fn a_call_left_open_fails_before_the_next_persons_message() {
    let h = history(vec![
        user_chunk("go", None),
        call("c1", "read", "pending"),
        user_chunk("next", None),
        agent_chunk("done", None),
    ]);
    assert_eq!(
        h.rows,
        vec![
            user("go"),
            reply(json!([read_block("c1")]), "end"),
            result("c1", NO_RESULT, true),
            user("next"),
            reply(json!([text("done")]), "end"),
        ]
    );
}

#[test]
fn each_persons_message_starts_a_turn_of_its_own() {
    let plan = |status: &str| json!({"sessionUpdate": "plan", "entries": [{"content": "Read", "priority": "medium", "status": status}]});
    let plan_rows = |id: &str, checklist: &str| {
        let block = json!({"type": "function_call", "id": id, "function_id": "agent::plan",
                           "arguments": {"title": "Plan", "kind": "plan"}});
        [
            reply(json!([block]), "function_call"),
            json!({"role": "function_result", "function_call_id": id, "function_id": "agent::plan",
                   "content": [text(checklist)], "details": null, "is_error": false, "timestamp": NOW}),
        ]
    };
    let h = history(vec![
        user_chunk("a", None),
        plan("pending"),
        with_content(call("c1", "read", "completed"), "one"),
        user_chunk("b", None),
        plan("completed"),
        with_content(call("c1", "read", "completed"), "two"),
    ]);
    let mut expected = vec![user("a")];
    expected.extend(plan_rows("plan_history_1", "Plan: 0 of 1 done\n[ ] Read"));
    expected.push(reply(json!([read_block("c1")]), "function_call"));
    expected.push(result("c1", "one", false));
    expected.push(user("b"));
    expected.extend(plan_rows("plan_history_2", "Plan: 1 of 1 done\n[x] Read"));
    expected.push(reply(json!([read_block("c1")]), "function_call"));
    expected.push(result("c1", "two", false));
    assert_eq!(h.rows, expected);
}

#[test]
fn an_oversized_chunk_and_tool_call_are_cut_when_collected() {
    let raw = json!({"content": "x".repeat(300 * 1024)});
    let mut edit = call("c1", "edit", "pending");
    edit["rawInput"] = raw.clone();
    let mut read = call("c2", "read", "completed");
    read["rawOutput"] = json!("y".repeat(300 * 1024));
    let h = history(vec![
        user_chunk("go", None),
        agent_chunk(&"é".repeat(200 * 1024), None),
        edit,
        read,
    ]);
    let said = h.rows[1]["content"][0]["text"].as_str().unwrap();
    assert!(said.ends_with(TRUNCATED));
    assert_eq!(said.len(), MAX_UPDATE_BYTES + TRUNCATED.len());
    let n = serde_json::to_string(&raw).unwrap().len();
    assert_eq!(
        h.rows[1]["content"][1]["arguments"]["input"],
        json!({"truncated": format!("{n} bytes")})
    );
    let c2 = h
        .rows
        .iter()
        .find(|r| r["function_call_id"] == "c2")
        .unwrap();
    let out = c2["content"][0]["text"].as_str().unwrap();
    assert!(out.starts_with("\"yyy"), "{}", &out[..10]);
    assert!(out.ends_with(TRUNCATED));
    assert_eq!(out.len(), MAX_UPDATE_BYTES + TRUNCATED.len());
}

#[test]
fn a_huge_diff_or_picture_keeps_the_earlier_turns() {
    let picture = json!({"sessionUpdate": "user_message_chunk",
        "content": {"type": "image", "mimeType": "image/png", "data": "A".repeat(5 * 1024 * 1024)}});
    let mut updates = vec![picture];
    for i in 0..3 {
        updates.push(user_chunk(&format!("u{i}"), None));
        updates.push(agent_chunk(&format!("a{i}"), None));
    }
    updates.push(call("c1", "edit", "pending"));
    updates.push(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "diff", "path": "/work/app/big.txt", "oldText": "", "newText": "x".repeat(5 * 1024 * 1024)}]}));
    let h = history(updates);
    assert!(!h.cut);
    let users: Vec<&Value> = h
        .rows
        .iter()
        .filter(|r| r["role"] == "user")
        .map(|r| &r["content"][0]["text"])
        .collect();
    assert_eq!(users, [&json!("u0"), &json!("u1"), &json!("u2")]);
    let c1 = h
        .rows
        .iter()
        .find(|r| r["function_call_id"] == "c1")
        .unwrap();
    assert_eq!(c1["content"][0]["text"], "Edited /work/app/big.txt");
}

#[test]
fn past_4_mib_the_oldest_updates_go_and_the_history_starts_at_a_person() {
    let mut updates = Vec::new();
    for i in 0..20 {
        updates.push(user_chunk(&format!("{i} {}", "x".repeat(250 * 1024)), None));
        updates.push(agent_chunk(&format!("{i}"), None));
    }
    let h = history(updates);
    assert!(h.cut);
    assert_eq!(h.rows.len(), 32);
    assert_eq!(h.rows[0]["role"], "user");
    assert!(
        h.rows[0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("4 ")
    );
}

#[test]
fn past_2000_rows_the_oldest_go_and_the_history_starts_at_a_person() {
    let mut updates = Vec::new();
    for i in 0..1000 {
        updates.push(user_chunk(&format!("u{i}"), None));
        updates.push(agent_chunk(&format!("a{i}"), None));
    }
    updates.push(user_chunk("u1000", None));
    let h = history(updates);
    assert!(h.cut);
    assert_eq!(h.rows.len(), 1999);
    assert_eq!(h.rows[0], user("u1"));
}

#[test]
fn a_cut_with_no_person_left_writes_nothing() {
    let mut updates = vec![user_chunk("u", None)];
    for _ in 0..17 {
        updates.push(agent_chunk(&"a".repeat(250 * 1024), None));
    }
    let h = history(updates);
    assert!(h.cut);
    assert!(h.rows.is_empty());
    assert_eq!(h.messages, 0);
    assert_eq!(h.first_message, None);
}

#[test]
fn a_cut_keeps_the_rows_before_its_first_person_apart() {
    let mut updates = vec![user_chunk("u", None)];
    for _ in 0..17 {
        updates.push(agent_chunk(&"a".repeat(250 * 1024), None));
    }
    let h = history(updates);
    assert!(h.rows.is_empty());
    assert_eq!(h.before.len(), 1);
    assert_eq!(h.before[0]["role"], "assistant");

    let mut updates = Vec::new();
    for i in 0..20 {
        updates.push(user_chunk(&format!("{i} {}", "x".repeat(250 * 1024)), None));
        updates.push(agent_chunk(&format!("{i}"), None));
    }
    let h = history(updates);
    assert_eq!(h.before, [reply(json!([text("3")]), "end")]);
    assert_eq!(h.rows[0]["role"], "user");

    let h = history(vec![user_chunk("u", None), agent_chunk("a", None)]);
    assert!(h.before.is_empty());
}

#[test]
fn messages_count_text_rows_and_the_first_message_is_cut_to_300_characters() {
    let h = history(vec![
        user_chunk(&"é".repeat(301), None),
        thought_chunk("hmm", None),
        with_content(call("c1", "read", "completed"), "ok"),
        agent_chunk("done", None),
    ]);
    assert_eq!(h.messages, 2);
    assert_eq!(h.first_message, Some("é".repeat(300)));
}

#[test]
fn batches_hold_200_rows_or_1_mib_and_a_larger_row_goes_alone() {
    let sizes = |rows: &[Value]| batches(rows).iter().map(|b| b.len()).collect::<Vec<_>>();
    let small: Vec<Value> = (0..450).map(|i| json!({"n": i})).collect();
    assert_eq!(sizes(&small), [200, 200, 50]);
    let big = json!({"t": "x".repeat(400 * 1024)});
    assert_eq!(sizes(&[big.clone(), big.clone(), big]), [2, 1]);
    let huge = json!({"t": "x".repeat(2 * 1024 * 1024)});
    assert_eq!(sizes(&[json!(1), huge, json!(2)]), [1, 1, 1]);
}

async fn load(s: &Started) -> Loaded {
    let entry = s.manager.entry("fake").await.unwrap();
    let folder = s.folder.path().to_str().unwrap();
    s.manager.load_history(&entry, "ses_7", folder).await
}

fn loading(answer: Value) -> Value {
    json!({"before": {"session/load": opencode_replay(&note())}, "answers": {"session/load": answer}})
}

#[tokio::test]
async fn the_loader_collects_what_the_agent_replays_before_it_answers() {
    let mut replayed = opencode_replay(&note());
    // A sub-agent's update, on its own session: dropped.
    replayed.insert(
        3,
        json!({"sessionUpdate": "agent_message_chunk", "session": "child-1", "content": {"type": "text", "text": "a sub-agent"}}),
    );
    // After the answer: live, not history.
    let after = json!([agent_chunk("after the answer", None), {"sessionUpdate": "available_commands_update", "availableCommands": []}]);
    let s = boot(
        json!({"before": {"session/load": replayed}, "after": {"session/load": after}}),
        json!({}),
        fast_run(),
    )
    .await;
    let starts = s.agent.envs().len();
    let Loaded::Replayed(h) = load(&s).await else {
        panic!("a replay")
    };
    assert_eq!(
        untimed(&h.rows),
        untimed_rows(opencode_replay(&note()), "acp-fake")
    );
    assert_eq!(s.methods(), ["initialize", "session/load"]);
    let load_params = s
        .log()
        .into_iter()
        .find(|f| f["method"] == "session/load")
        .unwrap()["params"]
        .clone();
    assert_eq!(
        load_params,
        json!({"sessionId": "ses_7", "cwd": s.folder.path(), "mcpServers": []})
    );
    assert_eq!(s.agent.envs().len(), starts + 1);
    assert_eq!(
        s.agent.cwds().last().unwrap(),
        &s.folder.path().canonicalize().unwrap()
    );
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the loader left its agent running"
    );
}

#[tokio::test]
async fn an_agent_that_cannot_load_is_told_apart() {
    let init = json!({"result": {"agentCapabilities": {"sessionCapabilities": {"resume": {}}}}});
    let s = boot(
        json!({"answers": {"initialize": init}}),
        json!({}),
        fast_run(),
    )
    .await;
    assert_eq!(load(&s).await, Loaded::CannotLoad);
    assert_eq!(s.methods(), ["initialize"]);
}

#[tokio::test]
async fn an_error_or_a_sign_in_refusal_fails_with_one_sentence() {
    let gone = json!({"error": {"code": -32603, "message": "session gone"}});
    let s = boot(loading(gone), json!({}), fast_run()).await;
    assert_eq!(
        load(&s).await,
        Loaded::Failed("session/load failed: session gone".into())
    );
    let sign_in = json!({"error": {"code": -32000, "message": "Authentication required"}});
    let s = boot(loading(sign_in), json!({}), fast_run()).await;
    assert_eq!(
        load(&s).await,
        Loaded::Failed("session/load failed: Authentication required".into())
    );
}

#[tokio::test]
async fn a_load_past_the_budget_fails_and_the_process_is_gone() {
    let s = boot(loading(json!({"hang": true})), json!({}), fast_run()).await;
    let started = Instant::now();
    let Loaded::Failed(m) = load(&s).await else {
        panic!("a failure")
    };
    let elapsed = started.elapsed();
    assert!(m.starts_with("session/load got no answer within"), "{m}");
    // The test budget is 2 s (support::options), the stop grace 300 ms.
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
        "{elapsed:?}"
    );
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the loader left its agent running"
    );
}

#[tokio::test]
async fn an_agent_that_exits_fails_with_its_last_words() {
    let mut script = loading(json!({"exit": 3}));
    script["stderr"] = json!(["the store is gone"]);
    let s = boot(script, json!({}), fast_run()).await;
    let Loaded::Failed(m) = load(&s).await else {
        panic!("a failure")
    };
    assert!(m.starts_with("session/load failed"), "{m}");
    assert!(m.contains("the store is gone"), "{m}");
}

#[tokio::test]
async fn a_question_during_the_replay_is_answered_unseen_and_the_load_goes_on() {
    let permission = json!({
        "toolCall": {"toolCallId": "t1", "title": "Read the store"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}],
    });
    let script = json!({
        "before": {"session/load": opencode_replay(&note())},
        "ask_before": {"session/load": permission},
    });
    let s = boot(script, json!({}), fast_run()).await;
    let Loaded::Replayed(h) = load(&s).await else {
        panic!("a replay")
    };
    assert_eq!(h.messages, 6);
    let cancelled =
        json!({"jsonrpc": "2.0", "id": "perm-1", "result": {"outcome": {"outcome": "cancelled"}}});
    assert!(s.log().contains(&cancelled), "{:?}", s.log());
}

#[tokio::test]
async fn a_missing_command_fails_with_the_turns_sentence() {
    let s = boot(
        loading(json!({})),
        json!({"command": "/nonexistent/fake-acp"}),
        fast_run(),
    )
    .await;
    assert_eq!(
        load(&s).await,
        Loaded::Failed("`/nonexistent/fake-acp` was not found on the worker's PATH.".into())
    );
}
