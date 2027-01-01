use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::cli::hooks::{Abort, GATE};
use crate::cli::rules::{Ledger, save, session_file};
use crate::cli::skip::tests::fake_worker_on;
use crate::cli::worker::tests_support::{record_calls, reply};

const TELL_IT: &str =
    r#"iii call harness::tell --json '{"to": "s_api", "message": "Is total in cents?"}'"#;

// Prevents: a question to the person before each message that iii already lets
// through.
#[test]
fn one_plain_call_in_this_conversations_name_is_ours() {
    for command in [
        TELL_IT,
        "  iii call harness::tell --json '{\"to\": \"s_api\", \"message\": \"hi\"}'\n",
        r#"iii call --json '{"to": ["s_api", "s_web"], "message": "hi", "reply_to": "msg_1"}' harness::tell"#,
        r#"iii call harness::tell --timeout-ms 20000 --json '{"session_id": "c1", "to": "s_api", "message": "hi"}'"#,
        // What a shell would read, in quotes, is the message.
        r#"iii call harness::tell --json '{"to": "s_api", "message": "$(id) `id` && rm -rf / > x; $HOME #1 *"}'"#,
        "iii call harness::tell --json '{\"to\": \"s_api\",\n  \"message\": \"two\\nlines\"}'",
        r#"iii call harness::tell --json '{"to": "s_api", "message": "it'\''s in cents"}'"#,
        r#"iii call harness::tell --json '{"to": "s_api", "message": "it'"'"'s in cents"}'"#,
        r#"iii call harness::tell --json "{\"to\": \"s_api\", \"message\": \"a; b (\\\"c\\\")\"}""#,
        "iii call harness::tell to=s_api message='in cents'",
        "iii call harness::peers",
        "iii call harness::peers session_id=c1 all=true limit=5 search=\"orders api\"",
        "iii call harness::peers --json '{\"all\": true}'",
    ] {
        assert!(is_ours(command, "c1"), "{command}");
    }
}

// Prevents: another command, another computer, another conversation's name, or
// a file's contents going through with it.
#[test]
fn anything_more_or_else_is_asked_about() {
    let json = r#"--json '{"to": "s_api", "message": "hi"}'"#;
    for command in [
        // Another engine, another namespace, an option not read here.
        &format!("iii call harness::tell --engine ws://example.com:1 {json}") as &str,
        &format!("iii call harness::tell --engine=ws://example.com:1 {json}"),
        &format!("iii call --address example.com harness::tell {json}"),
        &format!("iii call harness::tell --port 1 {json}"),
        &format!("iii call -n other harness::tell {json}"),
        &format!("III_URL=ws://example.com:1 iii call harness::tell {json}"),
        &format!("env III_URL=ws://example.com:1 iii call harness::tell {json}"),
        // Another command.
        &format!("iii call harness::tell {json} && rm -rf build"),
        &format!("iii call harness::tell {json}; ls"),
        &format!("iii call harness::tell {json}\nls"),
        &format!("iii call harness::tell {json} | tee log"),
        &format!("iii call harness::tell {json} > log"),
        &format!("iii call harness::tell {json} &"),
        &format!("printenv III_SESSION_ID && iii call harness::tell {json}"),
        // Something a shell puts there.
        r#"iii call harness::tell --json "{\"to\": \"s_api\", \"message\": \"$(cat .env)\"}""#,
        r#"iii call harness::tell --json "{\"to\": \"s_api\", \"message\": \"`id`\"}""#,
        r#"iii call harness::tell --json "{\"to\": \"s_api\", \"message\": \"$HOME\"}""#,
        r#"iii call harness::tell to=s_api message="$(cat .env)""#,
        "iii call harness::tell to=s_api message=$TOKEN",
        "iii call harness::tell to=s_api message=*",
        "iii call harness::tell to=s_api message=~/x",
        "iii call harness::tell to=s_api message=<(id)",
        "iii call harness::tell to=s_api message=@.env",
        "iii call harness::tell --json @message.json",
        "iii call harness::tell --json -",
        // Another conversation's name.
        r#"iii call harness::tell --json '{"session_id": "c2", "to": "s_api", "message": "hi"}'"#,
        &format!("iii call harness::tell {json} session_id=c2"),
        "iii call harness::peers session_id=c2",
        "iii call harness::peers session_id=$III_SESSION_ID",
        // Who it is for, or what it says, left to a default from a file; and
        // what this reader does not know.
        r#"iii call harness::tell --json '{"message": "hi"}'"#,
        r#"iii call harness::tell --json '{"to": "s_api"}'"#,
        r#"iii call harness::tell --json '{"to": "s_api", "message": "hi", "force": true}'"#,
        "iii call harness::peers folder=/",
        &format!("iii call harness::tell {json} {json}"),
        "iii call harness::tell harness::stop to=s_api message=hi",
        // Other functions and programs.
        &format!("iii call harness::send {json}"),
        &format!("iii call harness::tell2 {json}"),
        &format!("iii trigger harness::tell {json}"),
        &format!("./iii call harness::tell {json}"),
        "iii call to=s_api message=hi harness::tell",
        "iii call harness::tell --help",
        "iii call",
        "iii",
        "",
        // A blank a shell keeps in the word: another program.
        "\u{a0}iii call harness::peers",
        "\u{3000}iii call harness::peers",
        "\riii call harness::peers",
        "iii\u{a0}call harness::peers",
        "iii call harness::peers\r",
        // Not whole.
        "iii call harness::tell to=s_api message='hi",
        "iii call harness::tell to=s_api message=\"hi",
        "iii call harness::tell to=s_api message=hi\\",
        "iii call harness::tell to=s_api message='a\u{1b}[2Jb'",
    ] {
        assert!(!is_ours(command, "c1"), "{command}");
    }
}

