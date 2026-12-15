//! Claude Code without permission questions (claude-code-skip-permissions,
//! contract §4): a conversation whose turn says `skip_permissions.on: true`
//! runs its Claude Code with `--dangerously-skip-permissions`.
//!
//! - The harness resolves the setting for every `claude-code` turn (the
//!   conversation's project, else the global Chat setting) and names it in
//!   the turn: `skip_permissions {on, source}`. A turn without the key comes
//!   from a harness older than the setting: the flag is not added then.
//! - The flag goes after `--settings <file>` and `harness.claude_args`, once:
//!   `claude_args` that hold it keep it, whatever the turn says (D6). An
//!   agent's sub-agent never gets it (`delegated.rs`, D5).
//! - Claude Code takes the flag only when it starts. The session remembers
//!   what it started with ([`crate::cli::sess::Launch::skip_permissions`]);
//!   a turn that types into Claude Code and wants the other value restarts
//!   it at a moment it is idle, under the same Claude session id, as a move
//!   to another account's folder does (`ensure_claude`, D4).
//! - Claude Code 2.1.347 refuses `claude --bg --dangerously-skip-permissions`
//!   ("--bg with bypassPermissions requires accepting the disclaimer first")
//!   until its one-time Bypass Permissions warning was accepted in a
//!   terminal, which it records as `skipDangerousModePermissionPrompt: true`
//!   in the `settings.json` of its folder (user settings). The key counts
//!   there and in a project's `.claude/settings.local.json`, never in a
//!   `--settings` file (it does for an interactive `claude`, not for `--bg`)
//!   nor in a project's shared `.claude/settings.json`. The person consented
//!   in the Chat, so the worker writes that key into the folder Claude Code
//!   runs in before it starts it there with the flag ([`accept_warning`],
//!   D7). Should the warning show in a session's terminal all the same, the
//!   launch chooses "Yes, I accept" there ([`bypass_warning`]).
//! - Where Claude Code would not run without questions, the turn fails with
//!   `harness.skip_permissions_refused` before anything of the running
//!   session stops ([`refusal`]): as root (Claude Code exits: "cannot be used
//!   with root/sudo privileges"), or under a settings file with
//!   `permissions.disableBypassPermissionsMode: "disable"`, with which
//!   Claude Code ignores the flag and keeps asking. What Claude Code prints
//!   when it refuses the flag fails the turn the same way ([`refused_text`]).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::cli::config::Config;
use crate::cli::sess::Launch;

/// The flag, exactly as a terminal takes it.
pub const FLAG: &str = "--dangerously-skip-permissions";
/// The turn's failure code when Claude Code cannot run without questions.
pub const REFUSED_CODE: &str = "harness.skip_permissions_refused";
/// The settings key Claude Code writes when the person accepts its Bypass
/// Permissions warning.
pub const ACCEPTED_KEY: &str = "skipDangerousModePermissionPrompt";

/// What a turn asks: `Some(on)` from a harness that resolves the setting
/// (any value but `{on: true}` is off), `None` from an older one.
pub fn from_turn(payload: &Value) -> Option<bool> {
    match payload.get("skip_permissions") {
        None | Some(Value::Null) => None,
        Some(setting) => Some(setting.get("on").and_then(Value::as_bool) == Some(true)),
    }
}

/// Where the turn's setting comes from (`project`, `global`), for logs.
pub fn source(payload: &Value) -> Option<&str> {
    payload["skip_permissions"]["source"].as_str()
}

/// Whether `harness.claude_args` hold the flag already.
pub fn in_args(claude_args: &[String]) -> bool {
    claude_args.iter().any(|a| a == FLAG)
}

/// Whether the flags a session starts with hold the flag.
pub fn in_flags(flags: &[String]) -> bool {
    flags.iter().any(|a| a == FLAG)
}

/// Whether a conversation's Claude Code runs without permission questions,
/// as its last start made it (`launch`); one started before the setting ran
/// with what `harness.claude_args` gave it. An agent's sub-agent never does.
pub fn launched(launch: Option<&Launch>, delegated: bool, claude_args: &[String]) -> bool {
    !delegated
        && launch
            .and_then(|l| l.skip_permissions)
            .unwrap_or_else(|| in_args(claude_args))
}

/// Whether a start for a turn that asks `on` runs Claude Code without
/// permission questions.
pub fn wanted(on: bool, delegated: bool, claude_args: &[String]) -> bool {
    !delegated && (on || in_args(claude_args))
}

