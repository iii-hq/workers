use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::cli::sess::Sess;
use crate::cli::worker::tests_support;

fn bash_rule(content: &str, destination: &str) -> Value {
    json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": content }], "behavior": "allow", "destination": destination })
}

fn always(scope: &str, updates: Vec<Value>, text: &str) -> Decision {
    Decision::Always {
        scope: scope.into(),
        label: "Always".into(),
        updates,
        text: text.into(),
        plain: String::new(),
    }
}

/// A worker on `root` with the conversation `c1` in `<root>/acme-web`, not running.
fn worker(root: &Path) -> Arc<Worker> {
    let w = tests_support::worker(&root.join("state"));
    let cwd = root.join("acme-web");
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    let mut s = Sess::new("c1", &cwd.to_string_lossy());
    s.title = Some("Billing retry tests".into());
    w.world().sessions.insert("c1".into(), s);
    let mut child = Sess::new("c1_sub", &cwd.to_string_lossy());
    child.parent = Some("c1".into());
    w.world().sessions.insert("c1_sub".into(), child);
    w
}

// Prevents: a conversation rule lost to a restart, a resume or a copy
// asking again (P10); a rule re-armed for a request that needs more than it
// allows (the old subset match let a rule for the command alone allow a
// request that also needed a folder) or less, or for another tool.
#[tokio::test]
async fn a_recorded_rule_rearms_on_exactly_its_entries_and_tool() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("npm test *", "session")],
            "Bash(npm test *)",
        ),
        Some("Pixel · 3f2a"),
        "cc_p_1",
        "Bash",
    );
    // The same suggestion, as Claude Code sends it (localSettings).
    let (text, entries) = w
        .rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings")],
            "Bash",
            None,
        )
        .unwrap();
    assert_eq!(text, "Bash(npm test *)");
    assert_eq!(entries, [bash_rule("npm test *", "session")]);
    // A sub-agent asks within its parent's Claude Code session.
    assert!(
        w.rearm_rule(
            "c1_sub",
            &[bash_rule("npm test *", "localSettings")],
            "Bash",
            None
        )
        .is_some()
    );
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm run lint *", "localSettings")],
            "Bash",
            None
        )
        .is_none()
    );
    assert!(w.rearm_rule("c1", &[], "Bash", None).is_none());
    // A superset: the request also needs a folder the rule never added.
    let outside = json!({ "type": "addDirectories", "directories": ["/srv/other"], "destination": "session" });
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings"), outside.clone()],
            "Bash",
            None
        )
        .is_none()
    );
    // The same entries from another tool.
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings")],
            "Monitor",
            None
        )
        .is_none()
    );
    // A mode Claude Code suggests but no choice forwards changes nothing.
    let plan = json!({ "type": "setMode", "mode": "plan", "destination": "session" });
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings"), plan],
            "Bash",
            None
        )
        .is_some()
    );

    let mode = json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" });
    let dirs = json!({ "type": "addDirectories", "directories": ["/home/dev/acme/acme-api/src"], "destination": "session" });
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![mode.clone(), dirs.clone()],
            "acceptEdits mode, ../acme-api/src",
        ),
        None,
        "cc_p_2",
        "Write",
    );
    // A subset: the mode alone.
    assert!(
        w.rearm_rule("c1", std::slice::from_ref(&mode), "Write", None)
            .is_none()
    );
    assert!(
        w.rearm_rule("c1", &[dirs.clone(), mode.clone()], "Write", None)
            .is_some()
    );
    assert!(w.rearm_rule("c1", &[mode, dirs], "Bash", None).is_none());
    assert_eq!(w.added_dirs("c1"), ["/home/dev/acme/acme-api/src"]);

    let file: Value =
        serde_json::from_slice(&std::fs::read(session_file(&w.config.state_dir, "c1")).unwrap())
            .unwrap();
    assert_eq!(file["rules"][0]["by"], "Pixel · 3f2a");
    assert_eq!(file["rules"][0]["question_id"], "cc_p_1");
    assert_eq!(file["rules"][0]["state"], "active");
    assert_eq!(file["rules"][0]["tool"], "Bash");
    assert_eq!(file["rules"][1]["updates"].as_array().unwrap().len(), 2);
    assert_eq!(file["rules"][1]["tool"], "Write");
}

// Prevents: "Allow all edits in this conversation" asked again after a
// restart: Claude Code 2.1.346 resumes with `permission_mode: acceptEdits`
// but asks for an edit anyway, with no suggestion to match (seen live on
// tier 2). The rule re-arms for an edit inside the folders it was approved
// in (symbolic links resolved), never for another tool, a path outside
// them, or a folder added to the conversation later.
#[tokio::test]
async fn allow_all_edits_rearms_inside_its_approved_folders_only() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let w = worker(&root);
    let cwd = root.join("acme-web");
    std::fs::create_dir_all(cwd.join("src")).unwrap();
    let secrets = root.join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    std::os::unix::fs::symlink(&secrets, cwd.join("link")).unwrap();
    let at = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let mode = json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" });
    w.record_rule(
        "c1",
        &always("session", vec![mode.clone()], "acceptEdits mode"),
        None,
        "cc_p_1",
        "Edit",
    );
    let inside = at(cwd.join("src/a.ts"));
    let (_, entries) = w.rearm_rule("c1", &[], "Write", Some(&inside)).unwrap();
    assert_eq!(entries, std::slice::from_ref(&mode));
    assert!(w.rearm_rule("c1", &[], "Edit", Some("src/b.ts")).is_some());
    assert!(w.rearm_rule("c1", &[], "Edit", None).is_none());
    assert!(
        w.rearm_rule("c1", &[], "Write", Some(&at(secrets.join("x"))))
            .is_none()
    );
    // Inside by its name, outside where it lands.
    assert!(
        w.rearm_rule("c1", &[], "Write", Some(&at(cwd.join("link/key.pem"))))
            .is_none()
    );
    assert!(w.rearm_rule("c1", &[], "Bash", Some(&inside)).is_none());
    // A folder added after the approval is not one it was approved in.
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![json!({ "type": "addDirectories", "directories": [at(secrets.clone())], "destination": "session" })],
            "secrets",
        ),
        None,
        "cc_p_3",
        "Bash",
    );
    assert!(
        w.rearm_rule("c1", &[], "Write", Some(&at(secrets.join("x"))))
            .is_none()
    );
    // A rule that also allows commands is not an edits rule.
    let other = tempfile::tempdir().unwrap();
    let w = worker(other.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![mode, bash_rule("npm test *", "session")],
            "acceptEdits mode, Bash(npm test *)",
        ),
        None,
        "cc_p_2",
        "Bash",
    );
    let inside = at(other.path().join("acme-web/a.ts"));
    assert!(w.rearm_rule("c1", &[], "Write", Some(&inside)).is_none());
}

fn rule(n: u64, tool: &str) -> Rule {
    Rule {
        id: format!("r_{n}"),
        scope: "session".into(),
        update: bash_rule("npm test *", "session"),
        updates: Vec::new(),
        text: "Bash(npm test *)".into(),
        plain: String::new(),
        by: None,
        at_ms: n,
        question_id: String::new(),
        state: ACTIVE.into(),
        undo_sent: false,
        tool: tool.into(),
        dirs: Vec::new(),
        kind: None,
    }
}

// Prevents: the same Always chosen twice keeping two rules (two rows, two
// removes).
#[test]
fn the_same_rule_twice_is_one() {
    let mut ledger = Ledger::default();
    for n in 0..2 {
        record(&mut ledger, rule(n, "Bash"));
    }
    assert_eq!(ledger.rules.len(), 1);
    assert_eq!(ledger.rules[0].id, "r_1");
}

