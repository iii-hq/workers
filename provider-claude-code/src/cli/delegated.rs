//! A conversation an iii agent started as its sub-agent (`harness::spawn
//! { harness: "claude-code" }`, chat-harnesses H32). The harness marks each
//! of its turns with `parent_session_id`; the conversation stays delegated
//! from its first turn on (`Sess::delegated`, saved). It never runs with
//! more permission than the person's own conversations:
//!
//! - Claude Code never starts it in `bypassPermissions`: the flags that skip
//!   permission questions are dropped from `harness.claude_args`, a
//!   `bypassPermissions` mode (in those arguments or a settings file's
//!   `defaultMode`) becomes `default`, and its settings file sets
//!   `permissions.disableBypassPermissionsMode`, so it cannot switch there
//!   later either.
//! - Its permission questions are Chat cards (hooks or terminal cards), as
//!   in the person's own conversations, and only the person answers them:
//!   a turn is never typed as the answer to an open card, and a turn for a
//!   conversation Claude Code already runs undelegated is refused.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::cli::config::Config;
use crate::cli::worker::Worker;

/// The flags that run Claude Code without permission questions, or let it
/// switch to that mode.
const SKIP_FLAGS: [&str; 2] = [
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
];
const MODE_FLAG: &str = "--permission-mode";
const BYPASS: &str = "bypassPermissions";

/// Whether a turn's payload comes from an agent's sub-agent spawn.
pub fn is_delegated_turn(payload: &Value) -> bool {
    payload["parent_session_id"]
        .as_str()
        .is_some_and(|p| !p.trim().is_empty())
}

/// `harness.claude_args` for a delegated conversation: without the flags
/// that skip permission questions, and with `--permission-mode default` in
/// place of `bypassPermissions`. `settings_mode` is the `defaultMode` of the
/// settings files Claude Code reads for it, which the arguments override.
pub fn args(claude_args: &[String], settings_mode: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut mode = None;
    let mut it = claude_args.iter();
    while let Some(arg) = it.next() {
        if SKIP_FLAGS.contains(&arg.as_str()) {
            continue;
        }
        if arg == MODE_FLAG {
            mode = it.next().cloned();
            continue;
        }
        if let Some(value) = arg.strip_prefix("--permission-mode=") {
            mode = Some(value.to_string());
            continue;
        }
        out.push(arg.clone());
    }
    match (mode.as_deref(), settings_mode) {
        (Some(BYPASS), _) | (None, Some(BYPASS)) => {
            out.extend([MODE_FLAG.to_string(), "default".to_string()]);
        }
        (Some(mode), _) => out.extend([MODE_FLAG.to_string(), mode.to_string()]),
        (None, _) => {}
    }
    out
}

/// The `defaultMode` Claude Code takes from its settings files for a
/// conversation in `cwd` on `config` (the project's local, then its team
/// file, then the folder's own), as the rules screen reads it.
pub fn settings_mode(config: &Config, cwd: &Path) -> Option<String> {
    [
        cwd.join(".claude/settings.local.json"),
        cwd.join(".claude/settings.json"),
        config.config_dir.join("settings.json"),
    ]
    .iter()
    .filter_map(|path| serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok())
    .find_map(|file| {
        file["permissions"]["defaultMode"]
            .as_str()
            .map(str::to_string)
    })
}

/// The mode the rules screen shows: a delegated conversation never runs in
/// `bypassPermissions`.
pub fn shown_mode(delegated: bool, mode: String) -> String {
    if delegated && mode == BYPASS {
        "default".into()
    } else {
        mode
    }
}

/// The settings file of delegated conversations: the harness's own
/// (`main`), plus `permissions.disableBypassPermissionsMode`.
pub fn write_settings(main: &Path, delegated: &Path) -> Result<()> {
    let text = std::fs::read(main).with_context(|| format!("reading {}", main.display()))?;
    let mut settings: Value = serde_json::from_slice(&text)?;
    let object = settings
        .as_object_mut()
        .context("the harness's settings are not an object")?;
    let permissions = object.entry("permissions").or_insert_with(|| json!({}));
    if !permissions.is_object() {
        *permissions = json!({});
    }
    permissions["disableBypassPermissionsMode"] = json!("disable");
    let text = format!("{}\n", serde_json::to_string_pretty(&settings)?);
    crate::cli::hooks::write_private(delegated, text.as_bytes())
}