/// Whether the session fits what the turn asks: a turn of an older harness
/// (`None`) asks nothing.
pub fn fits(
    want: Option<bool>,
    launch: Option<&Launch>,
    delegated: bool,
    claude_args: &[String],
) -> bool {
    want.is_none_or(|on| {
        launch.is_none()
            || wanted(on, delegated, claude_args) == launched(launch, delegated, claude_args)
    })
}

/// The managed settings files Claude Code reads on this system: the
/// organization's policy, which no other file overrides.
fn managed_files() -> Vec<PathBuf> {
    let base = Path::new(if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    });
    let mut files = vec![base.join("managed-settings.json")];
    if let Ok(entries) = std::fs::read_dir(base.join("managed-settings.d")) {
        let mut more: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        more.sort();
        files.extend(more);
    }
    files
}

/// Whether Claude Code would run as root: it refuses the flag then, unless
/// told it runs in a sandbox (`IS_SANDBOX=1`, which `clean_env` passes on).
fn runs_as_root() -> bool {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    uid == 0 && std::env::var("IS_SANDBOX").as_deref() != Ok("1")
}

/// What the person can do about a refusal.
const WHAT_TO_DO: &str =
    "Turn off Skip permission prompts, or set this project's permission prompts to Ask.";

/// Why Claude Code would not run without permission questions for a
/// conversation in `cwd` on the Claude Code folder of `config`, if it would
/// not: the turn fails with it ([`REFUSED_CODE`]) before anything starts.
pub fn refusal(config: &Config, cwd: &Path) -> Option<String> {
    refusal_with(config, cwd, runs_as_root(), &managed_files())
}

fn refusal_with(config: &Config, cwd: &Path, root: bool, managed: &[PathBuf]) -> Option<String> {
    if root {
        return Some(format!(
            "Claude Code refuses {FLAG} when it runs as root, and this worker runs Claude Code as root. {WHAT_TO_DO}"
        ));
    }
    let files = managed.iter().cloned().chain([
        config.config_dir.join("settings.json"),
        cwd.join(".claude/settings.json"),
        cwd.join(".claude/settings.local.json"),
    ]);
    for file in files {
        let Some(settings) = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            continue;
        };
        if settings["permissions"]["disableBypassPermissionsMode"] == "disable" {
            return Some(format!(
                "Claude Code's settings turn bypass mode off ({} sets permissions.disableBypassPermissionsMode), so it would ignore {FLAG} and keep asking. Remove that setting, or: {WHAT_TO_DO}",
                file.display()
            ));
        }
    }
    None
}

/// Whether what `claude --bg` printed, or the last lines a session's
/// terminal showed as it closed ([`last_lines`]), is Claude Code refusing
/// the flag: "--dangerously-skip-permissions cannot be used with root/sudo
/// privileges", "--bg with bypassPermissions requires accepting the
/// disclaimer first", or its Bypass Permissions warning, left unanswered.
pub fn refused_text(text: &str) -> bool {
    static REFUSED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(dangerously-skip-permissions|bypass ?permissions)[^\n]*(cannot be used|requires accepting|is disabled|not allowed)",
        )
        .unwrap()
    });
    REFUSED.is_match(text) || bypass_warning(text).is_some()
}

/// The last lines a terminal shows, where Claude Code prints why it left:
/// what is above (a conversation that quotes such words) says nothing.
pub fn last_lines(screen: &str) -> String {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(16)..].join("\n")
}

/// The reason a turn fails with when Claude Code refused the flag, from
/// what it printed.
pub fn refused_reason(printed: &str) -> String {
    let said = printed
        .lines()
        .map(str::trim)
        .find(|l| refused_text(l))
        .unwrap_or(printed.trim());
    let said: String = said.chars().take(300).collect();
    format!("Claude Code did not start without permission prompts: {said} {WHAT_TO_DO}")
}

/// Records in the Claude Code folder `config_dir` that the person accepted
/// the Bypass Permissions warning, as Claude Code itself records it when
/// they accept it in a terminal: `skipDangerousModePermissionPrompt: true`
/// in its `settings.json`, written through a link to its target (tmux
/// shares that file with `~/.claude`). Only that key changes; the rest of
/// the file stays as it was, byte for byte while the key is new. A file
/// someone else changed while the worker wrote it is read again. Answers
/// whether it wrote.
pub fn accept_warning(config_dir: &Path) -> Result<bool, String> {
    use crate::cli::rules::{SETTINGS_TRIES, holds, replace_file, settings_target};
    let path = &settings_target(&config_dir.join("settings.json"));
    for _ in 0..SETTINGS_TRIES {
        let before = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{} could not be read ({e})", path.display())),
        };
        let Some(after) =
            with_accepted(before.as_deref()).map_err(|e| format!("{} {e}", path.display()))?
        else {
            return Ok(false);
        };
        match replace_file(path, &after, || holds(path, before.as_deref())) {
            Ok(true) => return Ok(true),
            Ok(false) => continue,
            Err(e) => return Err(format!("{} could not be written ({e})", path.display())),
        }
    }
    Err(format!(
        "{} kept changing while it was written",
        path.display()
    ))
}

