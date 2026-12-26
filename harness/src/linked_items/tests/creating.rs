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

/// The addresses a script printed are from something else when its create
/// command failed. Its error says so when it can be that command's.
#[test]
fn a_script_that_ended_with_an_error_opened_one_only_when_that_was_another_commands() {
    let ended = |command: &str, exit_code: Value| {
        let printed = "https://github.com/acme/shop/pull/482";
        let details = json!({ "stdout": printed, "stderr": "", "exit_code": exit_code });
        let result = result("shell::exec", details);
        created_in(
            &result,
            command_of("shell::exec", &json!({ "command": command })).as_deref(),
        )
    };
    // Had it failed, nothing else would have printed an address: what is before
    // it prints none, and neither does what then still runs after it.
    let own = [
        "set -e\ngit push\ngh pr create --fill\ngh pr checks",
        "set -e\ngh pr create --fill\ncat notes.md",
        "bash -ec 'git push; gh pr create --fill; make'",
        "gh pr create --fill\ngh pr checks --watch",
        "gh pr create --fill && make\nsleep 5; gh pr checks",
        "git fetch; git pull --rebase; git rebase main; git status; git stash\n\
         git stash pop; echo \"it's up; wait\"; sleep 5\ngh pr create --fill && make",
        "git push 2>&1 | tail -2 || git push -f\ngh pr create --fill && make",
        "gh pr create --fill && docker exec web ls && kubectl wait pod/web",
        // The body is only written, whatever it says.
        "cat > body.md <<'EOF'\nRun\ngh pr create\nthen (`exit $?`) see\n\
         https://github.com/acme/shop/pull/7\nEOF\n\
         gh pr create --body-file body.md && gh pr checks",
        "cat <<EOF >> body.md &&\nIt's $(date)\nEOF\ngh pr create -F body.md && gh pr checks",
        "cd shop || exit 1\ngh pr create --fill\ngh pr checks",
        "gh pr create --fill && gh pr checks --watch",
        "cd shop\ngit add -A && git commit -m x && git push -u origin x && \\\n  \
         gh pr create --fill && gh pr checks --watch",
    ];
    // The script went on, so the error is a later command's.
    let went_on = [
        "cat body.md; gh pr create -F body.md; gh pr checks",
        "cat body.md; gh pr create -F body.md; pnpm exec vitest",
        "gh pr create --fill\ngh pr checks --watch\ncat notes.md",
        "gh pr create -H a; gh pr create -H b; make",
    ];
    let its_error = [
        // The last command, whose status is the script's.
        "gh pr create --fill",
        "cat body.md; gh pr create -F body.md",
        "cat body.md\ngh pr create -F body.md\n# done\n",
        "cat body.md && gh pr create -F body.md",
        "bash -c 'cat body.md; gh pr create -F body.md'",
        "cat body.md; URL=$(gh pr create -F body.md)",
        "cat body.md; gh pr create -F body.md | tail -1",
        "cat body.md; gh pr create -F body.md || echo no",
        "cat body.md; gh pr create -F body.md &",
        "cat body.md; gh pr create -F body.md & make",
        // It or the one after it, and something else could print.
        "cat body.md; gh pr create -F body.md && gh pr checks",
        "cat body.md; gh pr create -F body.md &&\n  gh pr checks",
        "gh pr create --fill | tail -1 && cat pr.txt",
        // The script stops at errors, or says itself how it ends.
        "set -e; cat body.md; gh pr create -F body.md; make",
        "set -euo pipefail\ncat body.md\ngh pr create -F body.md\nmake",
        "set -o errexit; cat body.md; gh pr create -F body.md; make",
        "bash -euo pipefail -c 'cat body.md; gh pr create -F body.md; make'",
        "bash -c 'set -e; cat body.md; gh pr create -F body.md; make'",
        "cat body.md; gh pr create -F body.md || exit 1; make",
        "cat body.md; gh pr create -F body.md; test $? = 0",
        "cat body.md; gh pr create -F body.md; [ \"$?\" = 0 ]",
        "cat body.md; gh pr create -F body.md &\nwait $!",
        // It fails and the script goes on all the same.
        "set -e; gh pr create --fill && make; cat notes.md",
        "set -e; gh pr create --fill || true; cat notes.md",
        "set -e; set +e; gh pr create --fill; cat notes.md",
        "gh pr create --fill; set -e; cat notes.md",
        "set -e; git push && gh pr create --fill; cat notes.md; make",
        "if ! gh pr create --fill; then cat notes.md; fi; exit 1",
        "trap 'cat notes.md' EXIT; gh pr create --fill && make",
        // What is before it may have printed one.
        "git log -1; gh pr create --fill && make",
        "git stash show -p; gh pr create --fill && make",
        "git fetch || cat notes.md; gh pr create --fill && make",
        "git push & cat notes.md\ngh pr create --fill && make",
        "tail -2 notes.md; gh pr create --fill && make",
        "cat >&2 notes.md; gh pr create --fill && make",
        "cat >&2 <<EOF\n$NOTES\nEOF\ngh pr create --fill && make",
        "cat > a.md b.md; gh pr create --fill && make",
        "cat notes.md || exit 1\ngh pr create --fill\ngh pr checks",
        "echo x > >(cat notes.md); gh pr create --fill && make",
        "echo $NOTES; gh pr create --fill && make",
        "echo 'a;' \"b $(cat notes.md)\"; gh pr create --fill && make",
        // Which command was the last can't be read from their order.
        "cat body.md; if true; then gh pr create -F body.md; fi",
        "cat body.md; (cd shop; gh pr create -F body.md)",
        "cat body.md; { gh pr create -F body.md; }",
    ];
    // An address the script names is never a new one's, printed or not.
    let echoed = "echo https://github.com/acme/shop/pull/482; gh pr create --fill && make";
    assert!(
        [0, 1]
            .iter()
            .all(|code| ended(echoed, json!(code)).is_empty())
    );
    let own = own.iter().map(|command| (command, true, true));
    // Nobody knows how far a killed one came.
    let went_on = went_on.iter().map(|command| (command, true, false));
    let its_error = its_error.iter().map(|command| (command, false, false));
    for (command, failed, killed) in own.chain(went_on).chain(its_error) {
        let linked = |exit_code: Value| !ended(command, exit_code).is_empty();
        assert!(linked(json!(0)), "{command}");
        assert_eq!(linked(json!(1)), failed, "{command}");
        assert_eq!(linked(Value::Null), killed, "killed: {command}");
    }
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
    let ended_job = |exit_code: u8| {
        let mut job = job("finished");
        job["job"]["exit_code"] = json!(exit_code);
        job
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
        (result("shell::status", ended_job(0)), None, true),
        (result("shell::status", ended_job(1)), None, false),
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
        on_result(&self.deps, &event).await;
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

/// What the log says while `call` runs on this thread.
async fn logged(call: impl Future<Output = ()>) -> String {
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let log = Log::default();
    let sink = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || sink.clone())
        .finish();
    let _here = tracing::subscriber::set_default(subscriber);
    call.await;
    let bytes = log.0.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn a_link_that_can_not_be_made_is_told_once_an_hour_for_each_chat() {
    let fixture = chats(&[]).await;
    let full: Vec<LinkedItem> = (100..200).map(|n| pr(n, LinkSource::Manual)).collect();
    fixture.sessions.lock().unwrap().get_mut("s").unwrap()["metadata"] =
        json!({ LINKED_ITEMS_KEY: full });
    let created = result("github::pr::create", json!({ "output": ONE }));
    let first = logged(fixture.ends("s", &created)).await;
    assert_eq!(first.matches("WARN").count(), 1, "{first}");
    for part in ["session_id=s ", "github::pr::create", "at most 100 items"] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(!first.contains(ONE), "{first}");
    assert_eq!(logged(fixture.ends("s", &created)).await, "");
    // Another chat has its own.
    let other = logged(fixture.ends("gone", &created)).await;
    assert!(other.contains("session_id=gone "), "{other}");
}
