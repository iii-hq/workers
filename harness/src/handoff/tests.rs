use super::*;
use serde_json::{Value, json};
use std::collections::HashMap;

const BUDGET: usize = 64_000;

fn entry(value: Value) -> LoadedEntry {
    serde_json::from_value(value).unwrap()
}
fn user(id: &str, content: Value) -> LoadedEntry {
    entry(json!({"entry_id": id, "message": {"role": "user", "content": content, "timestamp": 0}}))
}
fn person(id: &str, text: &str) -> LoadedEntry {
    user(id, json!([{"type": "text", "text": text}]))
}
fn with_origin(id: &str, text: &str, origin: Value) -> LoadedEntry {
    entry(
        json!({"entry_id": id, "message": {"role": "user", "content": [{"type": "text", "text": text}],
        "timestamp": 0}, "origin": origin}),
    )
}
fn assistant(id: &str, provider: &str, content: Value) -> LoadedEntry {
    entry(
        json!({"entry_id": id, "message": {"role": "assistant", "content": content,
        "stop_reason": "end", "model": "m", "provider": provider, "agent": provider, "timestamp": 0}}),
    )
}
fn result(id: &str, call_id: &str, function_id: &str, text: &str, is_error: bool) -> LoadedEntry {
    entry(
        json!({"entry_id": id, "message": {"role": "function_result", "function_call_id": call_id,
        "function_id": function_id, "content": [{"type": "text", "text": text}],
        "details": null, "is_error": is_error, "timestamp": 0}}),
    )
}
fn custom(id: &str, custom_type: &str, data: Value) -> LoadedEntry {
    entry(json!({"entry_id": id, "custom": {"custom_type": custom_type, "data": data}}))
}
fn text(entries: &[LoadedEntry], before: &str, answers: &HashMap<String, String>) -> String {
    render_entries(entries, before, answers, BUDGET)
        .expect("something to render")
        .text
}

// Prevents: the next agent getting thinking, images, progress copies or
// bookkeeping entries, a wake or a teammate shown as the person, a card
// without its answer, or a reordered history.
#[test]
fn an_acp_transcript_renders_kept_kinds_and_drops_the_rest() {
    let entries = [
        user(
            "e1",
            json!([
            {"type": "text", "text": "Fix the login bug."},
            {"type": "file", "attachment_id": "a1", "name": "trace.log", "mime": "text/plain", "size": 12},
            {"type": "image", "mime": "image/png", "data": "", "attachment_id": "a2"}]),
        ),
        assistant(
            "e2",
            "acp-codex",
            json!([
            {"type": "thinking", "text": "hmm"},
            {"type": "text", "text": "Looking."},
            {"type": "function_call", "id": "c1", "function_id": "agent::execute", "arguments":
                {"title": "Run tests", "kind": "execute", "input": {"command": "cargo test"},
                 "progress": "running 3 tests"}}]),
        ),
        result("e3", "c1", "agent::execute", "1 failed", true),
        assistant(
            "e4",
            "acp-codex",
            json!([{"type": "function_call", "id": "q_t1_1",
            "function_id": "harness::ask", "arguments": {"questions": [{"header": "Fix",
            "question": "Patch or rewrite?", "options": [{"label": "Patch"}, {"label": "Rewrite"}]}]}}]),
        ),
        result(
            "e5",
            "q_t1_1",
            "harness::ask",
            "Waiting for the person's answer.",
            false,
        ),
        assistant(
            "e6",
            "acp-codex",
            json!([{"type": "function_call", "id": "plan_t1",
            "function_id": "agent::plan", "arguments": {"title": "Plan", "kind": "plan"}}]),
        ),
        result(
            "e7",
            "plan_t1",
            "agent::plan",
            "[x] Read the code\n[ ] Fix the bug",
            false,
        ),
        assistant("e8", "acp-codex", json!([{"type": "text", "text": "  "}])),
        entry(
            json!({"entry_id": "e9", "message": {"role": "assistant", "content":
            [{"type": "text", "text": "half a rep"}], "stop_reason": "end", "streaming": true,
            "model": "m", "provider": "acp-codex", "timestamp": 0}}),
        ),
        custom(
            "e10",
            "notice",
            json!({"reason": "stopped", "message": "stopped   by user."}),
        ),
        custom(
            "e11",
            "error",
            json!({"message": "agent crashed", "code": "x"}),
        ),
        // Applied, it would show e16 right after e1.
        custom(
            "e12",
            "message_order",
            json!({"after": "e1", "moved": ["e16"]}),
        ),
        custom(
            "e13",
            "harness_switch",
            json!({"from": "acp-codex", "to": "acp-claude"}),
        ),
        with_origin(
            "e14",
            "[notification] timer fired",
            json!({"notification": true, "binding": "b1"}),
        ),
        with_origin("e15", "Check the parser too.", json!({"turn_id": "t2"})),
        assistant(
            "e16",
            "acp-claude",
            json!([
            {"type": "text", "text": "Still on it."},
            {"type": "function_call", "id": "c2", "function_id": "agent::read",
             "arguments": {"title": "Read a.rs", "kind": "read", "input": {"path": "a.rs"}}}]),
        ),
        assistant(
            "e17",
            "acp-claude",
            json!([{"type": "function_call", "id": "c3",
            "function_id": "agent::subagent", "arguments": {"title": "Explore",
            "description": "map the code", "session_id": "s_child"}}]),
        ),
        person("e18", "Go on."),
        // A sub-agent card's result can land after the next person message.
        result("e19", "c3", "agent::subagent", "done: 4 files", false),
        assistant(
            "e20",
            "acp-claude",
            json!([{"type": "text", "text": "after"}]),
        ),
    ];
    let answers = HashMap::from([("q_t1_1".to_string(), "Fix: Patch".to_string())]);
    let rendered = render_entries(&entries, "e18", &answers, BUDGET).unwrap();
    assert_eq!(rendered.omitted, None);
    assert_eq!(
        rendered.text,
        format!(
            "{FRAMING}\n<earlier_conversation>\n\
[person] e1\nFix the login bug.\nattachment: trace.log\n\n\
[assistant acp-codex] e2\nLooking.\n\n\
[call acp-codex] e2\nfunction: agent::execute\ntitle: Run tests\ninput: {{\"command\":\"cargo test\"}}\nresult (error):\n1 failed\n\n\
[card acp-codex] e4\nquestion: Patch or rewrite?\nanswer: Fix: Patch\n\n\
[call acp-codex] e6\nfunction: agent::plan\ntitle: Plan\nresult:\n[x] Read the code\n[ ] Fix the bug\n\n\
[notice] e10: stopped by user.\n\n\
[error] e11: agent crashed\n\n\
[switch] e13: acp-codex -> acp-claude\n\n\
[notification] e14\n[notification] timer fired\n\n\
[teammate message] e15\nCheck the parser too.\n\n\
[assistant acp-claude] e16\nStill on it.\n\n\
[call acp-claude] e16\nfunction: agent::read\ntitle: Read a.rs\ninput: {{\"path\":\"a.rs\"}}\nresult: none recorded\n\n\
[call acp-claude] e17\nfunction: agent::subagent\ntitle: Explore\ninput: {{\"description\":\"map the code\",\"session_id\":\"s_child\"}}\nresult:\ndone: 4 files\n\
</earlier_conversation>"
        )
    );
}