/// A settings file's bytes (`None`: no file) with [`ACCEPTED_KEY`] true;
/// `Ok(None)` when it holds that already. A new key goes in as the first
/// line of the object, every other byte as it was; a key with another value
/// is set, the file written again (keys sorted).
fn with_accepted(settings: Option<&[u8]>) -> Result<Option<Vec<u8>>, String> {
    let fresh = || format!("{{\n  \"{ACCEPTED_KEY}\": true\n}}\n").into_bytes();
    let Some(bytes) = settings else {
        return Ok(Some(fresh()));
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "is not UTF-8".to_string())?;
    if text.trim().is_empty() {
        return Ok(Some(fresh()));
    }
    let parsed: Value = serde_json::from_str(text).map_err(|e| format!("is not JSON ({e})"))?;
    let Some(object) = parsed.as_object() else {
        return Err("is not a JSON object".into());
    };
    let mut expected = parsed.clone();
    expected[ACCEPTED_KEY] = json!(true);
    let rewritten = || {
        crate::cli::rules::json_file(&expected)
            .map(Some)
            .map_err(|e| e.to_string())
    };
    match object.get(ACCEPTED_KEY) {
        Some(Value::Bool(true)) => return Ok(None),
        Some(_) => return rewritten(),
        None if object.is_empty() => return Ok(Some(fresh())),
        None => {}
    }
    let Some(brace) = text.find('{') else {
        return rewritten();
    };
    let rest = &text[brace + 1..];
    let gap = &rest[..rest.len() - rest.trim_start().len()];
    // Indented as the file's first key when it starts on a line of its own.
    let line = if gap.contains('\n') {
        format!("{gap}\"{ACCEPTED_KEY}\": true,")
    } else {
        format!("\"{ACCEPTED_KEY}\": true,")
    };
    let out = format!("{}{line}{rest}", &text[..=brace]);
    // The same object with the key added, or the file written again.
    match serde_json::from_str::<Value>(&out) {
        Ok(check) if check == expected => Ok(Some(out.into_bytes())),
        _ => rewritten(),
    }
}

