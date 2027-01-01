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
// bookkeeping entries, a notification or a teammate shown as the person, a card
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
            json!({"from": "acp-codex", "to": "acp-opencode"}),
        ),
        with_origin(
            "e14",
            "[notification] timer fired",
            json!({"notification": true, "binding": "b1"}),
        ),
        with_origin("e15", "Check the parser too.", json!({"turn_id": "t2"})),
        assistant(
            "e16",
            "acp-opencode",
            json!([
            {"type": "text", "text": "Still on it."},
            {"type": "function_call", "id": "c2", "function_id": "agent::read",
             "arguments": {"title": "Read a.rs", "kind": "read", "input": {"path": "a.rs"}}}]),
        ),
        assistant(
            "e17",
            "acp-opencode",
            json!([{"type": "function_call", "id": "c3",
            "function_id": "agent::subagent", "arguments": {"title": "Explore",
            "description": "map the code", "session_id": "s_child"}}]),
        ),
        person("e18", "Go on."),
        // A sub-agent card's result can land after the next person message.
        result("e19", "c3", "agent::subagent", "done: 4 files", false),
        assistant(
            "e20",
            "acp-opencode",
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
[switch] e13: acp-codex -> acp-opencode\n\n\
[notification] e14\n[notification] timer fired\n\n\
[teammate message] e15\nCheck the parser too.\n\n\
[assistant acp-opencode] e16\nStill on it.\n\n\
[call acp-opencode] e16\nfunction: agent::read\ntitle: Read a.rs\ninput: {{\"path\":\"a.rs\"}}\nresult: none recorded\n\n\
[call acp-opencode] e17\nfunction: agent::subagent\ntitle: Explore\ninput: {{\"description\":\"map the code\",\"session_id\":\"s_child\"}}\nresult:\ndone: 4 files\n\
</earlier_conversation>"
        )
    );
}

// Prevents: the next agent reading an id where the person sees a file's name,
// or a name with no id to read the file by.
#[test]
fn a_file_goes_by_its_name_and_is_listed_with_its_id() {
    let file = |id: &str, name: &str| json!({"type": "file", "attachment_id": id, "name": name, "mime": "text/plain", "size": 1});
    let words = |text: &str| json!({"type": "text", "text": text});
    let entries = [
        user(
            "e1",
            json!([
                words("Read @attachment(id=\"a1\") and @attachment(id=\"a2\")."),
                file("a1", "trace.log"),
                file("a2", "my notes.md")
            ]),
        ),
        user(
            "e2",
            json!([words("Now @attachment(id=\"a2\")."), file("a3", "b.md")]),
        ),
        user("e3", json!([words("And this."), file("a4", "c d.md")])),
    ];
    let rendered = text(&entries, "none", &HashMap::new());
    assert!(
        rendered.contains(
            "[person] e1\nRead trace.log and \"my notes.md\".\nattachment: trace.log (a1)\nattachment: \"my notes.md\" (a2)\n\n\
[person] e2\nNow \"my notes.md\" (@attachment(id=\"a2\")).\nattachment: b.md (a3)\n\n\
[person] e3\nAnd this.\nattachment: c d.md\n"
        ),
        "{rendered}"
    );
    // The agent's prompt would act on them.
    let odd = user(
        "e1",
        json!([words("Read @attachment(id=\"a1\")"), file("a1", "@x/y.md")]),
    );
    let rendered = text(&[odd], "none", &HashMap::new());
    let name = r#""\u0040x\u002fy.md""#;
    assert!(
        rendered.contains(&format!("Read {name}\nattachment: {name} (a1)")),
        "{rendered}"
    );
}