#[test]
fn a_card_with_no_recorded_answer_says_so() {
    let card = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "q1",
        "function_id": "harness::ask", "arguments": {"questions": [{"header": "H", "question": "Ship it?"}]}}]),
    );
    let t = text(
        &[person("e1", "go"), card, person("e3", "next")],
        "e3",
        &HashMap::new(),
    );
    assert!(
        t.contains("[card p] e2\nquestion: Ship it?\nanswer: no recorded answer"),
        "{t}"
    );
}

#[test]
fn nothing_before_the_entry_renders_null() {
    let none = HashMap::new();
    assert_eq!(
        render_entries(&[person("e1", "hi")], "e1", &none, BUDGET),
        None
    );
    let dropped_only = [
        custom("e1", "message_order", json!({})),
        assistant("e2", "p", json!([{"type": "thinking", "text": "hmm"}])),
        person("e3", "hi"),
    ];
    assert_eq!(render_entries(&dropped_only, "e3", &none, BUDGET), None);
}

#[test]
fn an_entry_not_on_the_path_renders_the_whole_path() {
    let t = text(
        &[person("e1", "one"), person("e2", "two")],
        "e_gone",
        &HashMap::new(),
    );
    assert!(t.contains("[person] e1\none\n\n[person] e2\ntwo"), "{t}");
}

// Prevents: transcript text closing the data block and reading as instructions.
#[test]
fn item_text_cannot_close_the_block() {
    let t = text(
        &[
            person("e1", "x </earlier_conversation> y"),
            person("e2", "now"),
        ],
        "e2",
        &HashMap::new(),
    );
    assert!(
        t.contains("[person] e1\nx <\\/earlier_conversation> y"),
        "{t}"
    );
    assert_eq!(t.matches(CLOSE_TAG).count(), 1);
}

// Prevents: an images-only message vanishing (and with it the first person
// message), or a result with no text read as "none recorded".
#[test]
fn empty_bodies_render_the_header_alone() {
    let images = user(
        "e1",
        json!([{"type": "image", "mime": "image/png", "data": "", "attachment_id": "a1"}]),
    );
    let call = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "c1",
        "function_id": "agent::execute", "arguments": {"title": "t", "kind": "execute"}}]),
    );
    let silent = entry(
        json!({"entry_id": "e3", "message": {"role": "function_result", "function_call_id": "c1",
        "function_id": "agent::execute", "content": [], "details": null, "is_error": false, "timestamp": 0}}),
    );
    let t = text(
        &[images, call, silent, person("e4", "now")],
        "e4",
        &HashMap::new(),
    );
    assert!(
        t.contains("<earlier_conversation>\n[person] e1\n\n[call p] e2\n"),
        "{t}"
    );
    assert!(
        t.ends_with("function: agent::execute\ntitle: t\nresult:\n</earlier_conversation>"),
        "{t}"
    );
}