// Prevents: a call a removed conversation rule would still allow (Claude
// Code keeps it in memory until it restarts) going on without a question,
// and the gate asking for calls no removed rule covers.
#[test]
fn the_gate_matches_calls_a_rule_covers() {
    let bash = |content: &str| json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": content }], "behavior": "allow" });
    let cmd = |c: &str| json!({ "command": c });
    for (content, command) in [
        ("npm test *", "npm test"),
        ("npm test *", "npm test -- --watch"),
        ("npm test:*", "npm test --ci"),
        ("npm test *", "cd web && npm test"),
        ("npm test *", "CI=1 npm test"),
        ("npm test *", "echo x | npm test"),
        ("make", "make"),
        ("*", "anything at all"),
    ] {
        assert!(
            covers(&bash(content), "Bash", &cmd(command), ""),
            "{content} / {command}"
        );
    }
    for (content, command) in [
        ("npm test *", "npm run lint"),
        ("make", "make install"),
        ("npm test *", "echo npm test"),
    ] {
        assert!(
            !covers(&bash(content), "Bash", &cmd(command), ""),
            "{content} / {command}"
        );
    }
    assert!(!covers(&bash("npm test *"), "Read", &json!({}), ""));
    // Claude Code lets a Bash rule, and accept edits, allow a Monitor's
    // command too.
    assert!(covers(&bash("npm test *"), "Monitor", &cmd("npm test"), ""));
    assert!(covers(&bash("*"), "Monitor", &cmd("make"), ""));
    assert!(!covers(&bash("npm test *"), "Monitor", &cmd("make"), ""));
    // No command to compare, as the permission card has it: the gate asks.
    for blank in ["", " ", "\u{FEFF}"] {
        assert!(covers(&bash("npm test *"), "Monitor", &cmd(blank), ""));
    }
    let fetch = json!({ "type": "addRules", "rules": [{ "toolName": "WebFetch", "ruleContent": "domain:acme.dev" }], "behavior": "allow" });
    assert!(covers(
        &fetch,
        "WebFetch",
        &json!({ "url": "https://docs.acme.dev/x" }),
        ""
    ));
    assert!(covers(
        &fetch,
        "WebFetch",
        &json!({ "url": "https://acme.dev" }),
        ""
    ));
    assert!(!covers(
        &fetch,
        "WebFetch",
        &json!({ "url": "https://evil-acme.dev" }),
        ""
    ));
    let server = json!({ "type": "addRules", "rules": [{ "toolName": "mcp__tracker" }], "behavior": "allow" });
    assert!(covers(
        &server,
        "mcp__tracker__create_ticket",
        &json!({}),
        ""
    ));
    assert!(!covers(&server, "mcp__trackerx__create", &json!({}), ""));
    let one = json!({ "type": "addRules", "rules": [{ "toolName": "mcp__tracker__create_ticket" }], "behavior": "allow" });
    assert!(covers(&one, "mcp__tracker__create_ticket", &json!({}), ""));
    assert!(!covers(&one, "mcp__tracker__close_ticket", &json!({}), ""));
    let edits = json!({ "type": "setMode", "mode": "acceptEdits" });
    assert!(covers(&edits, "Write", &json!({ "file_path": "/x" }), ""));
    // The mode also approves "common file commands" (Claude Code 2.1.346's
    // dialog): until the restart, a removed one asks for every command
    // (PR #2225 review: `mkdir` ran on the removed mode).
    assert!(covers(&edits, "Bash", &cmd("mkdir -p src/new"), ""));
    assert!(covers(&edits, "Monitor", &cmd("mkdir -p src/new"), ""));
    assert!(!covers(
        &edits,
        "WebFetch",
        &json!({ "url": "https://x" }),
        ""
    ));
    let root = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(root.path()).unwrap();
    std::os::unix::fs::symlink(
        &dir,
        dir.join("..").join(format!("alias-{}", std::process::id())),
    )
    .ok();
    let folder = json!({ "type": "addDirectories", "directories": [dir.to_string_lossy()] });
    assert!(covers(
        &folder,
        "Write",
        &json!({ "file_path": dir.join("a.ts") }),
        ""
    ));
    assert!(!covers(
        &folder,
        "Write",
        &json!({ "file_path": "/etc/hosts" }),
        ""
    ));
    assert!(covers(
        &folder,
        "Bash",
        &cmd(&format!("ls {}", dir.display())),
        ""
    ));
    let _ = std::fs::remove_file(dir.join("..").join(format!("alias-{}", std::process::id())));
}

// Prevents: the gate answering for an active rule, for AskUserQuestion, or
// not at all for a removed one (D110).
#[tokio::test]
async fn the_gate_asks_only_for_removed_rules() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let path = session_file(&w.config.state_dir, "c1");
    let mut ledger = Ledger::default();
    record(&mut ledger, rule(1, "Bash"));
    save(&path, &ledger).unwrap();
    let event = |tool: &str, command: &str| json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": { "command": command }, crate::cli::hooks::GATE: true });
    assert_eq!(w.gate("c1", &event("Bash", "npm test")), None);
    ledger.rules[0].state = REMOVING.into();
    save(&path, &ledger).unwrap();
    let out = w.gate("c1", &event("Bash", "npm test --ci")).unwrap();
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "ask");
    assert!(
        out["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .contains("Bash(npm test *)")
    );
    // A sub-agent's call, in its parent's session.
    assert!(w.gate("c1_sub", &event("Bash", "npm test")).is_some());
    assert!(w.gate("c1", &event("Monitor", "npm test")).is_some());
    assert_eq!(w.gate("c1", &event("Bash", "npm run lint")), None);
    assert_eq!(w.gate("c1", &event("Monitor", "npm run lint")), None);
    assert_eq!(w.gate("c1", &event("AskUserQuestion", "")), None);
}

/// A copy of `w` whose `claude` is the script `body`.
fn with_claude(w: &Arc<Worker>, root: &Path, body: &str) -> Arc<Worker> {
    let fake = root.join("claude");
    std::fs::write(&fake, format!("#!/bin/sh\n{body}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut config = w.config.clone();
    config.claude_bin = fake;
    let w2 = crate::cli::worker::Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
    for id in ["c1", "c1_sub"] {
        let s = w.world().sessions.remove(id).unwrap();
        w2.world().sessions.insert(id.into(), s);
    }
    w2
}

// Prevents: a rule dropped as "removed" because the daemon could not be
// asked whether Claude Code still runs (it may hold the rule), and the
// idle restart forgetting removed rules it could not confirm gone.
#[tokio::test]
async fn a_rule_is_removed_only_once_claude_code_is_known_not_to_hold_it() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("make *", "session")],
            "Bash(make *)",
        ),
        None,
        "cc_p_1",
        "Bash",
    );
    let path = session_file(&w.config.state_dir, "c1");
    let id = load(&path).rules[0].id.clone();
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    // `claude agents` fails.
    let w = with_claude(&w, root.path(), "echo 'daemon not reachable' >&2; exit 3");
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer["state"], "removing");
    w.rules_tick().await;
    assert_eq!(load(&path).rules[0].state, REMOVING, "kept until confirmed");
    // The daemon answers: the session is gone, so the rule went with it.
    let w = with_claude(&w, root.path(), "echo '[]'");
    w.rules_tick().await;
    assert!(load(&path).rules.is_empty());
}

// Prevents: a rule recorded while a remove waited for the daemon being
// lost when the remove saved the ledger it read before the wait.
#[tokio::test]
async fn a_rule_recorded_during_a_remove_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("make *", "session")],
            "Bash(make *)",
        ),
        None,
        "cc_p_1",
        "Bash",
    );
    let path = session_file(&w.config.state_dir, "c1");
    let id = load(&path).rules[0].id.clone();
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    let w = with_claude(
        &w,
        root.path(),
        "sleep 1; echo '[{\"id\":\"ab12cd34\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"u1\",\"status\":\"idle\"}]'",
    );
    let remove = {
        let (w, id) = (w.clone(), id.clone());
        tokio::spawn(async move { w.permissions_remove("c1", &id).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("npm test *", "session")],
            "Bash(npm test *)",
        ),
        None,
        "cc_p_2",
        "Bash",
    );
    assert_eq!(remove.await.unwrap().unwrap()["state"], "removing");
    let ledger = load(&path);
    assert_eq!(ledger.rules.len(), 2, "{ledger:?}");
    assert_eq!(
        ledger.rules.iter().find(|r| r.id == id).unwrap().state,
        REMOVING
    );
}