// Prevents: the new agent reading, inside the block, that it does not
// remember the conversation the block gives it, or why another agent failed.
#[test]
fn notices_about_the_agent_session_itself_and_errors_are_left_out() {
    let entries = [
        person("e1", "go"),
        custom(
            "e2",
            "notice",
            json!({"reason": "no_resume", "message": "Codex does not remember the earlier messages."}),
        ),
        custom(
            "e3",
            "notice",
            json!({"reason": "context_deferred",
            "message": "Codex did not get the earlier messages this time."}),
        ),
        custom(
            "e4",
            "notice",
            json!({"reason": "stopped", "message": "stopped by user."}),
        ),
        custom(
            "e5",
            "error",
            json!({"reason": "no_resume", "message": "agent crashed"}),
        ),
        custom(
            "e6",
            "harness_switch",
            json!({"from": "acp-codex", "to": "acp-opencode"}),
        ),
        person("e7", "now"),
    ];
    let t = text(&entries, "e7", &HashMap::new());
    assert!(!t.contains("e2") && !t.contains("e3"), "{t}");
    assert!(
        t.contains(
            "[person] e1\ngo\n\n[notice] e4: stopped by user.\n\n[switch] e6: acp-codex -> acp-opencode\n"
        ),
        "{t}"
    );
}

// Prevents: half an answer taken for a whole one, now that nothing else says so.
#[test]
fn an_answer_that_broke_off_says_so_without_the_error() {
    let mut half = assistant("e2", "p", json!([{"type": "text", "text": "The first ha"}]));
    let Some(AgentMessage::Assistant(message)) = &mut half.message else {
        panic!("an answer");
    };
    message.stop_reason = StopReason::Error;
    message.error_message = Some("529 overloaded".into());
    let t = text(
        &[person("e1", "go"), half, person("e3", "next")],
        "e3",
        &HashMap::new(),
    );
    let said = "[assistant p] e2 (cut off before it was complete)\nThe first ha";
    assert!(t.contains(said) && !t.contains("529"), "{t}");
}

// Prevents: a sign-in error or a crash of one agent read by the next as its words.
#[test]
fn what_an_acp_agent_failed_on_is_no_part_of_its_answer() {
    let failed = |id: &str, said: &[&str]| {
        let blocks: Vec<Value> = said
            .iter()
            .map(|text| json!({"type": "text", "text": text}))
            .collect();
        let mut answer = assistant(id, "acp-codex", json!(blocks));
        let Some(AgentMessage::Assistant(message)) = &mut answer.message else {
            panic!("an answer");
        };
        message.stop_reason = StopReason::Error;
        answer
    };
    // As session-manager answers it: without an origin.
    let refusal = custom(
        "e6",
        "notice",
        json!({"reason": "refusal", "message": "Refused."}),
    );
    let entries = [
        person("e1", "go"),
        failed("e2", &["Codex isn't signed in."]),
        failed("e3", &["The first ha", "codex exited (code 1)."]),
        failed("e5", &["I can't help with that."]),
        refusal,
        person("e7", "next"),
    ];
    let t = text(&entries, "e7", &HashMap::new());
    assert!(!t.contains("signed in") && !t.contains("exited"), "{t}");
    assert!(!t.contains("e2"), "an answer that only failed: {t}");
    let half = "[assistant acp-codex] e3 (cut off before it was complete)\nThe first ha";
    assert!(t.contains(half), "{t}");
    let whole = "[assistant acp-codex] e5\nI can't help with that.";
    assert!(t.contains(whole), "{t}");
}

// Prevents: the last words of an answer taken for its error, or an error read as an
// answer, because the agent's worker lays it out in another way one day.
#[test]
fn an_answer_that_names_its_error_loses_that_and_nothing_else() {
    let failed = |provider: &str, said: &[&str], why: &str| {
        let blocks = said
            .iter()
            .map(|text| json!({"type": "text", "text": text}));
        let mut answer = assistant("e2", provider, json!(blocks.collect::<Vec<_>>()));
        let Some(AgentMessage::Assistant(message)) = &mut answer.message else {
            panic!("an answer");
        };
        message.stop_reason = StopReason::Error;
        message.error_message = Some(why.into());
        let entries = [person("e1", "go"), answer, person("e3", "next")];
        text(&entries, "e3", &HashMap::new())
    };
    let half = "e2 (cut off before it was complete)\nThe first ha";
    // Wherever it stands, and whoever the agent is.
    for said in [
        ["The first ha", "It exited."],
        ["It exited.", "The first ha"],
    ] {
        for provider in ["acp-codex", "other"] {
            let t = failed(provider, &said, "It exited.");
            assert!(t.contains(half) && !t.contains("exited"), "{t}");
        }
    }
    // Not in the answer's words at all: they stay whole.
    let t = failed("acp-codex", &["The first ha"], "It exited.");
    assert!(t.contains(half), "{t}");
}

