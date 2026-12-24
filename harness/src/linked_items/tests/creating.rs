// Copyright (c) 2026 T3 Tools Inc.
// The cases of `a_command_and_what_it_printed` marked as T3 Code's are from
// https://github.com/pingdotgg/t3code, MIT License: see `harness/NOTICE`.

//! Which calls opened a pull request, and which chat it is linked to.

use super::*;
use crate::linked_items::created::{command_of, created_in, on_result};
use crate::linked_items::shell::created_by;

const ONE: &str = "https://github.com/acme/shop/pull/1";
const TWO: &str = "https://github.com/acme/shop/pull/2";
const GITLAB_ONE: &str = "https://gitlab.com/acme/shop/-/merge_requests/1";

fn keys(items: &[LinkedItem]) -> Vec<&str> {
    items.iter().map(|item| item.key.as_str()).collect()
}

#[test]
fn a_command_and_what_it_printed() {
    let both = format!("{ONE}\n{TWO}");
    let cases: &[(&str, &str, &[&str])] = &[
        // T3 Code's.
        (
            "gh pr create --base main --head feature --title \"fix: 7 things\" --body-file /tmp/body.md",
            "https://github.com/owner/repository/pull/124\n",
            &["124"],
        ),
        (
            "/bin/zsh -lc \"git push -u origin feature 2>&1 | tail -2 && gh pr create --fill\"",
            "remote: Create a pull request for 'feature' on GitHub by visiting:\n\
             remote:      https://github.com/owner/repository/pull/new/feature\n\
             https://github.com/owner/repository/pull/124",
            &["124"],
        ),
        (
            "gh pr view 120 --json url --jq .url && gh pr create --fill",
            "https://github.com/owner/repository/pull/120\nhttps://github.com/owner/repository/pull/124",
            &["124"],
        ),
        (
            "glab mr create --fill --yes",
            "!3 Fix the thing (feature)\n https://gitlab.com/owner/repository/-/merge_requests/3\n",
            &["3"],
        ),
        (
            "gh pr create --title \"x\" --body \"$(cat <<'EOF'\nA 5\" margin; see gh pr status\nuses gh api\nEOF\n)\"",
            "https://github.com/owner/repository/pull/42",
            &["42"],
        ),
        ("gh pr view 124 --json url --jq .url", ONE, &[]),
        (
            "gh pr view --json url --jq .url && gh pr create --fill",
            &both,
            &[],
        ),
        // Commands that run it.
        ("gh pr new --fill", ONE, &["1"]),
        (
            "cd shop\nGH_TOKEN=x timeout 60 gh pr create --fill",
            ONE,
            &["1"],
        ),
        ("URL=$(gh pr create --fill); echo $URL", ONE, &["1"]),
        ("if true; then gh pr create --fill; fi", ONE, &["1"]),
        ("gh pr create -H a\ngh pr create -H b", &both, &["1", "2"]),
        (
            "gh pr create --fill && gh pr view --json url --jq .url",
            &format!("{ONE}\n{ONE}/files"),
            &["1"],
        ),
        ("gh pr create --fill", &format!("{ONE}\r\n"), &["1"]),
        // Text that names it.
        (
            "echo 'gh pr create'; gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        ("# gh pr create\ngh pr view --json url --jq .url", ONE, &[]),
        (
            "cat <<EOF > notes\ngh pr create\nEOF\ngh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "cat <<'EOF' > notes && git push\ngh pr create\nEOF",
            ONE,
            &[],
        ),
        ("grep -r $'it\\'s' . \\; gh pr created", ONE, &[]),
        // A pull request that was there before.
        (
            "printf '%s\\n' 'acme/shop/pull/1'; gh pr create --fill",
            ONE,
            &[],
        ),
        ("cat <<EOF && gh pr create --fill\nsee #1\nEOF", ONE, &[]),
        (
            "gh pr create --fill 2>&1 | tail -2",
            &format!("a pull request for branch \"x\" into branch \"main\" already exists:\n{ONE}"),
            &[],
        ),
        (
            "gh pr create --fill || gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        // It failed, and what comes next shows the one the branch has.
        (
            "gh pr create --fill; gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill | tail -1 && gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill || gh pr edit --body-file b.md",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill || gh pr comment --body-file b.md",
            &format!("{ONE}#issuecomment-1"),
            &[],
        ),
        ("! gh pr create --fill && gh pr view --json url", ONE, &[]),
        (
            "gh pr create --fill\nfor i in 1 2; do gh pr view --json url --jq .url; done",
            &format!("{ONE}\n{ONE}"),
            &[],
        ),
        (
            "gh pr create --fill 2>&1; gh pr view --json url --jq .url",
            &format!("a pull request already exists:\n{ONE}\n{ONE}\n{ONE}"),
            &[],
        ),
        // It did not fail: both print the new one.
        (
            "gh pr create --fill\ngh pr edit --add-label bug",
            &format!("{ONE}\n{ONE}"),
            &["1"],
        ),
        (
            "gh pr edit 7 --add-label bug; gh pr create --fill",
            ONE,
            &["1"],
        ),
        (
            "gh pr create --fill; gh pr view 1-till --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill; gh pr ls --json url --jq '.[0].url'",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill; gh pr -R acme/shop view x --json url",
            ONE,
            &[],
        ),
        (
            "glab mr create --fill --yes; glab mr comment -m x",
            GITLAB_ONE,
            &[],
        ),
        (
            "gh pr create --fill; URL=$(gh pr edit --add-label x); echo $URL; echo $URL",
            &format!("{ONE}\n{ONE}"),
            &[],
        ),
        // It ended well without opening one, or what follows shows another.
        (
            "gh pr create --help && gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "export URL=$(gh pr create --fill) && gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill & wait && gh pr view --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "gh pr create --fill > log && gh pr view other --json url --jq .url",
            ONE,
            &[],
        ),
        (
            "URL=$(gh pr create --fill 2>&1) && gh pr view $URL --json url --jq .url",
            ONE,
            &["1"],
        ),
        (
            "URL=$(gh pr create -H a --fill)\ngh pr create -H b --fill\necho $URL",
            &both,
            &["1", "2"],
        ),
        // A dry run says what it would do.
        ("gh pr create --fill --dry-run", ONE, &[]),
        (
            "gh pr create \\\n  --dry-run \\\n  --body-file b.md && cat b.md",
            ONE,
            &[],
        ),
        ("gh pr create --title 'Say --dry-run'", ONE, &["1"]),
        // Other ways to start it.
        ("if ! gh pr create --fill; then exit 1; fi", TWO, &["2"]),
        (
            "GH_TOKEN=$(gh auth token) /opt/homebrew/bin/gh pr create --fill",
            ONE,
            &["1"],
        ),
        ("bash -euo pipefail -c 'gh pr create --fill'", ONE, &["1"]),
        // A list beside it, and more addresses than it can have made.
        (
            "gh pr create --fill > log; gh pr list --json url --jq '.[].url'",
            ONE,
            &[],
        ),
        (
            "bash -c 'gh pr create --fill' > log && gh pr list",
            ONE,
            &[],
        ),
        ("gh pr create --fill", &both, &[]),
        // An address within a line, and one of another service.
        ("gh pr create --fill", &format!("See {ONE}"), &[]),
        (
            "gh pr create --fill",
            "https://gitlab.com/acme/shop/-/merge_requests/1",
            &[],
        ),
        ("glab mr create --fill", ONE, &[]),
        (
            "gh pr create --fill",
            "https://github.com/acme/shop/issues/1",
            &[],
        ),
    ];
    for &(command, output, created) in cases {
        let found = created_by(command, output, "");
        assert_eq!(keys(&found), created, "{command}\n{output}");
        assert!(found.iter().all(|item| item.source == LinkSource::Created));
    }
}

#[test]
fn a_script_that_ends_anywhere_and_in_any_script_is_read() {
    let script = "é && cat <<-\"É\" <<A <<B\nü\\é\nA\n'ß' \"$(cat <<C\nñ\nC\n)\\ö\" $'\\é' <<<ø # ÿ\n\
                  gh pr create --title \"ç";
    for (end, _) in script.char_indices() {
        let command = format!("{} gh pr create", &script[..end]);
        created_by(&command, ONE, "");
        created_by(&format!("sh -c '{command}"), ONE, "");
    }
}

#[test]
fn a_huge_command_and_output_take_no_time() {
    let started = std::time::Instant::now();
    let line = |n| format!("https://gitlab.com/acme/shop/-/merge_requests/{n}\n");
    let many: String = (1..10_000).map(line).collect();
    for piece in [
        "\"$(<<a ",
        "<<a ",
        "$(",
        "gh pr create;",
        "'",
        "\\",
        "a=",
        "1 ",
        "<<a\n",
        "$(gh pr create ",
        "gh pr view ",
        "a/",
    ] {
        let command = format!("gh pr create; {}", piece.repeat(128_000 / piece.len()));
        created_by(&command, &format!("{ONE}\n").repeat(3_000), "");
        created_by(&command, &many, &many);
    }
    // Generous for a slow machine; a quadratic step takes far longer.
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}

fn result(function_id: &str, details: Value) -> Value {
    json!({ "role": "function_result", "function_call_id": "c1", "function_id": function_id,
            "content": [{ "type": "text", "text": details.to_string() }], "details": details,
            "is_error": false })
}

fn said(function_id: &str, text: &str) -> Value {
    json!({ "role": "function_result", "function_call_id": "c1", "function_id": function_id,
            "content": [{ "type": "text", "text": text }], "is_error": false })
}

#[test]
fn a_command_is_read_from_each_shell_as_it_is_given() {
    let created = "gh pr create --title 'it'\\''s; done'";
    for (function_id, arguments, command) in [
        (
            "shell::exec",
            json!({ "command": "gh pr create" }),
            Some("gh pr create"),
        ),
        (
            "shell::exec",
            json!({ "command": "gh", "args": ["pr", "create", "--title", "it's; done"] }),
            Some(created),
        ),
        (
            "agent::execute",
            json!({ "kind": "execute", "input": { "command": "gh pr create" } }),
            Some("gh pr create"),
        ),
        (
            "agent::execute",
            json!({ "input": { "command": ["/bin/zsh", "-lc", "gh pr create"] } }),
            Some("/bin/zsh -lc 'gh pr create'"),
        ),
        (
            "agent::execute",
            json!({ "input": { "CommandLine": "gh pr create" } }),
            Some("gh pr create"),
        ),
        (
            "claude-code::Bash",
            json!({ "command": "gh pr create" }),
            Some("gh pr create"),
        ),
        (
            "pi::bash",
            json!({ "command": "gh pr create" }),
            Some("gh pr create"),
        ),
        (
            "github::exec",
            json!({ "args": ["pr", "create", "--title", "it's; done"] }),
            Some(created),
        ),
        ("shell::exec", json!({ "command": "ls" }), None),
        ("shell::exec", Value::Null, None),
        ("web::fetch", json!({ "command": "gh pr create" }), None),
    ] {
        assert_eq!(command_of(function_id, &arguments).as_deref(), command);
        if let Some(command) = command {
            assert_eq!(keys(&created_by(command, ONE, "")), ["1"], "{command}");
        }
    }
}

#[test]
fn a_result_says_what_its_call_opened() {
    let gh = Some("gh pr create --fill");
    let job = |status: &str| {
        json!({ "job": { "argv": ["bash", "-c", "gh pr create --fill"], "status": status,
                         "stdout": format!("{ONE}\n") } })
    };
    let gitea = "https://code.example.com/acme/shop/pulls/1";
    for (result, command, created) in [
        // What the github worker answers.
        (
            result(
                "github::pr::create",
                json!({ "output": ONE, "unchanged": false }),
            ),
            None,
            true,
        ),
        (
            result("github::pr::create", json!({ "url": ONE })),
            None,
            true,
        ),
        (said("github::pr::create", ONE), None, true),
        (
            result("gitea::pr::create", json!({ "url": gitea })),
            None,
            true,
        ),
        (
            result("gitlab::mr::create", json!({ "url": ONE })),
            None,
            false,
        ),
        (
            result(
                "github::pr::create",
                json!({ "output": ONE, "unchanged": true }),
            ),
            None,
            false,
        ),
        (
            result(
                "github::pr::create",
                json!({ "output": format!("{ONE}\n{TWO}") }),
            ),
            None,
            false,
        ),
        // Nobody but these opens one.
        (
            result("github::pr::view", json!({ "url": ONE })),
            None,
            false,
        ),
        (
            result("github::pr::list", json!([{ "url": ONE }])),
            None,
            false,
        ),
        (said("shell::fs::read", ONE), gh, false),
        // A shell.
        (result("shell::exec", json!({ "stdout": ONE })), gh, true),
        (result("shell::exec", json!({ "stdout": ONE })), None, false),
        (result("github::exec", json!({ "stdout": ONE })), gh, true),
        (
            result("shell::exec", json!({ "stdout": "", "stderr": ONE })),
            gh,
            false,
        ),
        // gh says on stderr that it was there, and something else shows it.
        (
            result(
                "shell::exec",
                json!({ "stdout": ONE, "stderr": format!("… already exists:\n{ONE}\n") }),
            ),
            Some("gh pr create --fill; cat pr.txt"),
            false,
        ),
        (result("shell::status", job("finished")), None, true),
        (result("shell::status", job("running")), None, false),
        (
            said("agent::execute", &format!("```console\n{ONE}\n```")),
            gh,
            true,
        ),
        (said("claude-code::Bash", ONE), gh, true),
        (said("pi::bash", ONE), gh, true),
        (said("agent::execute", ONE), None, false),
    ] {
        assert_eq!(
            !created_in(&result, command).is_empty(),
            created,
            "{result}"
        );
        let mut failed = result;
        failed["is_error"] = json!(true);
        assert!(created_in(&failed, command).is_empty(), "{failed}");
    }
}

// ── the chat ──

/// `s` with a sub-agent `child`. Each made these calls, `c1` first, and each
/// call's result is still to come.
async fn chats(calls: &[Value]) -> Fixture {
    let fixture = fixture(&[
        ("s", json!({})),
        ("child", json!({ "parent_session_id": "s" })),
    ])
    .await;
    let blocks: Vec<Value> = std::iter::once(json!({ "type": "text", "text": "Now it goes up." }))
        .chain(calls.iter().cloned())
        .collect();
    let entries = json!({
        "asked": { "id": "asked", "parent_id": null, "message": { "role": "user", "content": [] } },
        "calls": { "id": "calls", "parent_id": "asked",
                   "message": { "role": "assistant", "content": blocks } },
        "note": { "id": "note", "parent_id": "calls", "kind": "custom", "data": {} },
    });
    for session in fixture.sessions.lock().unwrap().values_mut() {
        session["entries"] = entries.clone();
    }
    fixture
}

fn call(function_id: &str, arguments: Value) -> Value {
    json!({ "type": "function_call", "id": "c1", "function_id": function_id,
            "arguments": arguments })
}

impl Fixture {
    async fn ends(&self, session: &str, result: &Value) {
        let event = json!({ "session_id": session, "entry_id": "result", "parent_id": "note",
                            "message": result });
        on_result(&self.deps, &event).await.unwrap();
    }

    fn sources(&self) -> Vec<(String, LinkSource)> {
        let metadata = self.metadata("s");
        let items = Links::read(metadata.as_object().unwrap()).items;
        items
            .into_iter()
            .map(|item| (item.key, item.source))
            .collect()
    }
}

#[tokio::test]
async fn what_a_sub_agent_creates_is_linked_to_its_root_once() {
    let wrapped = json!({ "function": "shell::exec", "payload": { "command": "gh pr create" } });
    let fixture = chats(&[call("agent_call", wrapped)]).await;
    let result = result(
        "shell::exec",
        json!({ "exit_code": 0, "stdout": ONE, "stderr": "" }),
    );
    for _ in 0..2 {
        fixture.ends("child", &result).await;
        assert_eq!(fixture.sources(), [("1".to_string(), LinkSource::Created)]);
    }
    assert_eq!(fixture.patches.lock().unwrap().len(), 1);
    assert!(fixture.metadata("child").get(LINKED_ITEMS_KEY).is_none());
}

#[tokio::test]
async fn what_the_person_unlinked_stays_unlinked() {
    let command = json!({ "title": "gh pr create", "input": { "command": "gh pr create" } });
    let fixture = chats(&[call("agent::execute", command)]).await;
    let result = said("agent::execute", ONE);
    fixture.ends("s", &result).await;
    let request = UnlinkRequest {
        session_id: "s".into(),
        items: vec![ONE.into()],
    };
    unlink(&fixture.deps, request).await.unwrap();
    fixture.ends("s", &result).await;
    assert!(fixture.sources().is_empty());
}

#[tokio::test]
async fn what_an_agent_linked_itself_stays_the_agents() {
    let fixture = chats(&[]).await;
    fixture.link("s", &[ONE], LinkSource::Agent).await;
    let created = result("github::pr::create", json!({ "output": ONE }));
    fixture.ends("s", &created).await;
    assert_eq!(fixture.sources(), [("1".to_string(), LinkSource::Agent)]);
}

#[tokio::test]
async fn a_call_that_opened_nothing_links_nothing() {
    let fixture = chats(&[
        json!({ "type": "function_call", "id": "c0", "function_id": "shell::exec",
                "arguments": { "command": "gh pr create" } }),
        call("shell::exec", json!({ "command": "gh pr list --json url" })),
    ])
    .await;
    // Of the other call, of no call at all, and an error.
    let listed = result("shell::exec", json!({ "stdout": ONE }));
    let mut lost = listed.clone();
    lost["function_call_id"] = json!("c9");
    let mut failed = listed.clone();
    failed["function_call_id"] = json!("c0");
    failed["is_error"] = json!(true);
    for result in [listed, lost, failed, Value::Null] {
        fixture.ends("s", &result).await;
    }
    assert!(fixture.sources().is_empty());
}