// Prevents: "Saved in .claude/settings.local.json" untrue when Claude Code
// took the answer only in its terminal (its Yes allows once): the worker
// writes the rule itself, through a symbolic link to its target, once.
#[test]
fn project_rules_are_added_to_settings_local_json() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    let real = root.path().join("shared-settings.json");
    std::fs::write(
        &real,
        r#"{"permissions":{"allow":["Bash(ls *)"]},"model":"x"}"#,
    )
    .unwrap();
    let link = dir.join("settings.local.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let updates = [bash_rule("npm test *", "localSettings")];
    assert_eq!(
        add_settings_rules(&link, &updates).unwrap(),
        ["Bash(npm test *)"]
    );
    assert!(
        add_settings_rules(&link, &updates).unwrap().is_empty(),
        "once"
    );
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let v: Value = serde_json::from_slice(&std::fs::read(&real).unwrap()).unwrap();
    assert_eq!(
        v["permissions"]["allow"],
        json!(["Bash(ls *)", "Bash(npm test *)"])
    );
    assert_eq!(v["model"], "x");
    // No file yet: one is made.
    let fresh = root.path().join("new/.claude/settings.local.json");
    add_settings_rules(&fresh, &updates).unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&fresh).unwrap()).unwrap();
    assert_eq!(
        v,
        json!({ "permissions": { "allow": ["Bash(npm test *)"] } })
    );
    // A file that is not JSON is left alone.
    std::fs::write(&fresh, "{ not json").unwrap();
    assert!(add_settings_rules(&fresh, &updates).is_err());
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "{ not json");
}

// Prevents: a removed conversation rule still allowing (it is no longer
// re-armed), undone twice, or forgotten before Claude Code dropped it.
#[tokio::test]
async fn removing_a_conversation_rule_undoes_it_with_the_next_allow() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("npm test *", "session")],
            "Bash(npm test *)",
        ),
        None,
        "cc_p_1",
        "Bash",
    );
    let id = load(&session_file(&w.config.state_dir, "c1")).rules[0]
        .id
        .clone();
    // Claude Code runs (a pane would say so; here the daemon's listing).
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    let fake = root.path().join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho '[{\"id\":\"ab12cd34\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"u1\",\"status\":\"idle\"}]'\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let w = {
        let mut config = w.config.clone();
        config.claude_bin = fake;
        let w2 =
            crate::cli::worker::Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
        let s = w.world().sessions.remove("c1").unwrap();
        w2.world().sessions.insert("c1".into(), s);
        w2
    };
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer, json!({ "removed": true, "state": "removing" }));
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings")],
            "Bash",
            None
        )
        .is_none()
    );
    let list = w.permissions_list("c1").unwrap();
    assert_eq!(list["groups"][0]["rules"][0]["state"], "removing");
    let undo = w.undo_entries("c1");
    assert_eq!(
        undo,
        [
            json!({ "type": "removeRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" })
        ]
    );
    // Again with the next allow: Claude Code may have taken the last one
    // from its terminal, not the hook (PR #2225 review).
    assert_eq!(w.undo_entries("c1"), undo);
}

// Prevents: a mode's reversal sent with every allow (it would reset a mode
// chosen since), and a removal still undoing a rule the person allowed
// again in the meantime.
#[test]
fn a_modes_undo_goes_once_and_a_rule_allowed_again_is_kept() {
    let mode = json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" });
    let dirs =
        json!({ "type": "addDirectories", "directories": ["/srv/x"], "destination": "session" });
    let mut r = rule(1, "Write");
    r.update = mode.clone();
    r.updates = vec![mode, dirs];
    r.state = REMOVING.into();
    let mut ledger = Ledger { rules: vec![r] };
    let first = take_undo(&mut ledger);
    assert_eq!(first.len(), 2, "{first:?}");
    let again = take_undo(&mut ledger);
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(again[0]["type"], "removeDirectories");
    let mut back = ledger.rules[0].clone();
    back.id = "r_new".into();
    back.state = ACTIVE.into();
    back.undo_sent = false;
    record(&mut ledger, back);
    assert_eq!(ledger.rules.len(), 1);
    assert_eq!(ledger.rules[0].state, ACTIVE);
    assert!(take_undo(&mut ledger).is_empty());
}

// Prevents: removing a rule of a conversation whose Claude Code is not
// running leaving it "Removing…" for good (its session rules went with it).
#[tokio::test]
async fn a_rule_of_a_stopped_session_is_removed_at_once() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("make *", "session")],
            "Bash(make *)",
        ),
        None,
        "cc_p_1",
        "Bash",
    );
    let id = load(&session_file(&w.config.state_dir, "c1")).rules[0]
        .id
        .clone();
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer["state"], "removed");
    assert!(!session_file(&w.config.state_dir, "c1").exists());
    let error = w.permissions_remove("c1", &id).await.unwrap_err();
    assert!(error.to_string().contains("not_found"), "{error}");
}

fn local_settings(root: &Path) -> std::path::PathBuf {
    root.join("acme-web/.claude/settings.local.json")
}

// Prevents: a project rule's remove dropping the file's other keys or
// another rule, or removing a rule after the file changed under the list
// (D14, `rule_changed`).
#[tokio::test]
async fn removing_a_project_rule_edits_settings_local_json() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    std::fs::write(
        local_settings(root.path()),
        r#"{
  "permissions": {
    "allow": ["Bash(npm run lint)", "WebFetch(domain:docs.acme.dev)"],
    "deny": ["Bash(rm -rf *)"],
    "additionalDirectories": ["/home/dev/acme/shared"]
  },
  "env": { "ACME_REGION": "eu" },
  "enableAllProjectMcpServers": true
}
"#,
    )
    .unwrap();
    // The Chat allowed the WebFetch rule in this project.
    w.record_rule(
        "c1",
        &always(
            "project",
            vec![json!({ "type": "addRules", "rules": [{ "toolName": "WebFetch", "ruleContent": "domain:docs.acme.dev" }], "behavior": "allow", "destination": "localSettings" })],
            "WebFetch(domain:docs.acme.dev)",
        ),
        Some("Pixel · 3f2a"),
        "cc_p_9",
        "Bash",
    );
    let list = w.permissions_list("c1").unwrap();
    let local = &list["groups"][1];
    assert_eq!(local["where"], "local");
    assert_eq!(local["removable"], true);
    let rules = local["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0]["text"], "Bash(npm run lint)");
    assert_eq!(rules[0]["outside_app"], true);
    assert_eq!(rules[0]["plain"], "exactly npm run lint");
    assert_eq!(rules[1]["by"], "Pixel · 3f2a");
    assert_eq!(rules[1]["plain"], "pages on docs.acme.dev");
    assert_eq!(rules[2]["behavior"], "deny");
    assert_eq!(list["directories"], json!(["/home/dev/acme/shared"]));
    assert_eq!(list["groups"][2]["removable"], false);

    // Someone edits the file: the list's ids no longer name the same rules.
    let stale = rules[0]["id"].as_str().unwrap().to_string();
    let fetch = rules[1]["id"].as_str().unwrap().to_string();
    let text = std::fs::read_to_string(local_settings(root.path())).unwrap();
    std::fs::write(
        local_settings(root.path()),
        text.replace(r#"["Bash(npm run lint)", "#, r#"["Bash(npm ci)", "#),
    )
    .unwrap();
    let error = w.permissions_remove("c1", &stale).await.unwrap_err();
    assert!(error.to_string().contains("rule_changed"), "{error}");

    let answer = w.permissions_remove("c1", &fetch).await.unwrap();
    assert_eq!(answer, json!({ "removed": true, "state": "removed" }));
    let after: Value =
        serde_json::from_str(&std::fs::read_to_string(local_settings(root.path())).unwrap())
            .unwrap();
    assert_eq!(
        after,
        json!({
            "permissions": {
                "allow": ["Bash(npm ci)"],
                "deny": ["Bash(rm -rf *)"],
                "additionalDirectories": ["/home/dev/acme/shared"],
            },
            "env": { "ACME_REGION": "eu" },
            "enableAllProjectMcpServers": true,
        })
    );
    assert!(
        load(&project_file(
            &w.config.state_dir,
            &w.with("c1", |s| s.cwd.clone()).unwrap()
        ))
        .rules
        .is_empty()
    );
    let leftovers: Vec<_> = std::fs::read_dir(root.path().join("acme-web/.claude"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, ["settings.local.json"], "no temporary file left");
}

// Prevents: the team's or the global rules removed from the app (they are
// read-only there, D3).
#[tokio::test]
async fn team_and_global_rules_are_read_only() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    std::fs::write(
        root.path().join("acme-web/.claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(npm test *)"]}}"#,
    )
    .unwrap();
    let list = w.permissions_list("c1").unwrap();
    let team = list["groups"][2]["rules"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(team.starts_with("t_allow:0:"), "{team}");
    let error = w.permissions_remove("c1", &team).await.unwrap_err();
    assert!(error.to_string().contains("not_removable"), "{error}");
    let error = w
        .permissions_remove("c1", "g_allow:0:00000000")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not_removable"), "{error}");
}