#[test]
fn an_answer_that_ended_early_says_so_and_a_refusal_is_whole() {
    let ended = |stop_reason| {
        let mut answer = assistant("e2", "p", json!([{"type": "text", "text": "No"}]));
        let Some(AgentMessage::Assistant(message)) = &mut answer.message else {
            panic!("an answer");
        };
        message.stop_reason = stop_reason;
        let entries = [person("e1", "go"), answer, person("e3", "next")];
        text(&entries, "e3", &HashMap::new())
    };
    for early in [StopReason::Length, StopReason::Aborted] {
        let half = ended(early);
        let said = "e2 (cut off before it was complete)\nNo";
        assert!(half.contains(said), "{half}");
    }
    let refusal = ended(StopReason::Error);
    assert!(refusal.contains("[assistant p] e2\nNo"), "{refusal}");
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

// Prevents: a close tag in another case or spacing ending the data block for
// a model that reads tags loosely.
#[test]
fn the_close_tag_is_escaped_in_any_case() {
    let spellings =
        "a </Earlier_Conversation> b </EARLIER_CONVERSATION > c </earlier_conversation\nd </div>";
    let call = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "c1",
        "function_id": "agent::execute", "arguments": {"title": "t", "kind": "execute"}}]),
    );
    let t = text(
        &[
            person("e1", spellings),
            call,
            result("e3", "c1", "agent::execute", spellings, false),
            person("e4", "now"),
        ],
        "e4",
        &HashMap::new(),
    );
    let escaped = "a <\\/Earlier_Conversation> b <\\/EARLIER_CONVERSATION > c <\\/earlier_conversation\nd </div>";
    assert!(t.contains(&format!("[person] e1\n{escaped}")), "{t}");
    assert!(t.contains(&format!("result:\n{escaped}")), "{t}");
    // Only the block's own close tag is left, in any case.
    assert_eq!(
        t.to_ascii_lowercase()
            .matches("</earlier_conversation")
            .count(),
        1,
        "{t}"
    );
    assert!(t.ends_with(CLOSE_TAG), "{t}");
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

#[test]
fn cut_keeps_a_sixty_percent_head_and_a_forty_percent_tail() {
    let digits = "0123456789".repeat(10);
    assert_eq!(cut(&digits, 10), "012345\n[90 bytes omitted]\n6789");
    assert_eq!(cut("short", 10), "short");
}

#[test]
fn cut_lands_on_character_boundaries() {
    assert_eq!(cut(&"é".repeat(10), 5), "é\n[16 bytes omitted]\né");
}

#[test]
fn limits_are_a_quarter_and_an_eighth_capped_at_8_kib() {
    assert_eq!(Limits::of(400).text, 100);
    assert_eq!(Limits::of(400).result, 50);
    assert_eq!(Limits::of(64_000).result, 8_000);
    assert_eq!(Limits::of(128_000).result, 8_192);
}

