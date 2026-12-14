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
    assert!(!covers(&edits, "Bash", &cmd("ls"), ""));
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
    assert_eq!(w.gate("c1", &event("Bash", "npm run lint")), None);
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
    assert!(w.undo_entries("c1").is_empty(), "sent once");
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
    assert_eq!(remove_settings_rule(&link, &id).unwrap(), "Bash(make *)");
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