// Prevents: the rules screen saying "default" for a background session
// that runs in auto, or ignoring the conversation's accept-edits rule.
#[tokio::test]
async fn the_list_names_the_conversations_mode() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    assert_eq!(w.permissions_list("c1").unwrap()["mode"], "auto");
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })],
            "acceptEdits mode",
        ),
        None,
        "cc_p_3",
        "Bash",
    );
    let list = w.permissions_list("c1").unwrap();
    assert_eq!(list["mode"], "acceptEdits");
    assert_eq!(
        list["groups"][0]["subtitle"],
        "Billing retry tests · in Claude Code's memory until it ends"
    );
    assert_eq!(
        args_mode(&["--permission-mode".into(), "manual".into()]).as_deref(),
        Some("default")
    );
}

// Prevents: the rules screen (and a side chat's check) saying "auto" for a
// Claude Code that started in the mode picked in its chat, or that mode over a
// stricter one of the settings; and "Allow all edits" lost in a chat on Manual,
// whose Claude Code starts without the rule's mode.
#[tokio::test]
async fn the_list_says_the_mode_picked_in_the_chat() {
    use crate::cli::chat_mode::ChatMode;
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let w = worker(&root);
    let started = |mode| {
        w.with("c1", |s| {
            s.launch = Some(crate::cli::sess::Launch {
                mode: Some(mode),
                ..launched()
            });
        });
        w.permissions_list("c1").unwrap()["mode"].clone()
    };
    assert_eq!(started(ChatMode::Manual), "default");
    assert_eq!(w.mode_of("c1"), "default");
    assert_eq!(started(ChatMode::Auto), "auto");
    std::fs::write(
        root.join("acme-web/.claude/settings.local.json"),
        r#"{"permissions":{"defaultMode":"plan"}}"#,
    )
    .unwrap();
    assert_eq!(started(ChatMode::Auto), "plan");
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })],
            "acceptEdits mode",
        ),
        None,
        "cc_p_1",
        "Edit",
    );
    assert_eq!(started(ChatMode::Manual), "acceptEdits");
    assert!(w.rearm_rule("c1", &[], "Edit", Some("a.ts")).is_some());
}

// Prevents: the rules screen saying "auto" (or the accept-edits rule)
// for a conversation whose Claude Code runs with
// --dangerously-skip-permissions and asks nothing (D9), or "bypass" for one
// that does not, or for an agent's sub-agent.
#[tokio::test]
async fn the_list_says_bypass_while_claude_code_skips_permission_prompts() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let launch = |skip: Option<bool>| crate::cli::sess::Launch {
        version: crate::cli::sess::LAUNCH_VERSION,
        hooks: true,
        stream: true,
        model: None,
        effort: None,
        config_dir: None,
        skip_permissions: skip,
        skip_seen: None,
        mode_reset: false,
        waits_ms: None,
        own_settings: true,
        limited: false,
        auto_compact: None,
        engine_url: None,
        follows: false,
        mode: None,
    };
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })],
            "acceptEdits mode",
        ),
        None,
        "cc_p_3",
        "Bash",
    );
    w.with("c1", |s| s.launch = Some(launch(Some(true))));
    assert_eq!(
        w.permissions_list("c1").unwrap()["mode"],
        "bypassPermissions"
    );
    // A sub-agent's list is its parent's.
    assert_eq!(
        w.permissions_list("c1_sub").unwrap()["mode"],
        "bypassPermissions"
    );
    w.with("c1", |s| s.launch = Some(launch(Some(false))));
    assert_eq!(w.permissions_list("c1").unwrap()["mode"], "acceptEdits");
    // Started before the setting: only what its transcript proves, read
    // once before the list (`settle_skip_seen`, off the async runtime),
    // never what harness.claude_args say today (D9).
    w.with("c1", |s| s.launch = Some(launch(None)));
    assert_eq!(w.permissions_list("c1").unwrap()["mode"], "acceptEdits");
    let mut config = w.config.clone();
    config.claude_args = vec!["--dangerously-skip-permissions".into()];
    let with_args = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
    let cwd = root.path().join("acme-web").to_string_lossy().into_owned();
    let mut s = Sess::new("c2", &cwd);
    s.claude_session_id = Some("u2".into());
    s.launch = Some(launch(None));
    with_args.world().sessions.insert("c2".into(), s);
    let seen = |w: &Worker| w.with("c2", |s| s.launch.as_ref().and_then(|l| l.skip_seen));
    // No transcript yet: nothing proven, asked again next time.
    with_args.settle_skip_seen("c2").await;
    assert_eq!(seen(&with_args), Some(None));
    assert_eq!(with_args.permissions_list("c2").unwrap()["mode"], "auto");
    let transcript = with_args
        .config
        .config_dir
        .join("projects")
        .join(crate::cli::worker::slug_for(&cwd))
        .join("u2.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    let mode = |m: &str| {
        std::fs::write(
            &transcript,
            format!("{{\"type\":\"permission-mode\",\"permissionMode\":\"{m}\"}}\n"),
        )
        .unwrap()
    };
    mode("bypassPermissions");
    // The list itself never reads the transcript.
    assert_eq!(with_args.permissions_list("c2").unwrap()["mode"], "auto");
    with_args.settle_skip_seen("c2").await;
    assert_eq!(seen(&with_args), Some(Some(true)));
    assert_eq!(
        with_args.permissions_list("c2").unwrap()["mode"],
        "bypassPermissions"
    );
    // Read once: saved with the session, not read again at every list.
    mode("auto");
    with_args.settle_skip_seen("c2").await;
    assert_eq!(
        with_args.permissions_list("c2").unwrap()["mode"],
        "bypassPermissions"
    );
    with_args.flush_state().await;
    let saved: Value =
        serde_json::from_slice(&std::fs::read(with_args.config.state_file()).unwrap()).unwrap();
    assert_eq!(saved["sessions"][0]["launch"]["skip_seen"], true, "{saved}");
    // A transcript that runs in another mode reads as no.
    with_args.with("c2", |s| s.launch = Some(launch(None)));
    with_args.settle_skip_seen("c2").await;
    assert_eq!(seen(&with_args), Some(Some(false)));
    assert_eq!(with_args.permissions_list("c2").unwrap()["mode"], "auto");
    // An agent's sub-agent never runs in bypass (D5).
    with_args.with("c2", |s| {
        s.delegated = true;
        s.launch = Some(launch(Some(true)));
    });
    assert_ne!(
        with_args.permissions_list("c2").unwrap()["mode"],
        "bypassPermissions"
    );
}

// Prevents: a settings edit written in place (a crash leaves half a file).
#[test]
fn files_are_replaced_whole() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a/b.json");
    write_atomic(&path, b"{}\n").unwrap();
    write_atomic(&path, b"{\"x\":1}\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"x\":1}\n");
    assert_eq!(std::fs::read_dir(root.path().join("a")).unwrap().count(), 1);
}