// Budget 400: a message text over 100 bytes and a result over 50 are cut.
// Prevents: one long child report near the end stopping the selection and
// dropping everything older.
#[test]
fn long_texts_and_long_results_are_cut_head_and_tail() {
    let long = format!("{}{}", "a".repeat(120), "b".repeat(80));
    let output = format!("{}{}", "c".repeat(60), "d".repeat(40));
    let call = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "c1",
        "function_id": "agent::execute", "arguments": {"title": "t", "kind": "execute"}}]),
    );
    let entries = [
        person("e1", &long),
        call,
        result("e3", "c1", "agent::execute", &output, false),
        person("e4", "next"),
    ];
    let t = render_entries(&entries, "e4", &HashMap::new(), 400)
        .unwrap()
        .text;
    let cut_long = format!(
        "{}\n[100 bytes omitted]\n{}",
        "a".repeat(60),
        "b".repeat(40)
    );
    assert!(t.contains(&format!("[person] e1\n{cut_long}")), "{t}");
    assert!(
        t.contains(&format!(
            "result:\n{}\n[50 bytes omitted]\n{}",
            "c".repeat(30),
            "d".repeat(20)
        )),
        "{t}"
    );

    let notice = with_origin("e2", &long, json!({"notification": true, "binding": "b1"}));
    let t = render_entries(
        &[person("e1", "go"), notice, person("e3", "now")],
        "e3",
        &HashMap::new(),
        400,
    )
    .unwrap()
    .text;
    assert!(t.contains(&format!("[notification] e2\n{cut_long}")), "{t}");
}

#[test]
fn a_call_input_is_cut_to_1024_bytes_of_compact_json() {
    let call = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "c1", "function_id": "agent::edit",
        "arguments": {"title": "t", "kind": "edit", "input": {"data": "x".repeat(2000)}}}]),
    );
    let t = text(
        &[person("e1", "go"), call, person("e3", "now")],
        "e3",
        &HashMap::new(),
    );
    assert!(
        t.contains(&format!("input: {{\"data\":\"{}…\n", "x".repeat(1015))),
        "{t}"
    );
}

// ACP agents put the whole shell command in a call's title, and acp-client
// copies it into the permission card's question. Prevents: one huge command
// filling the budget so the new agent gets only the first message.
#[test]
fn a_huge_call_title_does_not_push_out_the_older_items() {
    let command = "x".repeat(70_000);
    let reply = |id: &str| assistant(id, "p", json!([{"type": "text", "text": "ok"}]));
    let entries = [
        person("e1", "first"),
        reply("e2"),
        person("e3", "second"),
        reply("e4"),
        person("e5", "third"),
        reply("e6"),
        assistant(
            "e7",
            "p",
            json!([{"type": "function_call", "id": "c1", "function_id": "agent::execute",
            "arguments": {"title": command, "kind": "execute", "input": {"command": command}}}]),
        ),
        assistant(
            "e8",
            "p",
            json!([{"type": "function_call", "id": "q1", "function_id": "harness::ask",
            "arguments": {"questions": [{"header": "Run", "question": command}]}}]),
        ),
        person("e9", "now"),
    ];
    let rendered = render_entries(&entries, "e9", &HashMap::new(), BUDGET).unwrap();
    assert_eq!(rendered.omitted, None);
    let t = rendered.text;
    for older in [
        "[assistant p] e2",
        "[person] e3\nsecond",
        "[assistant p] e4",
        "[person] e5\nthird",
        "[assistant p] e6",
    ] {
        assert!(t.contains(older), "{older} missing");
    }
    let line = |prefix: &str| {
        t.lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix} line"))
            .len()
    };
    assert!(line("title: ") <= INPUT_CAP + 16);
    assert!(line("question: ") <= INPUT_CAP + 16);
}

