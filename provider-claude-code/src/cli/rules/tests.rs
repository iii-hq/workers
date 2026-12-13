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
// asking again (P10), or a rule matched on part of its entries (a session
// choice that also added a folder re-armed by a request about the mode only).
#[tokio::test]
async fn a_recorded_rule_rearms_on_the_same_suggestions_only() {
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
    );
    // The same suggestion, as Claude Code sends it (localSettings).
    let (text, entries) = w
        .rearm_rule(
            "c1",
            &[bash_rule("npm test *", "localSettings")],
            "Bash",
            false,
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
            false
        )
        .is_some()
    );
    assert!(
        w.rearm_rule(
            "c1",
            &[bash_rule("npm run lint *", "localSettings")],
            "Bash",
            false
        )
        .is_none()
    );
    assert!(w.rearm_rule("c1", &[], "Bash", false).is_none());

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
    );
    assert!(
        w.rearm_rule("c1", std::slice::from_ref(&mode), "Bash", false)
            .is_none()
    );
    assert!(w.rearm_rule("c1", &[mode, dirs], "Bash", false).is_some());
    assert_eq!(w.added_dirs("c1"), ["/home/dev/acme/acme-api/src"]);

    let file: Value =
        serde_json::from_slice(&std::fs::read(session_file(&w.config.state_dir, "c1")).unwrap())
            .unwrap();
    assert_eq!(file["rules"][0]["by"], "Pixel · 3f2a");
    assert_eq!(file["rules"][0]["question_id"], "cc_p_1");
    assert_eq!(file["rules"][0]["state"], "active");
    assert_eq!(file["rules"][1]["updates"].as_array().unwrap().len(), 2);
}

// Prevents: "Allow all edits in this conversation" asked again after a
// restart: Claude Code 2.1.346 resumes with `permission_mode: acceptEdits`
// but asks for an edit anyway, with no suggestion to match (seen live on
// tier 2). The rule re-arms for an edit inside the conversation's folders,
// never for another tool or a path outside them.
#[tokio::test]
async fn allow_all_edits_rearms_without_suggestions() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let mode = json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" });
    w.record_rule(
        "c1",
        &always("session", vec![mode.clone()], "acceptEdits mode"),
        None,
        "cc_p_1",
    );
    let (_, entries) = w.rearm_rule("c1", &[], "Write", true).unwrap();
    assert_eq!(entries, std::slice::from_ref(&mode));
    assert!(w.rearm_rule("c1", &[], "Edit", true).is_some());
    assert!(w.rearm_rule("c1", &[], "Write", false).is_none());
    assert!(w.rearm_rule("c1", &[], "Bash", true).is_none());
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
    );
    assert!(w.rearm_rule("c1", &[], "Write", true).is_none());
}

// Prevents: the same Always chosen twice keeping two rules (two rows, two
// removes).
#[test]
fn the_same_rule_twice_is_one() {
    let mut ledger = Ledger::default();
    for n in 0..2 {
        record(
            &mut ledger,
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
            },
        );
    }
    assert_eq!(ledger.rules.len(), 1);
    assert_eq!(ledger.rules[0].id, "r_1");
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
            false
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