// Prevents: a remove through a symlinked settings.local.json replacing the
// link with a plain file (the shared target keeps the rule), and an id
// that names another key of the file (`defaultMode`, `hooks`) removing it.
#[test]
fn removals_go_through_links_and_only_into_permission_lists() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real.json");
    std::fs::write(
        &real,
        r#"{"permissions":{"allow":["Bash(ls *)","Bash(make *)"],"additionalDirectories":["/srv/x"],"defaultMode":"acceptEdits"},"hooks":{"Stop":[]}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join(".claude")).unwrap();
    let link = root.path().join(".claude/settings.local.json");
    std::os::unix::fs::symlink("../real.json", &link).unwrap();
    let id = settings_id("l", "allow", 1, "Bash(make *)");
    assert_eq!(
        remove_settings_rule(&link, &id).unwrap().text,
        "Bash(make *)"
    );
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let v: Value = serde_json::from_slice(&std::fs::read(&real).unwrap()).unwrap();
    assert_eq!(v["permissions"]["allow"], json!(["Bash(ls *)"]));
    assert_eq!(v["hooks"], json!({ "Stop": [] }));
    for (key, text) in [
        ("additionalDirectories", "/srv/x"),
        ("defaultMode", "acceptEdits"),
    ] {
        let bad = format!("l_{key}:0:{}", sha8(text));
        assert_eq!(
            remove_settings_rule(&link, &bad),
            Err(RemoveError::NotRemovable),
            "{key}"
        );
    }
    let v: Value = serde_json::from_slice(&std::fs::read(&real).unwrap()).unwrap();
    assert_eq!(v["permissions"]["additionalDirectories"], json!(["/srv/x"]));
}

#[test]
fn a_file_outside_the_project_reads_from_home() {
    let home = std::ffi::OsStr::new("/home/dev");
    assert_eq!(
        home_path(Path::new("/home/dev/.claude/settings.json"), Some(home)),
        "~/.claude/settings.json"
    );
    assert_eq!(
        home_path(Path::new("/srv/claude/settings.json"), Some(home)),
        "/srv/claude/settings.json"
    );
    assert_eq!(
        home_path(Path::new("/home/dev2/settings.json"), Some(home)),
        "/home/dev2/settings.json"
    );
    assert_eq!(
        home_path(Path::new("/srv/settings.json"), None),
        "/srv/settings.json"
    );
}

// Prevents: a rule written with a bidi override or a zero-width character
// reading on the rules screen as something other than what Claude Code runs
// (D115); its id still removes it.
#[tokio::test]
async fn rule_texts_on_the_list_carry_no_hidden_characters() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    std::fs::write(
        local_settings(root.path()),
        "{\"permissions\":{\"allow\":[\"Bash(echo \u{202E}txt.exe\u{200B})\"]}}",
    )
    .unwrap();
    let list = w.permissions_list("c1").unwrap();
    let rule = &list["groups"][1]["rules"][0];
    let text = rule["text"].as_str().unwrap();
    assert_eq!(text, "Bash(echo txt.exe)");
    for field in ["text", "plain"] {
        let value = rule[field].as_str().unwrap();
        assert!(
            !value.contains(['\u{202E}', '\u{200B}']),
            "{field}: {value:?}"
        );
    }
    let id = rule["id"].as_str().unwrap().to_string();
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer["removed"], true);
}

// Prevents: an unknown conversation reported as a missing rule.
#[tokio::test]
async fn an_unknown_conversation_is_named_as_such() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let error = w.permissions_list("nope").unwrap_err().to_string();
    assert!(error.contains("not_found"), "{error}");
    assert!(
        error.contains("No conversation nope on this engine."),
        "{error}"
    );
    let error = w
        .permissions_remove("nope", "l_allow:0:00000000")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("No conversation nope on this engine."),
        "{error}"
    );
}

// Prevents: two conversations whose ids differ only where the old file name
// replaced characters (`work.one`, `work_one`) sharing a ledger, one's rule
// listed and armed again in the other (PR #2225 review).
#[test]
fn every_conversation_has_a_ledger_of_its_own() {
    let state = Path::new("/state");
    assert_ne!(
        session_file(state, "work.one"),
        session_file(state, "work_one")
    );
    assert_ne!(session_file(state, "a/b"), session_file(state, "a_b"));
    assert_eq!(session_file(state, "c1"), session_file(state, "c1"));
    assert!(session_file(state, "../x").starts_with("/state/rules"));
}

// Prevents: the temporary copy of a private settings file readable by
// others while it is written (created under the umask, its mode set only
// after the bytes were in), and a new ledger readable by others.
#[test]
fn temporary_files_are_the_owners_only() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (tmp, _file) = create_temp(root.path(), "settings.local.json").unwrap();
    let mode = std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
    // An existing file keeps its mode; a new one is the owner's only.
    let shared = root.path().join("shared.json");
    std::fs::write(&shared, "{}").unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o640)).unwrap();
    write_atomic(&shared, b"{\"x\":1}\n").unwrap();
    let mode = std::fs::metadata(&shared).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "{mode:o}");
    let new = root.path().join("new.json");
    write_atomic(&new, b"{}\n").unwrap();
    let mode = std::fs::metadata(&new).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
}

// Prevents: a write that put the new file in place and then failed on its
// folder (no read permission on it) reported failed, so a removal retried
// with the same id answered `rule_changed` (PR #2225 review): the folder is
// opened before anything changes, and the file stays as it was.
#[test]
fn a_folder_that_cannot_be_opened_fails_the_write_before_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("locked");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.local.json");
    std::fs::write(&path, "old\n").unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o300)).unwrap();
    let written = write_atomic(&path, b"new\n");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if std::fs::File::open(&dir).is_ok() && unsafe { libc::geteuid() } == 0 {
        return; // root reads any folder
    }
    assert!(written.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old\n");
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "no temporary file left"
    );
}

// Prevents: a settings file someone else changed while the worker wrote it
// (Claude Code saving a rule chosen in its terminal) losing that change.
#[test]
fn a_file_changed_during_a_write_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.local.json");
    std::fs::write(&path, "A").unwrap();
    let before = std::fs::read(&path).unwrap();
    let replaced = replace_file(&path, b"B", || {
        std::fs::write(&path, "C").unwrap();
        holds(&path, Some(&before))
    })
    .unwrap();
    assert!(!replaced);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "C");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    assert!(holds(&root.path().join("none"), None));
}

