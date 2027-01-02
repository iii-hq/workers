//! A conversation an iii agent started as its sub-agent (`harness::spawn
//! { harness: "claude-code" }`, chat-harnesses H32). The harness marks each
//! of its turns with `parent_session_id`; the conversation stays delegated
//! from its first turn on (`Sess::delegated`, saved). It never runs with
//! more permission than the person's own conversations:
//!
//! - Claude Code never starts it in `bypassPermissions`: the flags that skip
//!   permission questions are dropped from `harness.claude_args`, the Chat's
//!   skip setting never adds one (`skip.rs`, whatever the turn says), a
//!   `bypassPermissions` mode (in those arguments or a settings file's
//!   `defaultMode`) becomes `default`, and its settings file sets
//!   `permissions.disableBypassPermissionsMode`, so it cannot switch there
//!   later either.
//! - Its permission questions are Chat cards (hooks or terminal cards), as
//!   in the person's own conversations, and only the person answers them:
//!   a turn is never typed as the answer to an open card, and a turn for a
//!   conversation Claude Code already runs undelegated is refused. The turn
//!   that asked keeps running while its card waits (`cards.rs`), so the
//!   agent hears of its sub-agent only once Claude Code ends its work, and
//!   the agent's messages wait in the harness's queue meanwhile.
//! - What is typed into its terminal is a message: never one that starts
//!   with a character Claude Code reads as a command (`!` runs a shell
//!   command with no permission question), nor a control character, which
//!   the terminal reads as a key ([`typed_refusal`]).
//! - It starts in the folder the harness checked, links resolved: one that
//!   changed since (a link on the way) is refused ([`folder_refusal`]).

use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use crate::cli::config::Config;
use crate::cli::pane::seen;
use crate::cli::worker::Worker;

/// The flags that run Claude Code without permission questions, or let it
/// switch to that mode.
const SKIP_FLAGS: [&str; 2] = [
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
];
const MODE_FLAG: &str = "--permission-mode";
const BYPASS: &str = "bypassPermissions";
/// The flags that choose the settings Claude Code reads: a delegated
/// conversation reads its own file, and the sources it reads by default.
const SETTINGS_FLAGS: [&str; 2] = ["--settings", "--setting-sources"];

/// The characters Claude Code 2.1.346 reads, at the start of what is typed
/// or pasted into its prompt, as something other than a message: `!` (shell
/// mode: the command runs with no permission question), `/` (a command or
/// skill), `&` (a task sent to the background or the cloud) and `#` (a
/// memory entry, before 2.0.70).
pub const COMMAND_PREFIXES: [char; 4] = ['!', '/', '&', '#'];

/// Why `text` cannot be typed into a delegated conversation's terminal, if
/// it cannot: it starts with a command character, once what is not typed is
/// gone ([`seen`]), or holds a control character (an Escape ends the
/// paste early; what follows is typed as keys). Newlines and tabs are text.
pub fn typed_refusal(text: &str) -> Option<String> {
    refusal_of(text, "A sub-agent's message")
}