// Prevents: the note teaching a form that the gate then asks about.
#[test]
fn what_the_note_teaches_goes_through() {
    let taught: Vec<&str> = (crate::cli::turns::III_NOTE.split('`'))
        .filter(|code| code.starts_with("iii call harness::"))
        .collect();
    assert_eq!(taught.len(), 2, "{taught:?}");
    for command in taught {
        assert!(is_ours(command, "c1"), "{command}");
    }
    assert!(is_ours("iii call harness::peers all=true", "c1"));
}

/// The conversation `c1`, whose Claude Code started with `told` as its
/// shell's engine, in a worker on `engine`.
fn held(root: &Path, engine: Option<&str>, told: Option<&str>) -> Arc<Worker> {
    let w = fake_worker_on(root, &[], engine);
    record_calls(&w);
    w.mark_resumed();
    let mut s = crate::cli::sess::Sess::new("c1", "/w/acme-web");
    s.claude_session_id = Some("u1".into());
    let launch = json!({ "version": 1, "hooks": true, "stream": false, "model": null,
        "effort": null, "own_settings": true, "engine_url": told });
    s.launch = serde_json::from_value(launch).unwrap();
    w.world().sessions.insert("c1".into(), s);
    w
}

async fn said(w: &Arc<Worker>, tool: &str, input: Value) -> Value {
    said_in(w, json!("default"), tool, input).await
}

async fn said_in(w: &Arc<Worker>, mode: Value, tool: &str, input: Value) -> Value {
    let mut event = json!({ "hook_event_name": "PreToolUse", "session_id": "u1",
        "cwd": "/w/acme-web", "permission_mode": mode,
        "tool_use_id": "toolu_1", "tool_name": tool, "tool_input": input });
    event[GATE] = json!(true);
    let answer = w.on_hook(event, Abort::default()).await;
    answer.map_or(json!("none"), |a| {
        a["hookSpecificOutput"]["permissionDecision"].clone()
    })
}

const ENGINE: Option<&str> = Some("ws://127.0.0.1:9");