// Prevents: two rule changes made at once (a card's Always and another,
// a removal) each writing the ledger it read, one of them lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_recorded_at_once_all_stay() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let w = w.clone();
            std::thread::spawn(move || {
                for n in 0..10 {
                    let content = format!("make t{t}n{n} *");
                    w.record_rule(
                        "c1",
                        &always(
                            "session",
                            vec![bash_rule(&content, "session")],
                            &format!("Bash({content})"),
                        ),
                        None,
                        "cc_p_1",
                        "Bash",
                    );
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(
        load(&session_file(&w.config.state_dir, "c1")).rules.len(),
        80
    );
}

// Prevents: a remove deciding with a liveness answer read before a turn
// started and armed the rule again in a new session: the rule is
// `removing` (never armed again, the gate asking) from the start of the
// remove, not only once the daemon answered (PR #2225 review).
#[tokio::test]
async fn a_rule_is_not_armed_again_while_its_remove_waits() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let make = bash_rule("make *", "session");
    w.record_rule(
        "c1",
        &always("session", vec![make.clone()], "Bash(make *)"),
        None,
        "cc_p_1",
        "Bash",
    );
    let path = session_file(&w.config.state_dir, "c1");
    let id = load(&path).rules[0].id.clone();
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    let w = with_claude(&w, root.path(), &held_listing(root.path(), ""));
    let suggestions = vec![bash_rule("make *", "localSettings")];
    assert!(w.rearm_rule("c1", &suggestions, "Bash", None).is_some());
    let remove = {
        let (w, id) = (w.clone(), id.clone());
        tokio::spawn(async move { w.permissions_remove("c1", &id).await })
    };
    // The daemon is being asked, and answers once the test lets it.
    asked(root.path()).await;
    assert_eq!(load(&path).rules[0].state, REMOVING);
    assert!(w.rearm_rule("c1", &suggestions, "Bash", None).is_none());
    let event = json!({ "tool_name": "Bash", "tool_input": { "command": "make all" }, "cwd": "/" });
    assert!(w.gate("c1", &event).is_some());
    std::fs::write(root.path().join("release"), "").unwrap();
    assert_eq!(remove.await.unwrap().unwrap()["state"], "removed");
    assert!(load(&path).rules.is_empty());
}

/// [`listing`], with `agents` held until `<root>/release` exists, having
/// made `<root>/entered`.
fn held_listing(root: &Path, row: &str) -> String {
    format!(
        "if [ \"$1\" = agents ]; then touch '{entered}'; while [ ! -e '{release}' ]; do sleep 0.05; done; fi\n{}",
        listing(root, row),
        entered = root.join("entered").display(),
        release = root.join("release").display(),
    )
}

/// Waits until the fake daemon is being asked (`held_listing`).
async fn asked(root: &Path) {
    let end = now_ms() + 10_000;
    while !root.join("entered").exists() {
        assert!(now_ms() < end, "the daemon was never asked");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// A `claude` that logs its first argument to `<root>/log` and lists
/// `ab12cd34` with `row`'s fields (none: no session).
fn listing(root: &Path, row: &str) -> String {
    let log = root.join("log");
    let list = if row.is_empty() {
        "[]".to_string()
    } else {
        format!("[{{\"id\":\"ab12cd34\",\"kind\":\"background\",{row}}}]")
    };
    format!(
        "echo \"$1\" >> '{}'\ncase \"$1\" in agents) echo '{list}' ;; esac",
        log.display()
    )
}

fn logged(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join("log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// `c1` with the removing rule `Bash(make *)` and background session `ab12cd34`.
fn removing(root: &Path) -> (Arc<Worker>, std::path::PathBuf) {
    let w = worker(root);
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("make *", "session")],
            "Bash(make *)",
        ),
        None,
        "cc_p_1",
        "Bash",
    );
    let path = session_file(&w.config.state_dir, "c1");
    let mut ledger = load(&path);
    ledger.rules[0].state = REMOVING.into();
    save(&path, &ledger).unwrap();
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    (w, path)
}

// Prevents: the idle restart stopping a session the daemon lists as working
// (a prompt typed in its terminal) or waiting on a dialog, or one whose turn
// started while the daemon was asked (a terminal turn takes no launch
// lock), and a listing row it cannot read taken for the session gone.
#[tokio::test]
async fn the_idle_restart_never_stops_a_busy_session() {
    for row in [
        "\"pid\":7,\"status\":\"working\"",
        "\"pid\":7,\"status\":\"idle\",\"state\":\"blocked\",\"waitingFor\":\"dialog open\"",
        "\"pid\":\"7\",\"status\":\"idle\"",
    ] {
        let root = tempfile::tempdir().unwrap();
        let (w, path) = removing(root.path());
        let w = with_claude(&w, root.path(), &listing(root.path(), row));
        w.rules_tick().await;
        assert!(!logged(root.path()).iter().any(|c| c == "stop"), "{row}");
        assert_eq!(load(&path).rules[0].state, REMOVING, "{row}");
    }
    // Idle for the daemon, but a turn started while it was asked.
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    let body = held_listing(root.path(), "\"pid\":7,\"status\":\"idle\"");
    let w = with_claude(&w, root.path(), &body);
    let tick = {
        let w = w.clone();
        tokio::spawn(async move { w.rules_tick().await })
    };
    // Past the first idle look: the daemon is being asked.
    asked(root.path()).await;
    w.with("c1", |s| {
        s.turn = Some(crate::cli::sess::Turn::new("t9", now_ms()))
    });
    std::fs::write(root.path().join("release"), "").unwrap();
    tick.await.unwrap();
    assert!(!logged(root.path()).iter().any(|c| c == "stop"));
    assert_eq!(load(&path).rules[0].state, REMOVING);
    // Idle everywhere: stopped, and the rule goes.
    w.with("c1", |s| s.turn = None);
    let w = with_claude(
        &w,
        root.path(),
        &listing(root.path(), "\"pid\":7,\"status\":\"idle\""),
    );
    w.rules_tick().await;
    assert!(logged(root.path()).iter().any(|c| c == "stop"));
    // The fake still lists it after the stop: kept until gone.
    assert_eq!(load(&path).rules[0].state, REMOVING);
}

// Prevents: the idle restart never happening while an interactive `claude`
// runs in the same folder (QA-1): Claude Code 2.1.348 lists those with no
// `id`, and a reply that ended with a question (a `blocked` job, idle,
// waiting on nothing: QA-3) is no work in progress either.
#[tokio::test]
async fn an_interactive_claude_beside_it_never_holds_the_idle_restart() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    let interactive = r#"{"cwd":"/home/dev/acme-web","kind":"interactive","name":"acme-web","pid":4242,"sessionId":"6f1c2a9e-0d4b-4c1e-9a77-3b5f0e8d2c11","startedAt":1765800000000,"status":"busy"}"#;
    let ours = r#"{"id":"ab12cd34","kind":"background","pid":7,"sessionId":"u1","status":"idle","state":"blocked"}"#;
    let body = format!(
        "echo \"$1\" >> '{}'\ncase \"$1\" in agents) echo '[{interactive},{ours}]' ;; esac",
        root.path().join("log").display()
    );
    let w = with_claude(&w, root.path(), &body);
    w.rules_tick().await;
    assert!(logged(root.path()).iter().any(|c| c == "stop"));
    // The fake still lists it after the stop: kept until gone.
    assert_eq!(load(&path).rules[0].state, REMOVING);
}

// Prevents: a removed rule kept for ever behind a background shell or
// monitor (one may run for ever): they never hold the idle restart, which
// ends them (logged).
#[tokio::test]
async fn a_background_shell_never_holds_the_idle_restart() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    let shell: crate::cli::background::Item = serde_json::from_value(json!({
        "id": "bg_1", "kind": "shell", "n": 1, "tool_call_id": "toolu_1",
        "transcript_session_id": "u1", "state": "running", "started_at_ms": 1, "rev": 1,
    }))
    .unwrap();
    w.with("c1", |s| s.background.items.push(shell));
    let w = with_claude(
        &w,
        root.path(),
        &listing(root.path(), "\"pid\":7,\"status\":\"idle\""),
    );
    assert_eq!(w.with("c1", |s| s.background.busy()), Some(true));
    w.rules_tick().await;
    assert!(logged(root.path()).iter().any(|c| c == "stop"));
    // The fake still lists it after the stop: kept until gone.
    assert_eq!(load(&path).rules[0].state, REMOVING);
}

// Prevents: removing a deny (or an ask) of the same text as an allow the
// Chat approved dropping the allow's who and when, the allow then listed
// as added outside the app (PR #2225 review).
#[tokio::test]
async fn removing_a_deny_keeps_the_allows_attribution() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    std::fs::write(
        local_settings(root.path()),
        r#"{"permissions":{"allow":["Bash(make *)"],"deny":["Bash(make *)"]}}"#,
    )
    .unwrap();
    w.record_rule(
        "c1",
        &always(
            "project",
            vec![bash_rule("make *", "localSettings")],
            "Bash(make *)",
        ),
        Some("Pixel · 3f2a"),
        "cc_p_9",
        "Bash",
    );
    let list = w.permissions_list("c1").unwrap();
    let deny = list["groups"][1]["rules"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(deny.starts_with("l_deny:"), "{deny}");
    w.permissions_remove("c1", &deny).await.unwrap();
    let list = w.permissions_list("c1").unwrap();
    let rules = list["groups"][1]["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["by"], "Pixel · 3f2a");
    assert!(rules[0].get("outside_app").is_none(), "{rules:?}");
    // The allow itself: its record goes with it.
    let allow = rules[0]["id"].as_str().unwrap().to_string();
    w.permissions_remove("c1", &allow).await.unwrap();
    let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
    assert!(
        load(&project_file(&w.config.state_dir, &cwd))
            .rules
            .is_empty()
    );
}

// Prevents: the gate's file for a worker restart missing a removed rule
// (the gate then has no answer and Claude Code's copy of the rule allows),
// or keeping one the restart already dropped.
#[tokio::test]
async fn the_gate_file_follows_the_removing_rules() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    let file = gate_file(&w.config.hook_socket());
    w.with("c1", |s| s.claude_session_id = Some("u1".into()));
    w.write_gate_file().unwrap();
    let removing: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(removing["u1"][0]["text"], "Bash(make *)");
    let event = json!({ "session_id": "u1", "tool_name": "Bash", "tool_input": { "command": "make all" }, "cwd": "/" });
    assert!(gate_offline(&removing, &event).is_some());
    std::fs::remove_file(&path).unwrap();
    w.write_gate_file().unwrap();
    assert!(!file.exists());
}