// Budget 64_000: a text limit of 16_000 bytes. Prevents: one long answer or
// notice stopping the selection and dropping the items around it.
#[test]
fn a_long_card_answer_and_a_long_notice_are_cut() {
    let card = assistant(
        "e2",
        "p",
        json!([{"type": "function_call", "id": "q1",
        "function_id": "harness::ask", "arguments": {"questions": [{"header": "H", "question": "Which?"}]}}]),
    );
    let entries = [
        person("e1", "first"),
        card,
        custom(
            "e3",
            "notice",
            json!({"reason": "stopped", "message": "n".repeat(100_000)}),
        ),
        assistant("e4", "p", json!([{"type": "text", "text": "after"}])),
        person("e5", "now"),
    ];
    let answers = HashMap::from([("q1".to_string(), "a".repeat(100_000))]);
    let rendered = render_entries(&entries, "e5", &answers, BUDGET).unwrap();
    assert_eq!(rendered.omitted, None);
    let t = rendered.text;
    let cut_of = |c: &str| {
        format!(
            "{}\n[84000 bytes omitted]\n{}",
            c.repeat(9_600),
            c.repeat(6_400)
        )
    };
    assert!(
        t.contains(&format!("question: Which?\nanswer: {}\n\n", cut_of("a"))),
        "answer not cut"
    );
    assert!(
        t.contains(&format!("[notice] e3: {}\n\n", cut_of("n"))),
        "notice not cut"
    );
    assert!(t.contains("[person] e1\nfirst"), "first message missing");
    assert!(t.contains("[assistant p] e4\nafter"), "reply missing");
}

// Each kept item costs its bytes plus 2. Budget 140 holds the first message
// (19) and the two newest replies (49 each), not a third.
#[test]
fn the_first_message_is_kept_and_one_range_in_the_middle_is_left_out() {
    let x = "x".repeat(30);
    let reply = |id: &str| assistant(id, "p", json!([{"type": "text", "text": x}]));
    let entries = [
        person("e1", "first"),
        reply("e2"),
        reply("e3"),
        reply("e4"),
        reply("e5"),
        person("e6", "now"),
    ];
    let rendered = render_entries(&entries, "e6", &HashMap::new(), 140).unwrap();
    assert_eq!(
        rendered.omitted,
        Some(Omitted {
            count: 2,
            from_entry_id: "e2".into(),
            to_entry_id: "e3".into()
        })
    );
    assert_eq!(
        rendered.text,
        format!(
            "{FRAMING}\n{OPEN_TAG}\n[person] e1\nfirst\n\n[assistant p] e4\n{x}\n\n[assistant p] e5\n{x}\n{CLOSE_TAG}\nItems left out for size: 2 (entries e2 to e3)."
        )
    );
}

// Prevents: the new agent not knowing what the person asked for last, as long
// results after it filled the budget. 140 holds the first message (19), the
// last one (18) and two replies (49 each).
#[test]
fn the_persons_last_message_is_kept_before_what_is_newest() {
    let x = "x".repeat(30);
    let reply = |id: &str| assistant(id, "p", json!([{"type": "text", "text": x}]));
    let entries = |asked: usize| {
        let mut entries = vec![person("e1", "first")];
        entries.extend(["e2", "e3", "e4", "e5"].map(reply));
        entries.insert(asked, person("e9", "then"));
        entries.push(person("e6", "now"));
        entries
    };
    let render = |asked: usize, budget: usize| {
        render_entries(&entries(asked), "e6", &HashMap::new(), budget).unwrap()
    };
    let replies = |ids: &[&str]| {
        let one = |id: &&str| format!("[assistant p] {id}\n{x}");
        ids.iter().map(one).collect::<Vec<_>>().join("\n\n")
    };
    // Items before it and after it are left out.
    let rendered = render(2, 140);
    assert_eq!(
        rendered.text,
        format!(
            "{FRAMING}\n{OPEN_TAG}\n[person] e1\nfirst\n\n[person] e9\nthen\n\n{}\n{CLOSE_TAG}\nItems left out for size: 2 (entries e2 to e3, except e9, which is above).",
            replies(&["e4", "e5"])
        )
    );
    let omitted = rendered.omitted.unwrap();
    assert_eq!(omitted.count, 2);
    assert_eq!(
        (omitted.from_entry_id, omitted.to_entry_id),
        ("e2".into(), "e3".into())
    );
    // A message whose entry has an origin isn't known to be the person's: the
    // line doesn't call the one before it their last.
    let mut newer = entries(2);
    newer.insert(4, with_origin("e7", "no, this", json!({"turn_id": "t2"})));
    let rendered = render_entries(&newer, "e6", &HashMap::new(), 140).unwrap();
    assert!(!rendered.text.contains("no, this"), "{}", rendered.text);
    assert!(
        rendered
            .text
            .ends_with("(entries e2 to e7, except e9, which is above)."),
        "{}",
        rendered.text
    );
    // Right after the first one, it is not between those left out.
    let rendered = render(1, 140);
    assert!(
        rendered
            .text
            .contains("first\n\n[person] e9\nthen\n\n[assistant p] e4")
    );
    assert!(
        rendered
            .text
            .ends_with("left out for size: 2 (entries e2 to e3).")
    );
    // Among the newest, it is there once and counts once.
    let rendered = render(4, 140);
    assert_eq!(rendered.text.matches("then").count(), 1);
    assert!(
        rendered
            .text
            .ends_with("left out for size: 2 (entries e2 to e3).")
    );
    // Too long even for itself, it goes with the rest.
    let rendered = render(2, 30);
    assert!(!rendered.text.contains("then"), "{}", rendered.text);
    assert_eq!(rendered.omitted.unwrap().count, 5);
}