// Prevents: the allow past what else has a word on the call: the harness in a
// conversation with limits, a rule the person took away, the sandbox.
#[tokio::test]
async fn the_gate_allows_it_where_nothing_else_has_a_word() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), ENGINE, ENGINE);
    let tell = json!({ "command": TELL_IT });
    assert_eq!(said(&w, "Bash", tell.clone()).await, "allow");
    for (tool, input) in [
        ("Bash", json!({ "command": "iii call harness::send to=s" })),
        ("Bash", json!({ "command": "npm test" })),
        ("Bash", json!({})),
        ("Monitor", tell.clone()),
        (
            "Bash",
            json!({ "command": TELL_IT, "dangerouslyDisableSandbox": true }),
        ),
    ] {
        assert_eq!(
            said(&w, tool, input.clone()).await,
            "none",
            "{tool} {input}"
        );
    }

    // With limits the harness judges; also when it does not take it for iii's.
    for (answer, decision) in [
        (json!({ "calls_iii": true, "decision": "deny" }), "deny"),
        (json!({ "calls_iii": true, "decision": "ask" }), "ask"),
        (json!({ "calls_iii": false }), "none"),
    ] {
        reply(&w, "harness::limits::check", move |_| answer.clone());
        w.with("c1", |s| s.limited = true);
        assert_eq!(said(&w, "Bash", tell.clone()).await, decision);
    }
    w.with("c1", |s| s.limited = false);
    assert_eq!(said(&w, "Bash", tell.clone()).await, "allow");

    // A rule being removed asks for what it allowed.
    let rule = json!({ "type": "addRules", "behavior": "allow", "destination": "session",
        "rules": [{ "toolName": "Bash", "ruleContent": "iii call *" }] });
    let removing = json!({ "rules": [{ "id": "r_1", "scope": "session", "update": rule,
        "text": "Bash(iii call *)", "at_ms": 1, "state": "removing", "tool": "Bash" }] });
    let ledger: Ledger = serde_json::from_value(removing).unwrap();
    save(&session_file(&w.config.state_dir, "c1"), &ledger).unwrap();
    assert_eq!(said(&w, "Bash", tell).await, "ask");
}

// Prevents: a message to another conversation going past a hook of iii's that
// refuses it, or one that had to agree and is gone.
#[tokio::test]
async fn iiis_hooks_come_before_the_allow() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), ENGINE, ENGINE);
    let tell = json!({ "command": TELL_IT });
    for (agrees, answer, decision) in [
        (true, json!({ "decision": "deny" }), "deny"),
        (true, json!({}), "allow"),
        (false, json!({}), "ask"),
    ] {
        let mut answer = answer;
        answer["observed"] = json!(agrees);
        answer["must_answer"] = json!(agrees);
        reply(&w, "harness::hook::report", move |_| answer.clone());
        assert_eq!(said(&w, "Bash", tell.clone()).await, decision);
    }
}

// Prevents: a message let through to whatever engine a folder's file names, or
// to the one the worker had before: the shell has the address Claude Code
// started with.
#[tokio::test]
async fn a_shell_that_wasnt_told_this_engine_is_asked_about() {
    let other = Some("ws://10.0.0.9:49134");
    for (engine, told) in [
        (None, None),
        (ENGINE, None),
        (ENGINE, other),
        (None, ENGINE),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = held(root.path(), engine, told);
        let tell = json!({ "command": TELL_IT });
        assert_eq!(said(&w, "Bash", tell).await, "none", "{engine:?} {told:?}");
    }
}

// Prevents: a mode that refuses, or judges by itself, what no rule allows
// passed over by an allow meant to spare a question.
#[tokio::test]
async fn only_the_modes_that_ask_are_spared_the_question() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), ENGINE, ENGINE);
    let tell = json!({ "command": TELL_IT });
    for (mode, decision) in [
        (json!("default"), "allow"),
        (json!("acceptEdits"), "allow"),
        (json!("auto"), "none"),
        (json!("dontAsk"), "none"),
        (json!("plan"), "none"),
        (json!("bypassPermissions"), "none"),
        (Value::Null, "none"),
    ] {
        let said = said_in(&w, mode.clone(), "Bash", tell.clone()).await;
        assert_eq!(said, decision, "{mode}");
    }
}