// Prevents: the gate letting a removed rule allow in a Claude session the
// worker does not know (its state lost in a restart: no conversation, so
// no answer), and the worker's next write dropping that session from the
// gate's file (PR #2225 review).
#[tokio::test]
async fn the_gate_answers_from_its_file_for_a_session_it_does_not_know() {
    let root = tempfile::tempdir().unwrap();
    let (w, _path) = removing(root.path());
    w.with("c1", |s| s.claude_session_id = Some("u1".into()));
    let file = gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let lost =
        json!({ "u9": [{ "text": "Bash(make *)", "entries": [bash_rule("make *", "session")] }] });
    std::fs::write(&file, lost.to_string()).unwrap();
    w.write_gate_file().unwrap();
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept["u9"], lost["u9"]);
    assert_eq!(kept["u1"][0]["text"], "Bash(make *)");
    let event = |command: &str| {
        json!({
            "hook_event_name": "PreToolUse", "session_id": "u9", "cwd": "/",
            "tool_name": "Bash", "tool_input": { "command": command },
            crate::cli::hooks::GATE: true,
        })
    };
    let asked = w
        .on_hook(event("make all"), crate::cli::hooks::Abort::default())
        .await
        .expect("an ask");
    assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
    assert!(
        w.on_hook(event("npm test"), crate::cli::hooks::Abort::default())
            .await
            .is_none()
    );
}

// Prevents: a remove answered as done while the gate's file could not say
// so (the worker away, the rule would allow again), and no way to write it
// again (PR #2225 review).
#[tokio::test]
async fn a_remove_the_gates_file_does_not_hold_fails_and_can_be_retried() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    w.with("c1", |s| {
        s.claude_session_id = Some("u1".into());
        s.bg = None;
    });
    let mut ledger = load(&path);
    ledger.rules[0].state = ACTIVE.into();
    save(&path, &ledger).unwrap();
    let id = ledger.rules[0].id.clone();
    // A folder where the file goes: it cannot be written.
    let file = gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(&file).unwrap();
    let error = w.permissions_remove("c1", &id).await.unwrap_err();
    assert!(error.to_string().contains("gate"), "{error}");
    assert_eq!(load(&path).rules[0].state, REMOVING);
    std::fs::remove_dir(&file).unwrap();
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer["state"], "removed");
}

// Prevents: a mode's reversal sent with every allow when the ledger cannot
// record that it went (it would reset a mode chosen since); the rule and
// folder removals still go (PR #2225 review).
#[tokio::test]
async fn a_modes_undo_not_recorded_is_not_sent() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let mode = json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" });
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![mode, bash_rule("make *", "session")],
            "accept edits",
        ),
        None,
        "cc_p_1",
        "Write",
    );
    let path = session_file(&w.config.state_dir, "c1");
    let mut ledger = load(&path);
    ledger.rules[0].state = REMOVING.into();
    save(&path, &ledger).unwrap();
    let dir = path.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    // A runner that writes past a folder's mode (root) cannot fail the save.
    if std::fs::File::create_new(dir.join(".probe")).is_ok() {
        let _ = std::fs::remove_file(dir.join(".probe"));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        eprintln!("skipped: this runner writes into a read-only folder");
        return;
    }
    let undo = w.undo_entries("c1");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(undo.iter().all(|e| e["type"] != "setMode"), "{undo:?}");
    assert!(undo.iter().any(|e| e["type"] == "removeRules"), "{undo:?}");
    assert!(!load(&path).rules[0].undo_sent);
}

// Prevents: a session whose stop for the idle restart failed (or was not
// confirmed) left with no terminal attached: its dialogs no longer reach
// the Chat (PR #2225 review).
#[tokio::test]
async fn a_restart_not_confirmed_keeps_the_terminal() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    let body = format!(
        "case \"$1\" in attach) echo attach >> '{log}'; printf '\\342\\235\\257 \\n'; sleep 5; exit 0 ;; stop) echo stop >> '{log}'; exit 1 ;; esac\n{}",
        listing(root.path(), "\"pid\":7,\"status\":\"idle\""),
        log = root.path().join("log").display(),
    );
    let w = with_claude(&w, root.path(), &body);
    w.attach("c1", "ab12cd34").await.unwrap();
    let pane = w.pane("c1").unwrap();
    let end = now_ms() + 5_000;
    while !crate::cli::pane::idle_screen(&pane.screen()) {
        assert!(now_ms() < end, "{}", pane.screen());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    w.rules_tick().await;
    let end = now_ms() + 5_000;
    while logged(root.path())
        .iter()
        .filter(|c| *c == "attach")
        .count()
        < 2
        && now_ms() < end
    {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let log = logged(root.path());
    assert!(log.iter().any(|c| c == "stop"), "{log:?}");
    assert_eq!(log.iter().filter(|c| *c == "attach").count(), 2, "{log:?}");
    assert!(w.pane("c1").is_some_and(|p| p.alive()));
    assert_eq!(load(&path).rules[0].state, REMOVING);
    w.set_pane("c1", None);
}

// Prevents: a gate's file the worker cannot read taken for an empty one and
// replaced, dropping the removed rules it keeps for other sessions, with
// the remove answered as done (PR #2225 review).
#[tokio::test]
async fn a_gate_file_that_cannot_be_read_is_never_replaced() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    w.with("c1", |s| {
        s.claude_session_id = Some("u1".into());
        s.bg = None;
    });
    let mut ledger = load(&path);
    ledger.rules[0].state = ACTIVE.into();
    save(&path, &ledger).unwrap();
    let id = ledger.rules[0].id.clone();
    let file = gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ \"u9\": [").unwrap();
    let error = w.permissions_remove("c1", &id).await.unwrap_err();
    assert!(error.to_string().contains("gate"), "{error}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ \"u9\": [");
    assert_eq!(load(&path).rules[0].state, REMOVING);
    std::fs::remove_file(&file).unwrap();
    let answer = w.permissions_remove("c1", &id).await.unwrap();
    assert_eq!(answer["state"], "removed");
}

// Prevents: a copy on its way taking the id of a session the gate's file
// names (the worker lost it), so the gate read the copy's ledger and a
// removed rule allowed (PR #2225 review).
#[tokio::test]
async fn a_copy_on_its_way_does_not_take_a_session_the_gate_file_names() {
    let root = tempfile::tempdir().unwrap();
    let (w, _path) = removing(root.path());
    let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
    let mut copy = Sess::new("c2", &cwd);
    copy.copy_pending = true;
    w.world().sessions.insert("c2".into(), copy);
    let file = gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let saved =
        json!({ "u9": [{ "text": "Bash(make *)", "entries": [bash_rule("make *", "session")] }] });
    std::fs::write(&file, saved.to_string()).unwrap();
    // Prevents: any other hook (a prompt) adopting it for the copy, whose
    // ledger the gate then read (PR #2225 review).
    let prompt = json!({
        "hook_event_name": "UserPromptSubmit", "session_id": "u9", "cwd": cwd, "prompt": "hi",
    });
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        w.on_hook(prompt, crate::cli::hooks::Abort::default()),
    )
    .await
    .unwrap();
    assert!(answered.is_none(), "{answered:?}");
    assert_eq!(w.with("c2", |s| s.copy_pending), Some(true));
    let event = json!({
        "hook_event_name": "PreToolUse", "session_id": "u9", "cwd": cwd,
        "tool_name": "Bash", "tool_input": { "command": "make all" },
        crate::cli::hooks::GATE: true,
    });
    let asked = w
        .on_hook(event, crate::cli::hooks::Abort::default())
        .await
        .expect("an ask");
    assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
    assert_eq!(
        w.with("c2", |s| (s.copy_pending, s.claude_session_id.clone())),
        Some((true, None))
    );
}