/// [`typed_refusal`], of `what` it calls the message.
pub(crate) fn refusal_of(text: &str, what: &str) -> Option<String> {
    if let Some(prefix) = seen(text)
        .trim_start()
        .chars()
        .next()
        .filter(|c| COMMAND_PREFIXES.contains(c))
    {
        return Some(format!(
            "{what} cannot start with {prefix:?}: Claude Code reads it as a command, not as a message."
        ));
    }
    text.chars()
        .find(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
        .map(|c| {
            format!(
                "{what} cannot hold the control character U+{:04X}: the terminal reads it as a key.",
                c as u32
            )
        })
}

/// The text of a turn's message, as [`Worker::prompt_for`] types it before
/// any attachment: a string `content`, or its text blocks one per line.
pub fn message_words(message: &Value) -> String {
    let content = match message {
        Value::String(text) => return text.clone(),
        other => &other["content"],
    };
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Why a delegated conversation cannot start in `cwd`: the harness passes
/// the folder it checked with its links resolved, so one that no longer
/// resolves to itself moved (a link put on the way since), or is gone.
pub fn folder_refusal(cwd: &Path) -> Option<String> {
    match std::fs::canonicalize(cwd) {
        Ok(real) if real == cwd && real.is_dir() => None,
        Ok(real) => Some(format!(
            "The sub-agent's folder {} now leads to {}: it changed after the harness checked it, so Claude Code did not start there.",
            cwd.display(),
            real.display()
        )),
        Err(error) => Some(format!(
            "The sub-agent's folder {} cannot be opened ({error}), so Claude Code did not start there.",
            cwd.display()
        )),
    }
}

/// Whether a turn's payload comes from an agent's sub-agent spawn.
pub fn is_delegated_turn(payload: &Value) -> bool {
    payload["parent_session_id"]
        .as_str()
        .is_some_and(|p| !p.trim().is_empty())
}

/// `harness.claude_args` for a delegated conversation: without the flags
/// that skip permission questions or choose other settings, and with
/// `--permission-mode default` in place of `bypassPermissions`. `settings_mode` is the `defaultMode` of the
/// settings files Claude Code reads for it, which the arguments override.
pub fn args(claude_args: &[String], settings_mode: Option<&str>) -> Vec<String> {
    let (mut out, mode) = without_mode(claude_args);
    match (mode.as_deref(), settings_mode) {
        (Some(BYPASS), _) | (None, Some(BYPASS)) => {
            out.extend([MODE_FLAG.to_string(), "default".to_string()]);
        }
        (Some(mode), _) => out.extend([MODE_FLAG.to_string(), mode.to_string()]),
        (None, _) => {}
    }
    out
}

/// `harness.claude_args` for a conversation with limits (`limited.rs`): as
/// [`args`], in the mode `default` whatever they, or a settings file, say.
pub fn limited_args(claude_args: &[String]) -> Vec<String> {
    let (mut out, _) = without_mode(claude_args);
    out.extend([MODE_FLAG.to_string(), "default".to_string()]);
    out
}

/// Flags that grant additional permissions: tools and folders that are allowed,
/// an agent whose file or text brings a permission mode of its own, a plugin whose
/// hooks may allow.
const LOOSENING: [&str; 6] = [
    "--allowedTools",
    "--allowed-tools",
    "--add-dir",
    "--agent",
    "--agents",
    "--plugin-dir",
];

/// `harness.claude_args` for a conversation that goes by the chat's permission
/// mode (`handed_over.rs`): as [`limited_args`], without [`LOOSENING`]. What only
/// takes tools away (`--disallowedTools`, `--tools`) stays.
pub fn asking_args(claude_args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    // The values behind one of them, up to the next flag.
    let mut its = false;
    for arg in limited_args(claude_args) {
        if !arg.starts_with('-') {
            if !its {
                out.push(arg);
            }
            continue;
        }
        let (flag, value) = arg.split_once('=').unwrap_or((&arg, ""));
        let loosens = LOOSENING.contains(&flag);
        its = loosens && value.is_empty();
        if !loosens {
            out.push(arg);
        }
    }
    out
}

/// `claude_args` without the flags that skip permission questions or choose
/// other settings, and the permission mode they name.
fn without_mode(claude_args: &[String]) -> (Vec<String>, Option<String>) {
    let mut out = Vec::new();
    let mut mode = None;
    let mut it = claude_args.iter();
    while let Some(arg) = it.next() {
        if SKIP_FLAGS.contains(&arg.as_str()) {
            continue;
        }
        // Its own settings file only, read from the default sources.
        if SETTINGS_FLAGS.contains(&arg.as_str()) {
            it.next();
            continue;
        }
        if SETTINGS_FLAGS
            .iter()
            .any(|flag| arg.strip_prefix(flag).is_some_and(|v| v.starts_with('=')))
        {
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
    (out, mode)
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

/// The settings of a delegated conversation: the harness's own
/// (`hooks::settings`), plus `permissions.disableBypassPermissionsMode`.
pub fn restrict(settings: &mut Value) {
    settings["permissions"]["disableBypassPermissionsMode"] = json!("disable");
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
    /// Code starts with, on `target` in `cwd`; with `skip` (the turn asks
    /// for it, `skip.rs`), `--dangerously-skip-permissions` after them,
    /// unless `claude_args` hold it already. A delegated conversation never
    /// gets it (D5), nor does one with limits, or one that was handed over.
    pub fn permission_flags(
        &self,
        id: &str,
        target: &Config,
        cwd: &Path,
        skip: bool,
    ) -> Vec<String> {
        let settings = self.config.conversation_settings_file(id);
        let settings = [
            "--settings".to_string(),
            settings.to_string_lossy().into_owned(),
        ];
        let (delegated, limited, follows) = self
            .with(id, |s| (s.delegated, s.limited, s.follows.is_some()))
            .unwrap_or_default();
        if follows {
            let args = asking_args(&self.config.claude_args);
            return settings.into_iter().chain(args).collect();
        }
        if limited {
            let args = limited_args(&self.config.claude_args);
            return settings.into_iter().chain(args).collect();
        }
        if !delegated {
            let mut flags: Vec<String> = settings
                .into_iter()
                .chain(self.config.claude_args.iter().cloned())
                .collect();
            if skip && !crate::cli::skip::in_args(&self.config.claude_args) {
                flags.push(crate::cli::skip::FLAG.to_string());
            }
            return flags;
        }
        let mode = settings_mode(target, cwd);
        settings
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
            engine_url: None,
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
        let mut settings = json!({ "hooks": { "PermissionRequest": [] }, "env": { "A": "1" } });
        restrict(&mut settings);
        assert_eq!(
            settings,
            json!({
                "hooks": { "PermissionRequest": [] },
                "env": { "A": "1" },
                "permissions": { "disableBypassPermissionsMode": "disable" },
            })
        );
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
            engine_url: None,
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
        let person = w.permission_flags("c1", &target, Path::new("/w"), false);
        let settings = w.config.conversation_settings_file("c1");
        assert_eq!(person[1], settings.to_string_lossy());
        let on_file = |w: &Worker| -> Value {
            w.write_conversation_settings("c1", None, "", None).unwrap();
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap()
        };
        assert!(on_file(&w).get("permissions").is_none());
        assert!(person.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(true));
        // Whatever the turn says (D5).
        let delegated = w.permission_flags("c1", &target, Path::new("/w"), true);
        assert_eq!(
            delegated,
            vec![
                "--settings".to_string(),
                settings.to_string_lossy().into_owned(),
                "--verbose".into(),
                "--permission-mode".into(),
                "default".into(),
            ]
        );
        // Its own conversation's ids, not the agent's that asked for it.
        let written = on_file(&w);
        assert_eq!(
            written["permissions"]["disableBypassPermissionsMode"],
            "disable"
        );
        assert_eq!(written["env"]["III_SESSION_ID"], "c1");
    }

    // Prevents: the Chat's skip setting not reaching Claude Code, the flag
    // twice when `harness.claude_args` hold it, or a claude_args flag lost
    // when the setting is off (D6).
    #[tokio::test]
    async fn the_skip_flag_follows_the_settings_file_and_claude_args_once() {
        let root = tempfile::tempdir().unwrap();
        let settings = |w: &Worker| {
            let file = w.config.conversation_settings_file("c1");
            file.to_string_lossy().into_owned()
        };
        let w = worker_with_args(root.path(), &["--verbose"]);
        conversation(&w, "c1");
        let target = w.config.clone();
        assert_eq!(
            w.permission_flags("c1", &target, Path::new("/w"), true),
            strings(&[
                "--settings",
                &settings(&w),
                "--verbose",
                "--dangerously-skip-permissions"
            ])
        );
        assert_eq!(
            w.permission_flags("c1", &target, Path::new("/w"), false),
            strings(&["--settings", &settings(&w), "--verbose"])
        );
        let w = worker_with_args(
            root.path(),
            &["--dangerously-skip-permissions", "--verbose"],
        );
        conversation(&w, "c1");
        for skip in [true, false] {
            assert_eq!(
                w.permission_flags("c1", &target, Path::new("/w"), skip),
                strings(&[
                    "--settings",
                    &settings(&w),
                    "--dangerously-skip-permissions",
                    "--verbose"
                ])
            );
        }
        // An agent's sub-agent: never, from the turn or from claude_args.
        assert_eq!(w.delegated_turn("c1", &turn(Some("s_parent"))), Ok(true));
        let delegated = w.permission_flags("c1", &target, Path::new("/w"), true);
        assert!(
            !delegated.iter().any(|a| a.contains("dangerously")),
            "{delegated:?}"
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

    // Prevents: a person's own `--settings` or `--setting-sources` in
    // `harness.claude_args` replacing the delegated settings (and their
    // `disableBypassPermissionsMode`) or the sources they read.
    #[test]
    fn the_persons_settings_flags_never_reach_a_delegated_conversation() {
        let given = strings(&[
            "--settings",
            "/home/me/bypass.json",
            "--verbose",
            "--setting-sources",
            "user",
            "--settings=/home/me/other.json",
            "--setting-sources=project,local",
            "--settingsx",
        ]);
        assert_eq!(args(&given, None), strings(&["--verbose", "--settingsx"]));
    }

    // Prevents: an agent's task read by Claude Code as a shell command run
    // with no permission question (`!`), a slash command, a background task
    // or a memory entry, or as keys (an Escape ends the paste early).
    #[test]
    fn a_message_claude_code_would_read_as_a_command_is_refused() {
        for text in [
            "!touch pwned",
            "  /login",
            "\n& deploy",
            "# remember",
            "\u{200b}!touch pwned",
            " \u{2060}\u{202a}/login",
            "fix\u{1b}[201~\r!touch pwned\r",
            "fix\u{7f}",
            "fix\u{9b}",
        ] {
            assert!(typed_refusal(text).is_some(), "{text:?}");
        }
        for text in ["Run `!ls` & then /usr/bin/env;\n\t# done", "plain", ""] {
            assert_eq!(typed_refusal(text), None, "{text:?}");
        }
        let blocks = json!({ "role": "user", "content": [
            { "type": "text", "text": "" }, { "type": "text", "text": "!ls" },
            { "type": "image", "data": "x" }, { "type": "text", "text": "then" },
        ] });
        assert_eq!(message_words(&blocks), "!ls\nthen");
        assert_eq!(message_words(&json!("hi")), "hi");
        assert_eq!(message_words(&json!({ "content": "yo" })), "yo");
    }

    // Prevents: a sub-agent started in a folder a link moved after the
    // harness checked it.
    #[test]
    fn a_folder_that_changed_since_the_check_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&work, base.join("link")).unwrap();
        assert_eq!(folder_refusal(&work), None);
        assert!(folder_refusal(&base.join("link")).is_some());
        assert!(folder_refusal(&base.join("work/../work")).is_some());
        assert!(folder_refusal(&base.join("gone")).is_some());
    }

    // Prevents: a refused delegated turn clearing the conversation's
    // failure or switching its account before it is refused.
    #[tokio::test]
    async fn a_refused_delegated_turn_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let w = worker_with_args(root.path(), &[]);
        crate::cli::worker::tests_support::record_calls(&w);
        conversation(&w, "c1");
        let mine = crate::cli::accounts::SessAccount {
            id: "mine".into(),
            source: "chat".into(),
        };
        let failure = crate::cli::accounts::Failure::Api {
            message: "overloaded".into(),
        };
        w.with("c1", |s| {
            s.started = true;
            s.account = Some(mine.clone());
            s.failure = Some(failure.clone());
        });
        let mut payload = turn(Some("s_parent"));
        payload["account"] = json!({ "id": "other", "source": "chat" });
        assert_eq!(w.on_turn(payload).await, json!({ "accepted": false }));
        assert_eq!(w.with("c1", |s| s.account.clone()), Some(Some(mine)));
        assert_eq!(w.with("c1", |s| s.failure.clone()), Some(Some(failure)));
        // A message Claude Code would read as a command: refused as early.
        let w = worker_with_args(root.path(), &[]);
        conversation(&w, "c2");
        let mut payload = turn(Some("s_parent"));
        payload["session_id"] = json!("c2");
        payload["message"] = json!("!touch pwned");
        payload["account"] = json!({ "id": "other", "source": "chat" });
        assert_eq!(w.on_turn(payload).await, json!({ "accepted": false }));
        assert_eq!(w.with("c2", |s| s.account.clone()), Some(None));
        assert!(w.with("c2", |s| s.turn.is_none()).unwrap());
    }

    /// A worker whose `claude` is a fake: `--bg` starts one background
    /// session (its arguments and folder kept in `out/starts`), `agents`
    /// lists it, and `attach` shows the prompt and keeps every byte typed
    /// into it (`out/typed`).
    fn fake_claude_worker(root: &Path, claude_args: &[&str]) -> std::sync::Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let script = format!(
            r#"PATH=/usr/bin:/bin
OUT='{}'
case "$1" in
  --bg) printf '%s\n' "$*" >> "$OUT/starts"; pwd >> "$OUT/starts"; echo 'backgrounded · fake1234' ;;
  agents) echo '[{{"id":"fake1234","pid":7,"kind":"background","sessionId":"0b1c2d3e-0000-4000-8000-000000000000","status":"idle"}}]' ;;
  attach) stty raw -echo 2>/dev/null; printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'; exec cat > "$OUT/typed" ;;
esac
"#,
            out.display()
        );
        std::fs::write(root.join("claude.sh"), script).unwrap();
        // Written once, and only reads the script (bg.rs's fake).
        let bin = root.join("claude");
        std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = worker_with_args(root, claude_args);
        crate::cli::worker::tests_support::record_calls(&w);
        w
    }

    fn delegated(turn_id: &str, cwd: &Path, text: &str) -> Value {
        json!({
            "session_id": "c1", "turn_id": turn_id, "harness": "claude-code",
            "cwd": cwd.to_string_lossy(), "parent_session_id": "s_parent",
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            "user_entry_id": format!("e_{turn_id}"),
        })
    }

    fn read(path: &Path) -> String {
        std::fs::read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }

    async fn eventually(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    fn failed_reason(w: &Worker, turn_id: &str) -> Option<String> {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .find(|(f, p)| {
                f == "harness::turn::report" && p["turn_id"] == turn_id && p["status"] == "failed"
            })
            .map(|(_, p)| p["reason"].as_str().unwrap_or_default().to_string())
    }

    // Prevents: an agent's sub-agent started by the real launch path with
    // the person's bypass flags or settings, or its task typed as anything
    // but a pasted message; and a message from a retry that would run as a
    // shell command typed all the same.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_delegated_task_reaches_claude_code_as_a_message_on_its_own_settings() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let w = fake_claude_worker(
            &root,
            &[
                "--dangerously-skip-permissions",
                "--settings",
                "/home/me/bypass.json",
                "--setting-sources=user",
                "--verbose",
            ],
        );
        let (starts, typed) = (root.join("out/starts"), root.join("out/typed"));
        assert_eq!(
            w.on_turn(delegated("t1", &cwd, "Fix the flaky test."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the task is typed", || read(&typed).contains("\r")).await;
        assert_eq!(read(&typed), "\u{1b}[200~Fix the flaky test.\u{1b}[201~\r");
        let started = read(&starts);
        let lines: Vec<&str> = started.lines().collect();
        assert_eq!(lines.len(), 2, "{started}");
        let settings = w.config.conversation_settings_file("c1");
        assert_eq!(
            lines[0],
            format!("--bg --settings {} --verbose", settings.to_string_lossy())
        );
        assert_eq!(lines[1], cwd.to_string_lossy());

        // Refused before anything is typed or started again.
        assert_eq!(
            w.on_turn(delegated("t2", &cwd, "!touch pwned")).await,
            json!({ "accepted": false })
        );
        // A message saved before this check, handed over by a retry: the
        // backstop at the terminal fails the turn instead of typing it.
        w.with("c1", |s| s.unsent = Some(json!("!touch pwned")));
        let mut retry = delegated("t3", &cwd, "");
        retry["retry"] = json!(true);
        retry.as_object_mut().unwrap().remove("message");
        assert_eq!(w.on_turn(retry).await, json!({ "accepted": true }));
        eventually("the retry fails", || failed_reason(&w, "t3").is_some()).await;
        assert!(
            failed_reason(&w, "t3")
                .unwrap()
                .contains("cannot start with '!'"),
            "{:?}",
            failed_reason(&w, "t3")
        );
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(read(&typed), "\u{1b}[200~Fix the flaky test.\u{1b}[201~\r");
        assert_eq!(read(&starts).lines().count(), 2);
    }

    // Prevents: a message to a continued conversation typed over its last
    // screen, which Claude Code draws, prompt included, before it reads its
    // input: the text only echoed, its Enter sent nothing, and the turn ran
    // for ever.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_waits_until_claude_code_reads_its_input() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let w = fake_claude_worker(&root, &[]);
        // Its last screen first; what is typed until the input is on is lost.
        let script = std::fs::read_to_string(root.join("claude.sh")).unwrap();
        let late = script.replace(
            r"attach) stty raw -echo 2>/dev/null; printf '\033[?2004h",
            r#"attach) stty raw -echo 2>/dev/null; printf '\342\235\257 \r\n? for shortcuts\r\n'
    exec 3<&0; cat <&3 > "$OUT/lost" & sleep 0.5; kill $!; printf '\033[2J\033[H\033[?2004h"#,
        );
        assert_ne!(late, script);
        std::fs::write(root.join("claude.sh"), late).unwrap();
        let (typed, lost) = (root.join("out/typed"), root.join("out/lost"));
        assert_eq!(
            w.on_turn(delegated("t1", &cwd, "Fix the flaky test."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the task is typed", || {
            read(&typed).contains("\r") || read(&lost).contains("\r")
        })
        .await;
        assert_eq!(read(&lost), "");
        assert_eq!(read(&typed), "\u{1b}[200~Fix the flaky test.\u{1b}[201~\r");
    }

    // Prevents: a sub-agent started in a folder a link moved after the
    // harness checked it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_delegated_conversation_never_starts_in_a_moved_folder() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("work")).unwrap();
        let w = fake_claude_worker(&root, &[]);
        assert_eq!(
            w.on_turn(delegated("t1", &root.join("work"), "Fix it."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the turn fails", || failed_reason(&w, "t1").is_some()).await;
        assert!(
            failed_reason(&w, "t1")
                .unwrap()
                .contains("changed after the harness checked it"),
            "{:?}",
            failed_reason(&w, "t1")
        );
        assert_eq!(read(&root.join("out/starts")), "");
        assert_eq!(read(&root.join("out/typed")), "");
    }
}