// The head is every item up to and including the person's first message:
// a notification (24) and a teammate message (27) before it stay with it
// (19). Budget 120 then holds one reply (49). A teammate message is never the
// first person message.
#[test]
fn items_before_the_first_person_message_stay_with_it() {
    let x = "x".repeat(30);
    let reply = |id: &str| assistant(id, "p", json!([{"type": "text", "text": x}]));
    let entries = [
        with_origin("n1", "ping", json!({"notification": true, "binding": "b1"})),
        with_origin("t1", "hey", json!({"turn_id": "t0"})),
        person("e2", "first"),
        reply("e3"),
        reply("e4"),
        reply("e5"),
        person("e6", "now"),
    ];
    let rendered = render_entries(&entries, "e6", &HashMap::new(), 120).unwrap();
    assert_eq!(
        rendered.omitted,
        Some(Omitted {
            count: 2,
            from_entry_id: "e3".into(),
            to_entry_id: "e4".into()
        })
    );
    assert_eq!(
        rendered.text,
        format!(
            "{FRAMING}\n{OPEN_TAG}\n[notification] n1\nping\n\n[teammate message] t1\nhey\n\n[person] e2\nfirst\n\n[assistant p] e5\n{x}\n{CLOSE_TAG}\nItems left out for size: 2 (entries e3 to e4)."
        )
    );
}

// Prevents: a chat that can never send again because its history does not fit.
#[test]
fn a_budget_too_small_for_the_first_message_renders_the_framing_and_the_omitted_line() {
    let entries = [
        person("e1", "first"),
        assistant("e2", "p", json!([{"type": "text", "text": "ok"}])),
        person("e3", "again"),
        person("e4", "now"),
    ];
    let rendered = render_entries(&entries, "e4", &HashMap::new(), 16).unwrap();
    assert_eq!(
        rendered.text,
        format!("{FRAMING}\nItems left out for size: 3 (entries e1 to e3).")
    );
    assert_eq!(
        rendered.omitted,
        Some(Omitted {
            count: 3,
            from_entry_id: "e1".into(),
            to_entry_id: "e3".into()
        })
    );
}

// The deny lists refuse the prefix; the function must stay under it.
#[test]
fn the_render_id_is_under_the_handoff_prefix() {
    assert!(RENDER_ID.starts_with(HANDOFF_PREFIX), "{RENDER_ID}");
}

// Prevents: a hand-off that tells another agent less, or something else, for
// a message another chat sent.
#[test]
fn a_sender_changes_no_hand_off() {
    let mut entries = [
        person("e1", "Fix the login bug."),
        person("e2", "And the cap."),
    ];
    let before = text(&entries, "none", &HashMap::new());
    entries[0].sender = Some(crate::calling_chat::Sender::session(
        "s_2",
        Some("Other".into()),
    ));
    assert_eq!(text(&entries, "none", &HashMap::new()), before);
}