impl Worker {
    /// `<ns>::harness::turn`'s check of a delegated conversation, before
    /// anything is typed: `Ok(true)` when this turn made it delegated (save
    /// the state), `Err` with why the turn is refused.
    pub fn delegated_turn(&self, id: &str, payload: &Value) -> Result<bool, &'static str> {
        let delegated_turn = is_delegated_turn(payload);
        self.with(id, |s| {
            let mut marked = false;
            if delegated_turn && !s.delegated {
                // Claude Code already runs it with the person's own flags.
                if s.bg.is_some() || s.started {
                    return Err("an agent's sub-agent turn for a conversation the person started");
                }
                s.delegated = true;
                marked = true;
            }
            // Claude Code waits in a hook: the message would answer its
            // card, which only the person answers.
            if s.delegated && !s.asks.is_empty() {
                return Err("an agent's sub-agent waits on the person's answer to a card");
            }
            Ok(marked)
        })
        .unwrap_or(Ok(false))
    }

    /// The settings file and `harness.claude_args` a conversation's Claude
    /// Code starts with, on `target` in `cwd`.
    pub fn permission_flags(&self, id: &str, target: &Config, cwd: &Path) -> Vec<String> {
        if self.with(id, |s| s.delegated) != Some(true) {
            return vec![
                "--settings".to_string(),
                self.config.settings_file().to_string_lossy().into_owned(),
            ]
            .into_iter()
            .chain(self.config.claude_args.iter().cloned())
            .collect();
        }
        let mode = settings_mode(target, cwd);
        vec![
            "--settings".to_string(),
            self.config
                .delegated_settings_file()
                .to_string_lossy()
                .into_owned(),
        ]
        .into_iter()
        .chain(args(&self.config.claude_args, mode.as_deref()))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    // Prevents: an agent's sub-agent running without permission questions
    // because the person's own conversations do.
    #[test]
    fn bypass_flags_never_reach_a_delegated_conversation() {
        for given in [
            vec!["--dangerously-skip-permissions"],
            vec!["--allow-dangerously-skip-permissions", "--verbose"],
            vec!["--permission-mode", "bypassPermissions"],
            vec!["--permission-mode=bypassPermissions"],
        ] {
            let out = args(&strings(&given), None);
            assert!(!out.iter().any(|a| a.contains("dangerously")), "{out:?}");
            assert!(!out.iter().any(|a| a.contains(BYPASS)), "{out:?}");
        }
        assert_eq!(
            args(&strings(&["--permission-mode", "bypassPermissions"]), None),
            strings(&["--permission-mode", "default"])
        );
        assert_eq!(
            args(
                &strings(&["--allow-dangerously-skip-permissions", "--verbose"]),
                None
            ),
            strings(&["--verbose"])
        );
    }

    // Prevents: a settings file's bypass default reaching a delegated
    // conversation, or the person's own milder mode being lost.
    #[test]
    fn a_settings_bypass_becomes_default_and_other_modes_stay() {
        assert_eq!(
            args(&[], Some(BYPASS)),
            strings(&["--permission-mode", "default"])
        );
        assert!(args(&[], Some("acceptEdits")).is_empty());
        assert!(args(&[], None).is_empty());
        // The arguments override the settings file, as in Claude Code.
        assert_eq!(
            args(&strings(&["--permission-mode", "plan"]), Some(BYPASS)),
            strings(&["--permission-mode", "plan"])
        );
        assert_eq!(
            args(
                &strings(&["--model", "x", "--permission-mode", "manual"]),
                None
            ),
            strings(&["--model", "x", "--permission-mode", "manual"])
        );
    }

    #[test]
    fn the_settings_mode_reads_local_then_team_then_global() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("p");
        let global = dir.path().join("cfg");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&global).unwrap();
        let config = Config {
            claude_bin: dir.path().join("claude"),
            claude_args: Vec::new(),
            config_dir: global.clone(),
            config_dir_env: None,
            state_dir: dir.path().join("state"),
            stream: false,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
        };
        assert_eq!(settings_mode(&config, &cwd), None);
        std::fs::write(
            global.join("settings.json"),
            r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
        )
        .unwrap();
        assert_eq!(settings_mode(&config, &cwd).as_deref(), Some(BYPASS));
        std::fs::write(
            cwd.join(".claude/settings.json"),
            r#"{"permissions":{"defaultMode":"acceptEdits"}}"#,
        )
        .unwrap();
        assert_eq!(settings_mode(&config, &cwd).as_deref(), Some("acceptEdits"));
    }

    #[test]
    fn the_delegated_settings_forbid_bypass_and_keep_the_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("claude-settings.json");
        let delegated = dir.path().join("claude-settings-delegated.json");
        std::fs::write(
            &main,
            r#"{"hooks":{"PermissionRequest":[]},"env":{"A":"1"}}"#,
        )
        .unwrap();
        write_settings(&main, &delegated).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&delegated).unwrap()).unwrap();
        assert_eq!(
            written,
            json!({
                "hooks": { "PermissionRequest": [] },
                "env": { "A": "1" },
                "permissions": { "disableBypassPermissionsMode": "disable" },
            })
        );
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&delegated).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    fn worker_with_args(root: &Path, claude_args: &[&str]) -> std::sync::Arc<Worker> {
        let config = Config {
            claude_bin: root.join("claude"),
            claude_args: strings(claude_args),
            config_dir: root.join("claude-config"),
            config_dir_env: None,
            state_dir: root.join("state"),
            stream: true,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
        };
        Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config)
    }

    fn conversation(w: &Worker, id: &str) {
        w.world()
            .sessions
            .insert(id.into(), crate::cli::sess::Sess::new(id, "/w"));
    }

    fn open_card(w: &Worker, id: &str) {
        w.with(id, |s| {
            s.asks.push((
                "q1".into(),
                crate::cli::sess::Pending {
                    request: Value::Null,
                    tx: None,
                },
            ))
        });
    }

    fn turn(parent: Option<&str>) -> Value {
        let mut payload = json!({
            "session_id": "c1",
            "turn_id": "t1",
            "harness": "claude-code",
            "message": { "role": "user", "content": [{ "type": "text", "text": "approve it" }] },
            "user_entry_id": "e1",
        });
        if let Some(parent) = parent {
            payload["parent_session_id"] = json!(parent);
        }
        payload
    }

    // Prevents: an agent's sub-agent launched with the person's bypass
    // flags or settings file.
    // `Worker::new` starts tasks on the runtime.
    #[tokio::test]
    async fn a_delegated_conversation_launches_on_its_own_settings_without_bypass() {
        let root = tempfile::tempdir().unwrap();
        let w = worker_with_args(
            root.path(),
            &[
                "--dangerously-skip-permissions",
                "--permission-mode",
                "bypassPermissions",
                "--verbose",
            ],
        );
        conversation(&w, "c1");
        let target = w.config.clone();
        let person = w.permission_flags("c1", &target, Path::new("/w"));
        assert_eq!(person[1], w.config.settings_file().to_string_lossy());
        assert!(person.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(true));
        let delegated = w.permission_flags("c1", &target, Path::new("/w"));
        assert_eq!(
            delegated,
            vec![
                "--settings".to_string(),
                w.config
                    .delegated_settings_file()
                    .to_string_lossy()
                    .into_owned(),
                "--verbose".into(),
                "--permission-mode".into(),
                "default".into(),
            ]
        );
    }

    // Prevents: a later turn (a person's send, a notification) dropping the
    // delegation, or a second mark saving the state again.
    #[tokio::test]
    async fn a_conversation_stays_delegated() {
        let root = tempfile::tempdir().unwrap();
        let w = worker_with_args(root.path(), &[]);
        conversation(&w, "c1");
        assert_eq!(w.delegated_turn("c1", &turn(None)), Ok(false));
        assert_eq!(w.with("c1", |s| s.delegated), Some(false));
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(true));
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(false));
        assert_eq!(w.delegated_turn("c1", &turn(None)), Ok(false));
        assert_eq!(w.with("c1", |s| s.delegated), Some(true));
        let saved: crate::cli::sess::SavedSession = serde_json::from_value(json!({
            "session_id": "c1", "cwd": "/w", "delegated": true,
        }))
        .unwrap();
        assert!(saved.delegated);
        let old: crate::cli::sess::SavedSession =
            serde_json::from_value(json!({ "session_id": "c1", "cwd": "/w" })).unwrap();
        assert!(!old.delegated);
    }

    // Prevents: an agent taking over a conversation Claude Code already
    // runs with the person's own flags.
    #[tokio::test]
    async fn a_conversation_the_person_started_refuses_a_delegated_turn() {
        let root = tempfile::tempdir().unwrap();
        let w = worker_with_args(root.path(), &[]);
        crate::cli::worker::tests_support::record_calls(&w);
        conversation(&w, "c1");
        w.with("c1", |s| s.started = true);
        assert!(w.delegated_turn("c1", &turn(Some("s_parent"))).is_err());
        assert_eq!(
            w.on_turn(turn(Some("s_parent"))).await,
            json!({ "accepted": false })
        );
        assert_eq!(w.with("c1", |s| s.delegated), Some(false));
        assert!(w.with("c1", |s| s.turn.is_none()).unwrap());
    }

    // Prevents: an agent's message answering its sub-agent's permission
    // card (`Plan::Answer`): only the person answers it.
    #[tokio::test]
    async fn an_open_card_refuses_a_turn_of_a_delegated_conversation() {
        let root = tempfile::tempdir().unwrap();
        let w = worker_with_args(root.path(), &[]);
        crate::cli::worker::tests_support::record_calls(&w);
        conversation(&w, "c1");
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(true));
        open_card(&w, "c1");
        for payload in [turn(Some("s_parent")), turn(None)] {
            assert_eq!(w.on_turn(payload).await, json!({ "accepted": false }));
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let calls = crate::cli::worker::tests_support::calls(&w);
        assert!(
            !calls.iter().any(|(f, _)| f.starts_with("harness::ask")),
            "{calls:?}"
        );
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
        assert!(w.with("c1", |s| s.turn.is_none()).unwrap());
    }

    #[test]
    fn the_rules_screen_never_shows_bypass_for_a_delegated_conversation() {
        assert_eq!(shown_mode(true, BYPASS.into()), "default");
        assert_eq!(shown_mode(false, BYPASS.into()), BYPASS);
        assert_eq!(shown_mode(true, "auto".into()), "auto");
    }
}