/// Claude Code's one-time Bypass Permissions warning, when it shows at the
/// bottom of the terminal ("WARNING: Claude Code running in Bypass
/// Permissions mode", then "No, exit" and "Yes, I accept"): a session
/// started with the flag shows it before it takes a message, until it was
/// accepted once (2.1.347 refuses `--bg` instead, which [`accept_warning`]
/// prevents).
pub fn bypass_warning(screen: &str) -> Option<String> {
    let dialog = crate::cli::pane::open_dialog(screen)?;
    (dialog.contains("Bypass Permissions mode") && dialog.contains("Yes, I accept"))
        .then_some(dialog)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn launch(skip: Option<bool>) -> Launch {
        Launch {
            version: crate::cli::sess::LAUNCH_VERSION,
            hooks: true,
            stream: true,
            model: None,
            effort: None,
            config_dir: None,
            skip_permissions: skip,
        }
    }

    // Prevents: an older harness's turn (no key) read as "off", which would
    // restart every conversation started with the flag; or a malformed
    // value read as "on".
    #[test]
    fn a_turn_asks_on_off_or_nothing() {
        assert_eq!(from_turn(&json!({})), None);
        assert_eq!(from_turn(&json!({ "skip_permissions": null })), None);
        assert_eq!(
            from_turn(&json!({ "skip_permissions": { "on": true, "source": "project" } })),
            Some(true)
        );
        assert_eq!(
            from_turn(&json!({ "skip_permissions": { "on": false, "source": "global" } })),
            Some(false)
        );
        for odd in [json!("on"), json!(true), json!({ "on": "true" }), json!({})] {
            assert_eq!(from_turn(&json!({ "skip_permissions": odd })), Some(false));
        }
        assert_eq!(
            source(&json!({ "skip_permissions": { "on": true, "source": "project" } })),
            Some("project")
        );
    }

    // Prevents: a restart for nothing (claude_args hold the flag, D6), a
    // missing restart, or an agent's sub-agent counted as skipping.
    #[test]
    fn the_session_fits_what_the_turn_asks() {
        let none: Vec<String> = Vec::new();
        let args = strings(&[FLAG]);
        let on = launch(Some(true));
        let off = launch(Some(false));
        let old = launch(None);
        // An older harness asks nothing.
        assert!(fits(None, Some(&off), false, &none));
        assert!(fits(None, Some(&on), false, &none));
        // Started with what the turn wants.
        assert!(fits(Some(true), Some(&on), false, &none));
        assert!(fits(Some(false), Some(&off), false, &none));
        // Not: restarted when idle.
        assert!(!fits(Some(true), Some(&off), false, &none));
        assert!(!fits(Some(false), Some(&on), false, &none));
        // A session started before the setting ran as claude_args started it.
        assert!(!fits(Some(true), Some(&old), false, &none));
        assert!(fits(Some(false), Some(&old), false, &none));
        assert!(fits(Some(true), Some(&old), false, &args));
        assert!(fits(Some(false), Some(&old), false, &args));
        // claude_args with the flag: skipping whatever the turn says.
        assert!(fits(Some(false), Some(&on), false, &args));
        assert!(launched(Some(&old), false, &args));
        assert!(launched(None, false, &args));
        // An agent's sub-agent never skips.
        assert!(fits(Some(true), Some(&off), true, &args));
        assert!(!launched(Some(&on), true, &args));
        assert!(!wanted(true, true, &args));
        // Nothing started yet: nothing to restart.
        assert!(fits(Some(true), None, false, &none));
    }

    fn config(root: &Path) -> Config {
        Config {
            claude_bin: root.join("claude"),
            claude_args: Vec::new(),
            config_dir: root.join("cfg"),
            config_dir_env: None,
            state_dir: root.join("state"),
            stream: false,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
        }
    }

    // Prevents: a turn that waits on a Claude Code that would exit (root)
    // or silently keep asking (bypass turned off by a settings file).
    #[test]
    fn a_refusal_is_known_before_anything_starts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cwd = root.join("acme-web");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(root.join("cfg")).unwrap();
        let config = config(root);
        assert_eq!(refusal_with(&config, &cwd, false, &[]), None);
        let as_root = refusal_with(&config, &cwd, true, &[]).unwrap();
        assert!(as_root.contains("root"), "{as_root}");
        // Another key, or another value, changes nothing.
        std::fs::write(
            cwd.join(".claude/settings.json"),
            r#"{"permissions":{"disableBypassPermissionsMode":"enable","defaultMode":"default"}}"#,
        )
        .unwrap();
        assert_eq!(refusal_with(&config, &cwd, false, &[]), None);
        for file in [
            cwd.join(".claude/settings.local.json"),
            root.join("cfg/settings.json"),
            root.join("managed-settings.json"),
        ] {
            std::fs::write(
                &file,
                r#"{"permissions":{"disableBypassPermissionsMode":"disable"}}"#,
            )
            .unwrap();
            let why =
                refusal_with(&config, &cwd, false, &[root.join("managed-settings.json")]).unwrap();
            assert!(why.contains(&file.display().to_string()), "{why}");
            assert!(why.contains("disableBypassPermissionsMode"), "{why}");
            std::fs::remove_file(&file).unwrap();
        }
        // A file that is no JSON says nothing.
        std::fs::write(root.join("cfg/settings.json"), "{ not json").unwrap();
        assert_eq!(refusal_with(&config, &cwd, false, &[]), None);
    }

    // Prevents: Claude Code's refusal of the flag reported as any other
    // failed start, or another failure taken for it.
    #[test]
    fn claude_codes_refusals_are_told_from_other_failures() {
        for text in [
            "--bg with bypassPermissions requires accepting the disclaimer first. Run `claude --dangerously-skip-permissions` once interactively.",
            "--dangerously-skip-permissions cannot be used with root/sudo privileges for security reasons",
            WARNING,
        ] {
            assert!(refused_text(text), "{text}");
        }
        for text in [
            "Workspace not trusted",
            "⏵⏵ bypass permissions on (shift+tab to cycle)",
            "claude agents --json failed",
            "⏺ It runs with --dangerously-skip-permissions.\n  Run it twice.",
            "WARNING: Claude Code running in Bypass Permissions mode",
        ] {
            assert!(!refused_text(text), "{text}");
        }
        // Only the bottom of a terminal says why Claude Code left.
        let screen = format!(
            "⏺ --dangerously-skip-permissions cannot be used with root, they said.\n{}",
            "line\n".repeat(20)
        );
        assert!(refused_text(&screen));
        assert!(!refused_text(&last_lines(&screen)));
        let reason = refused_reason(
            "claude --bg did not start a session (failed): --bg with bypassPermissions requires accepting the disclaimer first.\nmore",
        );
        assert!(
            reason.contains("requires accepting the disclaimer"),
            "{reason}"
        );
        assert!(!reason.contains("more"), "{reason}");
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    // Prevents: the person's settings rewritten (reordered, other keys
    // lost) to record the acceptance, or written again when it is there.
    #[test]
    fn the_acceptance_is_one_key_added_to_the_folders_settings() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        // No file: one with the key.
        assert_eq!(accept_warning(&cfg), Ok(true));
        assert_eq!(
            read(&cfg.join("settings.json")),
            "{\n  \"skipDangerousModePermissionPrompt\": true\n}\n"
        );
        assert_eq!(accept_warning(&cfg), Ok(false));
        // The person's own file: every byte kept, the key on a line of its own.
        let theirs = "{\n    \"model\": \"opus\",\n    \"permissions\": {\"allow\": [\"Bash(ls)\"]},\n    \"env\": {\"Z\": \"1\", \"A\": \"2\"}\n}\n";
        std::fs::write(cfg.join("settings.json"), theirs).unwrap();
        assert_eq!(accept_warning(&cfg), Ok(true));
        assert_eq!(
            read(&cfg.join("settings.json")),
            format!(
                "{{\n    \"skipDangerousModePermissionPrompt\": true,{}",
                &theirs[1..]
            )
        );
        assert_eq!(accept_warning(&cfg), Ok(false));
        // On one line.
        std::fs::write(cfg.join("settings.json"), r#"{"model":"opus"}"#).unwrap();
        assert_eq!(accept_warning(&cfg), Ok(true));
        assert_eq!(
            read(&cfg.join("settings.json")),
            r#"{"skipDangerousModePermissionPrompt": true,"model":"opus"}"#
        );
        // Set to false before: set to true.
        std::fs::write(
            cfg.join("settings.json"),
            r#"{"skipDangerousModePermissionPrompt": false, "b": 1, "a": 2}"#,
        )
        .unwrap();
        assert_eq!(accept_warning(&cfg), Ok(true));
        let written: Value = serde_json::from_str(&read(&cfg.join("settings.json"))).unwrap();
        assert_eq!(
            written,
            json!({ "skipDangerousModePermissionPrompt": true, "b": 1, "a": 2 })
        );
        // Not JSON, or not an object: left alone, with why.
        for odd in ["{ nope", "[1, 2]"] {
            std::fs::write(cfg.join("settings.json"), odd).unwrap();
            let error = accept_warning(&cfg).unwrap_err();
            assert!(error.contains("settings.json"), "{error}");
            assert_eq!(read(&cfg.join("settings.json")), odd);
        }
    }

    // Prevents: a link to `~/.claude/settings.json` (tmux shares it with an
    // account's folder) replaced by a file of its own.
    #[test]
    fn the_acceptance_is_written_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("slot/settings.json");
        std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
        std::fs::write(&shared, "{\n  \"theme\": \"dark\"\n}\n").unwrap();
        let work = dir.path().join("accounts/work");
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&shared, work.join("settings.json")).unwrap();
        assert_eq!(accept_warning(&work), Ok(true));
        assert!(
            std::fs::symlink_metadata(work.join("settings.json"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            read(&shared),
            "{\n  \"skipDangerousModePermissionPrompt\": true,\n  \"theme\": \"dark\"\n}\n"
        );
    }

    // Prevents: sessions.json from before the setting failing to load, or
    // what a session started with lost to a restart of the worker.
    #[tokio::test]
    async fn what_a_session_started_with_is_saved_and_old_state_loads() {
        let old: crate::cli::sess::SavedSession = serde_json::from_value(json!({
            "session_id": "c1", "cwd": "/w",
            "launch": { "version": 1, "hooks": true, "stream": true, "model": null, "effort": null },
        }))
        .unwrap();
        assert_eq!(old.launch.unwrap().skip_permissions, None);
        let dir = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(dir.path());
        let mut s = crate::cli::sess::Sess::new("c1", "/home/dev/acme-web");
        s.launch = Some(launch(Some(true)));
        w.world().sessions.insert("c1".into(), s);
        w.save_state();
        w.flush_state().await;
        let raw: Value =
            serde_json::from_slice(&std::fs::read(w.config.state_file()).unwrap()).unwrap();
        assert_eq!(raw["sessions"][0]["launch"]["skip_permissions"], true);
        let again = crate::cli::worker::tests_support::worker(dir.path());
        again.load_state().await;
        assert_eq!(
            again.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(true))
        );
    }

    const UUID: &str = "0b1c2d3e-0000-4000-8000-000000000000";

    /// A worker whose `claude` is a fake of 2.1.347's background commands:
    /// `--bg` starts (or resumes) the session `0b1c2d3e` (its arguments kept
    /// in `out/starts`; with `out/refuse`, the flag is refused as before the
    /// warning was accepted), `agents` lists it (`out/status`, idle by
    /// default; none once stopped), `stop` and `rm` end and forget it, and
    /// `attach` shows the prompt and keeps every byte typed (`out/typed`),
    /// after the Bypass Permissions warning with `out/warn` (until
    /// "Yes, I accept" is chosen: `out/accepted`).
    fn fake_worker(
        root: &Path,
        claude_args: &[&str],
    ) -> std::sync::Arc<crate::cli::worker::Worker> {
        use std::os::unix::fs::PermissionsExt;
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let script = r#"#!/bin/bash
PATH=/usr/bin:/bin
OUT='@OUT@'
echo "$*" >> "$OUT/calls"
case "$1" in
  --bg)
    if [ -e "$OUT/refuse" ] && [[ " $* " == *" --dangerously-skip-permissions "* ]]; then
      echo '--bg with bypassPermissions requires accepting the disclaimer first. Run `claude --dangerously-skip-permissions` once interactively.'
      exit 1
    fi
    printf '%s\n' "$*" >> "$OUT/starts"; rm -f "$OUT/stopped"; echo 'backgrounded · 0b1c2d3e' ;;
  agents)
    if [ -e "$OUT/stopped" ]; then echo '[]'; exit 0; fi
    s=$(cat "$OUT/status" 2>/dev/null || echo idle)
    echo "[{\"id\":\"0b1c2d3e\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"@UUID@\",\"status\":\"$s\"}]" ;;
  stop) touch "$OUT/stopped"; echo "stopped $2" ;;
  rm) echo "removed $2" ;;
  attach)
    stty raw -echo 2>/dev/null
    if [ -e "$OUT/warn" ] && [ ! -e "$OUT/accepted" ]; then
      draw() {
        printf '\033[2J\033[H────────────────────────────────────────\r\n  WARNING: Claude Code running in Bypass Permissions mode\r\n\r\n  By proceeding, you accept all responsibility for actions taken while running in Bypass Permissions mode.\r\n\r\n'
        if [ "$1" = 0 ]; then printf '  ❯ No, exit\r\n    Yes, I accept\r\n'; else printf '    No, exit\r\n  ❯ Yes, I accept\r\n'; fi
        printf '\r\n  enter to confirm · esc to cancel\r\n'
      }
      sel=0; draw 0
      while IFS= read -rsn1 k; do
        if [ "$k" = $'\033' ]; then
          read -rsn2 rest
          case "$rest" in '[B') sel=1;; '[A') sel=0;; esac
        elif [ -z "$k" ] || [ "$k" = $'\r' ]; then
          if [ $sel = 1 ]; then touch "$OUT/accepted"; break; fi
          echo 'chose No, exit' >> "$OUT/calls"; exit 0
        fi
        draw $sel
      done
    fi
    printf '\033[2J\033[H\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> "$OUT/typed" ;;