// Prevents: a ledger that cannot be read taken for an empty one: the gate
// let a removed rule allow, its entry left the gate's file, and a write
// replaced the rules it holds (PR #2225 review).
#[tokio::test]
async fn a_ledger_that_cannot_be_read_keeps_what_it_removed() {
    let root = tempfile::tempdir().unwrap();
    let (w, path) = removing(root.path());
    w.with("c1", |s| {
        s.claude_session_id = Some("u1".into());
        s.bg = None;
    });
    let id = load(&path).rules[0].id.clone();
    w.write_gate_file().unwrap();
    let broken = "{ \"rules\": [";
    std::fs::write(&path, broken).unwrap();
    let event = json!({
        "hook_event_name": "PreToolUse", "session_id": "u1", "cwd": "/",
        "tool_name": "Bash", "tool_input": { "command": "make all" },
    });
    let asked = w.gate("c1", &event).expect("an ask from the gate's file");
    assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
    w.write_gate_file().unwrap();
    let file: Value =
        serde_json::from_slice(&std::fs::read(gate_file(&w.config.hook_socket())).unwrap())
            .unwrap();
    assert_eq!(file["u1"][0]["text"], "Bash(make *)");
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![bash_rule("npm test *", "session")],
            "Bash(npm test *)",
        ),
        None,
        "cc_p_2",
        "Bash",
    );
    let error = w.permissions_remove("c1", &id).await.unwrap_err();
    assert!(
        matches!(&error, Error::Remote { code, .. } if code == "invocation_failed"),
        "{error:?}"
    );
    w.rules_tick().await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
}

// Prevents: a gate's file that cannot be read taken for one that names no
// session: a copy on its way then took the id of a session it may name,
// and a removed rule allowed again (PR #2225 review).
#[tokio::test]
async fn an_unreadable_gate_file_lets_no_copy_take_a_session() {
    let root = tempfile::tempdir().unwrap();
    let (w, _path) = removing(root.path());
    let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
    let mut copy = Sess::new("c2", &cwd);
    copy.copy_pending = true;
    w.world().sessions.insert("c2".into(), copy);
    let file = gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // One it cannot parse, then one it cannot read (a folder in its place).
    for broken in [true, false] {
        if broken {
            std::fs::write(&file, "{ \"u9\": [").unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap();
        }
        let prompt = json!({
            "hook_event_name": "UserPromptSubmit", "session_id": "u9", "cwd": cwd, "prompt": "hi",
        });
        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            w.on_hook(prompt, crate::cli::hooks::Abort::default()),
        )
        .await
        .unwrap();
        assert!(answered.is_none(), "{answered:?}");
        let event = json!({
            "hook_event_name": "PreToolUse", "session_id": "u9", "cwd": cwd,
            "tool_name": "Bash", "tool_input": { "command": "npm test" },
            crate::cli::hooks::GATE: true,
        });
        let asked = w
            .on_hook(event, crate::cli::hooks::Abort::default())
            .await
            .expect("an ask");
        assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
        assert_eq!(
            w.with("c2", |s| (s.copy_pending, s.claude_session_id.clone())),
            Some((true, None)),
            "broken: {broken}"
        );
    }
}

/// A launch record, as a start saves it.
fn launched() -> crate::cli::sess::Launch {
    crate::cli::sess::Launch {
        version: crate::cli::sess::LAUNCH_VERSION,
        hooks: true,
        stream: true,
        model: None,
        effort: None,
        config_dir: None,
        skip_permissions: Some(false),
        skip_seen: None,
        mode_reset: false,
        waits_ms: None,
        own_settings: true,
        limited: false,
        auto_compact: None,
        engine_url: None,
        follows: false,
        mode: None,
    }
}

/// A `claude` that logs its first argument to `<root>/log`, lists
/// `ab12cd34` idle until it is stopped, and none after.
fn stops(root: &Path) -> String {
    format!(
        "echo \"$1\" >> '{log}'\ncase \"$1\" in agents) if [ -e '{stopped}' ]; then echo '[]'; else echo '[{{\"id\":\"ab12cd34\",\"kind\":\"background\",\"pid\":7,\"status\":\"idle\"}}]'; fi ;; stop) touch '{stopped}' ;; esac",
        log = root.join("log").display(),
        stopped = root.join("stopped").display(),
    )
}

// Prevents: Claude Code coming back in a removed rule's mode (QA-4):
// 2.1.348 resumes a session in the mode it last ran in, so the restart that
// drops a removed mode rule marks the next start to pass the mode the
// remaining rules give; a removed tool rule needs no mode (Claude Code
// never restores a session rule on a resume).
#[tokio::test]
async fn removing_a_mode_rule_has_the_next_start_reset_the_mode() {
    for (entries, text, resets) in [
        (
            vec![json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })],
            "acceptEdits mode",
            true,
        ),
        (
            vec![bash_rule("touch *", "session")],
            "Bash(touch *)",
            false,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.record_rule(
            "c1",
            &always("session", entries, text),
            None,
            "cc_p_1",
            "Bash",
        );
        let path = session_file(&w.config.state_dir, "c1");
        let id = load(&path).rules[0].id.clone();
        w.with("c1", |s| {
            s.bg = Some("ab12cd34".into());
            s.launch = Some(launched());
        });
        let w = with_claude(&w, root.path(), &stops(root.path()));
        assert_eq!(
            w.permissions_remove("c1", &id).await.unwrap()["state"],
            "removing"
        );
        w.rules_tick().await;
        assert!(logged(root.path()).iter().any(|c| c == "stop"), "{text}");
        assert!(load(&path).rules.is_empty(), "{text}");
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().map(|l| l.mode_reset)),
            Some(Some(resets)),
            "{text}"
        );
    }
}

// Prevents: the start after a removed mode rule passing a mode other than
// the one the rules screen shows (QA-4: it showed `manual` while Claude
// Code ran `acceptEdits`), one Claude Code would refuse, or a second one
// beside `harness.claude_args`'.
#[tokio::test]
async fn the_mode_after_a_removed_rule_is_the_one_the_rules_give() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let local = root.path().join("acme-web/.claude/settings.local.json");
    let team = root.path().join("acme-web/.claude/settings.json");
    let mode_in = |file: &Path, mode: &str| {
        std::fs::write(
            file,
            json!({ "permissions": { "defaultMode": mode } }).to_string(),
        )
        .unwrap()
    };
    // Nothing set: a background session's own default, auto.
    assert_eq!(w.restart_mode("c1").as_deref(), Some("auto"));
    // The folder's settings, local first; `default` is `manual` to the flag.
    mode_in(&team, "plan");
    assert_eq!(w.restart_mode("c1").as_deref(), Some("plan"));
    mode_in(&local, "manual");
    assert_eq!(w.restart_mode("c1").as_deref(), Some("manual"));
    mode_in(&local, "default");
    assert_eq!(w.restart_mode("c1").as_deref(), Some("manual"));
    // A sub-agent's is its parent's.
    assert_eq!(w.restart_mode("c1_sub").as_deref(), Some("manual"));
    // As the rules screen shows it.
    assert_eq!(w.permissions_list("c1").unwrap()["mode"], "default");
    // Another conversation rule that still sets a mode wins.
    w.record_rule(
        "c1",
        &always(
            "session",
            vec![json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })],
            "acceptEdits mode",
        ),
        None,
        "cc_p_2",
        "Edit",
    );
    assert_eq!(w.restart_mode("c1").as_deref(), Some("acceptEdits"));
    assert_eq!(w.permissions_list("c1").unwrap()["mode"], "acceptEdits");
    // Bypass in the settings, or a mode Claude Code would not take: left
    // to them.
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let local = root.path().join("acme-web/.claude/settings.local.json");
    mode_in(&local, "bypassPermissions");
    assert_eq!(w.restart_mode("c1"), None);
    mode_in(&local, "sometimes");
    assert_eq!(w.restart_mode("c1"), None);
    // An agent's sub-agent never runs in bypass: `manual` instead.
    mode_in(&local, "bypassPermissions");
    w.with("c1", |s| s.delegated = true);
    assert_eq!(w.restart_mode("c1").as_deref(), Some("manual"));
    // harness.claude_args name a mode: they are in the flags already.
    let mut config = w.config.clone();
    config.claude_args = vec!["--permission-mode".into(), "plan".into()];
    let with_args = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
    let cwd = root.path().join("acme-web").to_string_lossy().into_owned();
    with_args
        .world()
        .sessions
        .insert("c1".into(), Sess::new("c1", &cwd));
    assert_eq!(with_args.restart_mode("c1"), None);
}