esac
"#
        .replace("@OUT@", &out.display().to_string())
        .replace("@UUID@", UUID);
        let bin = root.join("claude");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = Config {
            claude_bin: bin,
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
        let w =
            crate::cli::worker::Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
        crate::cli::worker::tests_support::record_calls(&w);
        w
    }

    fn turn(turn_id: &str, cwd: &Path, text: &str, skip: Option<bool>) -> Value {
        let mut payload = json!({
            "session_id": "c1", "turn_id": turn_id, "harness": "claude-code",
            "cwd": cwd.to_string_lossy(),
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            "user_entry_id": format!("e_{turn_id}"),
        });
        if let Some(on) = skip {
            payload["skip_permissions"] = json!({ "on": on, "source": "project" });
        }
        payload
    }

    fn file(path: &Path) -> String {
        std::fs::read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }

    fn lines(path: &Path) -> Vec<String> {
        file(path).lines().map(str::to_string).collect()
    }

    async fn eventually(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// The `failed` report of `turn_id`, once sent.
    fn failed(w: &crate::cli::worker::Worker, turn_id: &str) -> Option<Value> {
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .find(|(f, p)| {
                f == "harness::turn::report" && p["turn_id"] == turn_id && p["status"] == "failed"
            })
            .map(|(_, p)| p)
    }

    /// A folder for the conversation, links resolved.
    fn work(root: &Path) -> PathBuf {
        let cwd = root.join("acme-web");
        std::fs::create_dir_all(&cwd).unwrap();
        cwd
    }

    // Prevents: the Chat's setting never reaching a running conversation,
    // a session stopped while Claude Code works in it, a restart that
    // starts a copy (another Claude session id) instead of the same
    // conversation, a restart at every turn, or one for a turn that only
    // follows what runs already or comes from an older harness (D4).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_change_restarts_claude_code_at_its_next_idle_turn_under_the_same_id() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed, calls) = (out.join("starts"), out.join("typed"), out.join("calls"));
        let settings = w.config.settings_file().to_string_lossy().into_owned();

        // On: started with the flag after the settings file, its warning
        // accepted for the person in the folder's settings.json.
        assert_eq!(
            w.on_turn(turn("t1", &cwd, "first", Some(true))).await,
            json!({ "accepted": true })
        );
        eventually("the first message", || file(&typed).contains("first")).await;
        assert_eq!(
            lines(&starts),
            [format!(
                "--bg --settings {settings} --dangerously-skip-permissions"
            )]
        );
        let accepted: Value =
            serde_json::from_str(&file(&root.join("claude-config/settings.json"))).unwrap();
        assert_eq!(
            accepted,
            json!({ "skipDangerousModePermissionPrompt": true })
        );
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(true))
        );
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();

        // Off while Claude Code works: typed into the running session.
        std::fs::write(out.join("status"), "working").unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || file(&typed).contains("second")).await;
        assert_eq!(lines(&starts).len(), 1);
        assert!(
            !lines(&calls).iter().any(|c| c.starts_with("stop")),
            "{:?}",
            lines(&calls)
        );

        // Off when it is idle: stopped, forgotten by the daemon, resumed
        // with the new flags under the same Claude session id.
        std::fs::write(out.join("status"), "idle").unwrap();
        w.on_turn(turn("t3", &cwd, "third", Some(false))).await;
        eventually("the third message", || file(&typed).contains("third")).await;
        assert_eq!(
            lines(&starts),
            [
                format!("--bg --settings {settings} --dangerously-skip-permissions"),
                format!("--bg --resume {UUID} --settings {settings}"),
            ]
        );
        let calls_now = lines(&calls);
        let at = |what: &str| calls_now.iter().position(|c| c == what);
        let (stop, rm, resume) = (
            at("stop 0b1c2d3e").expect("stopped"),
            at("rm 0b1c2d3e").expect("forgotten"),
            calls_now
                .iter()
                .rposition(|c| c.starts_with("--bg --resume"))
                .unwrap(),
        );
        assert!(stop < rm && rm < resume, "{calls_now:?}");
        assert_eq!(
            w.with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .as_deref(),
            Some(UUID)
        );
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(false))
        );

        // The same again: nothing restarts.
        w.on_turn(turn("t4", &cwd, "fourth", Some(false))).await;
        eventually("the fourth message", || file(&typed).contains("fourth")).await;
        // A turn of an older harness asks nothing.
        w.on_turn(turn("t5", &cwd, "fifth", None)).await;
        eventually("the fifth message", || file(&typed).contains("fifth")).await;
        // A turn that follows a prompt typed in the terminal starts nothing.
        w.with("c1", |s| s.external.push_back("k1".into()));
        let mut follow = turn("t6", &cwd, "typed there", Some(true));
        follow["user_entry_id"] = json!("e_idem_cc_k1");
        assert_eq!(w.on_turn(follow).await, json!({ "accepted": true }));
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(lines(&starts).len(), 2, "{:?}", lines(&starts));
        assert!(!file(&typed).contains("typed there"));
        w.stop();
    }

    // Prevents: a turn that hangs or fails as any other start when Claude
    // Code refuses the flag, or a running session stopped for a start that
    // cannot happen (contract §4: `harness.skip_permissions_refused`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_flag_fails_the_turn_with_its_code() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        // Claude Code refuses it at `--bg`.
        std::fs::write(out.join("refuse"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the turn fails", || failed(&w, "t1").is_some()).await;
        let report = failed(&w, "t1").unwrap();
        assert_eq!(report["failure"]["code"], REFUSED_CODE);
        assert_eq!(report["failure"]["retryable"], false);
        assert_eq!(report["undelivered"], true);
        let reason = report["reason"].as_str().unwrap();
        assert!(
            reason.contains("requires accepting the disclaimer"),
            "{reason}"
        );
        assert!(file(&out.join("typed")).is_empty());

        // A settings file turns bypass mode off: refused before the
        // running session (started without the flag) stops.
        std::fs::remove_file(out.join("refuse")).unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || {
            file(&out.join("typed")).contains("second")
        })
        .await;
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::write(
            cwd.join(".claude/settings.json"),
            r#"{"permissions":{"disableBypassPermissionsMode":"disable"}}"#,
        )
        .unwrap();
        w.on_turn(turn("t3", &cwd, "third", Some(true))).await;
        eventually("the turn fails", || failed(&w, "t3").is_some()).await;
        let report = failed(&w, "t3").unwrap();
        assert_eq!(report["failure"]["code"], REFUSED_CODE);
        assert!(
            report["reason"]
                .as_str()
                .unwrap()
                .contains("disableBypassPermissionsMode"),
            "{report}"
        );
        assert!(
            !lines(&out.join("calls"))
                .iter()
                .any(|c| c.starts_with("stop"))
        );
        assert_eq!(lines(&out.join("starts")).len(), 1);
        assert!(!file(&out.join("typed")).contains("third"));
        w.stop();
    }

    // Prevents: a session that shows Claude Code's Bypass Permissions
    // warning blocking the turn when the person asked for no prompts in the
    // Chat (D7), or the warning accepted when nobody asked (a flag from
    // `harness.claude_args` alone).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_bypass_warning_is_accepted_only_when_the_person_asked() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        std::fs::write(out.join("warn"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || {
            file(&out.join("typed")).contains("first")
        })
        .await;
        assert!(out.join("accepted").exists());
        assert!(
            !lines(&out.join("calls"))
                .iter()
                .any(|c| c.starts_with("chose"))
        );
        w.stop();

        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &["--dangerously-skip-permissions"]);
        let out = root.join("out");
        std::fs::write(out.join("warn"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(false))).await;
        eventually("the turn fails", || failed(&w, "t1").is_some()).await;
        let report = failed(&w, "t1").unwrap();
        assert!(
            report["reason"]
                .as_str()
                .unwrap()
                .contains("Bypass Permissions mode"),
            "{report}"
        );
        assert!(!out.join("accepted").exists());
        assert!(file(&out.join("typed")).is_empty());
        // Nothing written to the person's settings for a flag they set.
        assert!(!root.join("claude-config/settings.json").exists());
        w.stop();
    }

    /// The warning as Claude Code 2.1.347 draws it in a 160-column terminal.
    pub(crate) const WARNING: &str = "\n────────────────────────────────────────────────────────────────────────────────\n  WARNING: Claude Code running in Bypass Permissions mode\n\n  In Bypass Permissions mode, Claude Code will not ask for your approval before running potentially dangerous commands.\n  This mode should only be used in a sandboxed container/VM that has restricted internet access and can easily be restored if damaged.\n\n  By proceeding, you accept all responsibility for actions taken while running in Bypass Permissions mode.\n\n  https://code.claude.com/docs/en/security\n\n  ❯ No, exit\n    Yes, I accept\n\n  enter to confirm · esc to cancel\n\n\n";

    #[test]
    fn the_bypass_warning_is_read_off_the_screen() {
        let dialog = bypass_warning(WARNING).expect("the warning");
        assert_eq!(
            crate::cli::pane::selected_option(&dialog).as_deref(),
            Some("No, exit")
        );
        let accepting = WARNING
            .replace("❯ No, exit", "  No, exit")
            .replace("    Yes, I accept", "  ❯ Yes, I accept");
        assert_eq!(
            crate::cli::pane::selected_option(&bypass_warning(&accepting).unwrap()).as_deref(),
            Some("Yes, I accept")
        );
        // The prompt in bypass mode, or another dialog: no warning.
        assert!(
            bypass_warning("──\n❯ \n──\n  ⏵⏵ bypass permissions on (shift+tab to cycle)").is_none()
        );
        assert!(
            bypass_warning(
                "────────────────────\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n Esc to cancel"
            )
            .is_none()
        );
    }
}
