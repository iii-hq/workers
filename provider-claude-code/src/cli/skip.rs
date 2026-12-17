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
//!   one started before the setting reads as its transcript says it runs,
//!   read once and saved ([`runs_skipping`], `Worker::settle_skip_seen`). A
//!   turn that types into Claude Code and wants the other value restarts it
//!   at a moment it is idle (no turn, dialog or sub-agent running; the Chat
//!   is told once while it waits), under the same Claude session id, as a
//!   move to another account's folder does (`ensure_claude`, D4), or as a
//!   copy when `claude rm` must not forget the old one (`bg::rm_safely`).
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
//!   launch chooses "Yes, I accept" there, at most [`ACCEPTS`] times
//!   ([`bypass_warning`]).
//! - Where Claude Code would not run without questions, the turn fails with
//!   `harness.skip_permissions_refused` before anything of the running
//!   session stops ([`refusal`]): as root (Claude Code exits: "cannot be used
//!   with root/sudo privileges"), or under a settings file with
//!   `permissions.disableBypassPermissionsMode: "disable"`, with which
//!   Claude Code ignores the flag and keeps asking (2.1.348 reads a
//!   project's settings in the session's folder only, not in its parents).
//!   What Claude Code prints when it refuses the flag fails the turn the
//!   same way ([`refused_text`]) when the person asked for it; a flag only
//!   `harness.claude_args` add fails the start as before ([`refusal_error`]).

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

/// Whether a conversation's Claude Code is known to run without permission
/// questions: as its last start recorded it (`launch.skip_permissions`),
/// or, for one started before the setting (nothing recorded), as its
/// transcript said when the worker read it, once (`launch.skip_seen`, the
/// mode it ran in then: [`Worker::settle_skip_seen`]). Nothing known reads
/// as no: the rules screen shows only a mode it can prove, and a turn that
/// wants the setting on restarts such a session once, at an idle point. An
/// agent's sub-agent never does.
pub fn runs_skipping(launch: Option<&Launch>, delegated: bool) -> bool {
    !delegated && launch.is_some_and(|l| l.skip_permissions.or(l.skip_seen).unwrap_or(false))
}

/// The permission mode Claude Code runs in without questions.
const BYPASS_MODE: &str = "bypassPermissions";

/// Whether a start for a turn that asks `on` runs Claude Code without
/// permission questions.
pub fn wanted(on: bool, delegated: bool, claude_args: &[String]) -> bool {
    !delegated && (on || in_args(claude_args))
}

/// Whether the session fits what the turn asks: a turn of an older harness
/// (`None`) asks nothing, and nothing started yet has nothing to restart.
pub fn fits(
    want: Option<bool>,
    launch: Option<&Launch>,
    delegated: bool,
    claude_args: &[String],
) -> bool {
    want.is_none_or(|on| {
        launch.is_none() || wanted(on, delegated, claude_args) == runs_skipping(launch, delegated)
    })
}

/// The permission mode a Claude Code transcript says the session runs in
/// now: the `permissionMode` of its last line that names one. Claude Code
/// writes it on each prompt of the person (a `user` entry), with the mode
/// that prompt ran in, and in `permission-mode` entries; those are not
/// written again on every start (checked on 2.1.348: one resumed in another
/// mode, or with `--dangerously-skip-permissions`, kept an older
/// `permission-mode` entry last, and its prompts' entries named the mode it
/// ran in). None when it names none; an error when the file cannot be read.
/// Reads the whole file: called off the async runtime, once per session.
pub fn last_permission_mode(transcript: &Path) -> std::io::Result<Option<String>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(transcript)?);
    let mut last = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(last);
        }
        // Lines are JSON: a cheap look first, a parse only for the few.
        if !line.windows(16).any(|w| w == b"\"permissionMode\"") {
            continue;
        }
        if let Ok(entry) = serde_json::from_slice::<Value>(&line)
            && let Some(mode) = entry["permissionMode"].as_str()
        {
            last = Some(mode.to_string());
        }
    }
}

impl crate::cli::worker::Worker {
    /// For the conversation `id` whose Claude Code started before the
    /// setting (nothing recorded): reads, once and off the async runtime,
    /// whether its transcript says it runs in `bypassPermissions`, and saves
    /// that on the session (`launch.skip_seen`) for its turns and the rules
    /// screen. A transcript not found or not readable is asked again next
    /// time.
    pub async fn settle_skip_seen(self: &std::sync::Arc<Self>, id: &str) {
        let unread = |s: &crate::cli::sess::Sess| {
            !s.delegated
                && s.launch
                    .as_ref()
                    .is_some_and(|l| l.skip_permissions.is_none() && l.skip_seen.is_none())
        };
        if self.with(id, |s| unread(s)) != Some(true) {
            return;
        }
        let Some(path) = self.jsonl_path(id) else {
            return;
        };
        let mode = match tokio::task::spawn_blocking(move || last_permission_mode(&path)).await {
            Ok(Ok(mode)) => mode,
            Ok(Err(error)) => {
                tracing::debug!(session = %id, %error, "the transcript could not be read for its permission mode");
                return;
            }
            Err(_) => return,
        };
        let seen = mode.as_deref() == Some(BYPASS_MODE);
        let saved = self.with(id, |s| {
            if !unread(s) {
                return false;
            }
            if let Some(launch) = s.launch.as_mut() {
                launch.skip_seen = Some(seen);
            }
            true
        });
        if saved == Some(true) {
            tracing::info!(session = %id, mode = ?mode, skipping = seen, "a session started before the skip setting: its permission mode, from its transcript");
            self.save_state();
        }
    }
}

/// What a launch, or a turn typed into a running session, expects of the
/// flag, for what Claude Code shows before its prompt (`wait_ready`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Expect {
    /// The person turned the setting on in the Chat: Claude Code's warning
    /// is accepted for them (at most [`ACCEPTS`] times), and a refusal fails
    /// the turn with [`REFUSED_CODE`].
    pub asked: bool,
    /// The flag is on Claude Code's command line (asked, or from
    /// `harness.claude_args`): what Claude Code prints as it refuses it is
    /// the turn's reason. Otherwise a session that ends fails as any other.
    pub flag: bool,
}

/// How many times a launch chooses "Yes, I accept" in Claude Code's Bypass
/// Permissions warning before it gives up on a warning that stays.
pub const ACCEPTS: u32 = 2;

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

/// The line of what Claude Code printed that refuses the flag, at most 300
/// characters.
fn refusal_line(printed: &str) -> String {
    let said = printed
        .lines()
        .map(str::trim)
        .find(|l| refused_text(l))
        .unwrap_or(printed.trim());
    said.chars().take(300).collect()
}

/// The turn's error when Claude Code refused the flag, from what it printed
/// (`printed`), told by who wanted the flag. The person in the Chat
/// (`asked`): [`REFUSED_CODE`], with what they can do there.
/// `harness.claude_args`: a start that failed as before, saying what to do
/// with them, or, for a warning never accepted, to turn the Chat's setting
/// on (which accepts it for the person: the worker never does for the
/// arguments alone); never to run anything in a terminal. Neither (kept
/// from what Claude Code ran with, for a turn that did not say): a start
/// that failed, saying so.
pub fn refusal_error(
    printed: &str,
    asked: bool,
    claude_args: &[String],
) -> crate::cli::turns::EnsureError {
    use crate::cli::turns::EnsureError;
    let said = refusal_line(printed);
    if asked {
        let also = if in_args(claude_args) {
            " harness.claude_args add the flag too: remove it there as well."
        } else {
            ""
        };
        return EnsureError::Refused(format!(
            "Claude Code did not start without permission prompts: {said} {WHAT_TO_DO}{also}"
        ));
    }
    if !in_args(claude_args) {
        return EnsureError::Failed(format!(
            "Claude Code refused {FLAG}, which it ran with before (the turn did not say whether to skip permission prompts): {said} {WHAT_TO_DO}"
        ));
    }
    let fix = if said.contains("requires accepting") || bypass_warning(printed).is_some() {
        format!(
            "Turn on Skip permission prompts (for the project, or on the Claude Code screen of the iii app or the ADE), which accepts Claude Code's Bypass Permissions warning for you, or remove {FLAG} from harness.claude_args."
        )
    } else {
        format!("Remove {FLAG} from harness.claude_args.")
    };
    EnsureError::Failed(format!(
        "Claude Code refused {FLAG}, which harness.claude_args add: {said} {fix}"
    ))
}

/// Records in the Claude Code folder `config_dir` that the person accepted
/// the Bypass Permissions warning, as Claude Code itself records it when
/// they accept it in a terminal: `skipDangerousModePermissionPrompt: true`
/// in its `settings.json`, written through a link to its target (tmux
/// shares that file with `~/.claude`; a dotfiles repository may hold it).
/// Only that key changes, every other byte as it was ([`with_accepted`]). A
/// file someone else changed while the worker wrote it is read again.
/// Answers whether it wrote.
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

/// Whether the Claude Code folder `config_dir` holds the acceptance of the
/// Bypass Permissions warning ([`ACCEPTED_KEY`] true in its
/// `settings.json`): `claude --bg` takes the flag there without asking.
pub fn warning_accepted(config_dir: &Path) -> bool {
    let path = crate::cli::rules::settings_target(&config_dir.join("settings.json"));
    std::fs::read(path).is_ok_and(|bytes| matches!(with_accepted(Some(&bytes)), Ok(None)))
}

/// A settings file's bytes (`None`: no file) with [`ACCEPTED_KEY`] true;
/// `Ok(None)` when it holds that already. Every other byte stays as it was:
/// a new key goes in as the first line of the object, and a key with
/// another value gets `true` in place of that value. A file where that
/// cannot be done and checked (the result parsed back is the same object
/// with the key true) is left alone, with why.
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
    // The same object with the key true, or nothing written.
    let checked = |out: String| match serde_json::from_str::<Value>(&out) {
        Ok(check) if check == expected => Ok(Some(out.into_bytes())),
        _ => Err(format!(
            "could not take {ACCEPTED_KEY} without other changes; set it to true by hand"
        )),
    };
    match object.get(ACCEPTED_KEY) {
        Some(Value::Bool(true)) => return Ok(None),
        Some(_) => return checked(value_set_true(text, &expected).unwrap_or_default()),
        None if object.is_empty() => return Ok(Some(fresh())),
        None => {}
    }
    let Some(brace) = text.find('{') else {
        return checked(String::new());
    };
    let rest = &text[brace + 1..];
    let gap = &rest[..rest.len() - rest.trim_start().len()];
    // Indented as the file's first key when it starts on a line of its own.
    let line = if gap.contains('\n') {
        format!("{gap}\"{ACCEPTED_KEY}\": true,")
    } else {
        format!("\"{ACCEPTED_KEY}\": true,")
    };
    checked(format!("{}{line}{rest}", &text[..=brace]))
}

/// `text` (a settings file whose object holds [`ACCEPTED_KEY`]) with `true`
/// in place of the value of the object's own key, every other byte as it
/// was: the first spelling of the key followed by a value whose change
/// gives `expected`. `None` when none does.
fn value_set_true(text: &str, expected: &Value) -> Option<String> {
    let key = format!("\"{ACCEPTED_KEY}\"");
    let mut from = 0;
    while let Some(at) = text[from..].find(&key) {
        let after = from + at + key.len();
        from = after;
        let Some(colon) = text[after..].trim_start().strip_prefix(':') else {
            continue;
        };
        let start = text.len() - colon.trim_start().len();
        let mut values = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
        if !matches!(values.next(), Some(Ok(_))) {
            continue;
        }
        let end = start + values.byte_offset();
        let out = format!("{}true{}", &text[..start], &text[end..]);
        if serde_json::from_str::<Value>(&out).is_ok_and(|v| v == *expected) {
            return Some(out);
        }
    }
    None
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
            skip_seen: None,
            mode_reset: false,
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
        // Only `on` decides, whatever the source says (contract §3, D10: the
        // harness sends `unresolved` when it cannot read the project's
        // setting, and any source to come reads the same).
        for source in ["unresolved", "project", "global", "something-new", ""] {
            assert_eq!(
                from_turn(&json!({ "skip_permissions": { "on": false, "source": source } })),
                Some(false)
            );
            assert_eq!(
                from_turn(&json!({ "skip_permissions": { "on": true, "source": source } })),
                Some(true)
            );
        }
        assert_eq!(
            from_turn(&json!({ "skip_permissions": { "on": false } })),
            Some(false)
        );
        assert_eq!(
            source(&json!({ "skip_permissions": { "on": true, "source": "project" } })),
            Some("project")
        );
    }

    // Prevents: a restart for nothing (claude_args hold the flag, D6), a
    // missing restart, an agent's sub-agent counted as skipping, or a
    // session started before the setting read from today's claude_args
    // (D9: the rules screen would claim a mode nothing proves).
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
        // claude_args with the flag: skipping whatever the turn says.
        assert!(fits(Some(false), Some(&on), false, &args));
        assert!(!fits(Some(false), Some(&off), false, &args));
        // An agent's sub-agent never skips.
        assert!(fits(Some(true), Some(&off), true, &args));
        assert!(!runs_skipping(Some(&on), true));
        assert!(!wanted(true, true, &args));
        // Nothing started yet: nothing to restart.
        assert!(fits(Some(true), None, false, &none));

        // Started before the setting: what its transcript said, never what
        // claude_args say today. Unknown (not read yet, or no mode in it):
        // a turn that wants it on restarts it once; off keeps it.
        assert!(!runs_skipping(Some(&old), false));
        assert!(!fits(Some(true), Some(&old), false, &none));
        assert!(fits(Some(false), Some(&old), false, &none));
        assert!(!fits(Some(false), Some(&old), false, &args));
        let seen = |s: bool| Launch {
            skip_seen: Some(s),
            ..launch(None)
        };
        assert!(runs_skipping(Some(&seen(true)), false));
        assert!(fits(Some(true), Some(&seen(true)), false, &none));
        assert!(!fits(Some(false), Some(&seen(true)), false, &none));
        assert!(fits(Some(false), Some(&seen(true)), false, &args));
        assert!(!runs_skipping(Some(&seen(false)), false));
        // What a start recorded wins over what a transcript said.
        let both = Launch {
            skip_seen: Some(true),
            ..launch(Some(false))
        };
        assert!(!runs_skipping(Some(&both), false));
    }

    // Prevents: the mode read as the one a session started in (a later
    // entry is the one it runs in now), an old `permission-mode` entry
    // taken over the mode a later prompt ran in (2.1.348 does not write one
    // again on every resume), a message that quotes the key taken for one,
    // and a line that is not UTF-8 ending the read early.
    #[test]
    fn the_transcript_says_the_mode_the_session_runs_in_now() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("t.jsonl");
        assert!(last_permission_mode(&transcript).is_err());
        let mode =
            |m: &str| json!({ "type": "permission-mode", "permissionMode": m, "sessionId": "u1" });
        let mut bytes = format!(
            "{}\n{}\n",
            mode("default"),
            json!({ "type": "user", "message": { "content": "say \"permission-mode\"" } }),
        )
        .into_bytes();
        bytes.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xff\"}\n");
        bytes.extend_from_slice(format!("{}\n", mode("bypassPermissions")).as_bytes());
        std::fs::write(&transcript, &bytes).unwrap();
        assert_eq!(
            last_permission_mode(&transcript).unwrap().as_deref(),
            Some("bypassPermissions")
        );
        std::fs::write(
            &transcript,
            format!("{}\n{}\n", mode("bypassPermissions"), mode("auto")),
        )
        .unwrap();
        assert_eq!(
            last_permission_mode(&transcript).unwrap().as_deref(),
            Some("auto")
        );
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        assert_eq!(last_permission_mode(&transcript).unwrap(), None);
        // Resumed without the flag: the old entry stays last of its kind,
        // the prompt says the mode it ran in (2.1.348).
        let prompt = |m: &str| {
            json!({ "type": "user", "permissionMode": m,
                "message": { "role": "user", "content": "say \"permissionMode\": \"plan\"" } })
        };
        std::fs::write(
            &transcript,
            format!("{}\n{}\n", mode("bypassPermissions"), prompt("default")),
        )
        .unwrap();
        assert_eq!(
            last_permission_mode(&transcript).unwrap().as_deref(),
            Some("default")
        );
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
    }

    fn refused_message(error: crate::cli::turns::EnsureError) -> (bool, String) {
        use crate::cli::turns::EnsureError;
        match error {
            EnsureError::Refused(reason) => (true, reason),
            EnsureError::Failed(reason) => (false, reason),
            EnsureError::NotTrusted => panic!("not trusted"),
            EnsureError::SignInHeld(_) | EnsureError::Stopped | EnsureError::SignInEnded(_) => {
                panic!("a restart on a sign-in")
            }
        }
    }

    // Prevents: a refusal of a flag only `harness.claude_args` add told as
    // the Chat's setting (whose answer, "turn it off", is no answer: it is
    // off), or the Chat's told without what to do there.
    #[test]
    fn a_refusal_is_told_by_who_wanted_the_flag() {
        let printed = "claude --bg did not start a session (failed): --bg with bypassPermissions requires accepting the disclaimer first.\nmore";
        // The person asked in the Chat.
        let (refused, reason) = refused_message(refusal_error(printed, true, &[]));
        assert!(refused);
        assert!(
            reason.contains("requires accepting the disclaimer"),
            "{reason}"
        );
        assert!(
            reason.contains("Turn off Skip permission prompts"),
            "{reason}"
        );
        assert!(!reason.contains("more"), "{reason}");
        assert!(!reason.contains("claude_args"), "{reason}");
        let (_, reason) = refused_message(refusal_error(printed, true, &strings(&[FLAG])));
        assert!(
            reason.contains("harness.claude_args add the flag too"),
            "{reason}"
        );
        // Only harness.claude_args: a failed start, accepted only by
        // turning the Chat's setting on; never a command for a terminal.
        let (refused, reason) = refused_message(refusal_error(printed, false, &strings(&[FLAG])));
        assert!(!refused);
        assert_eq!(
            reason,
            "Claude Code refused --dangerously-skip-permissions, which harness.claude_args add: claude --bg did not start a session (failed): --bg with bypassPermissions requires accepting the disclaimer first. Turn on Skip permission prompts (for the project, or on the Claude Code screen of the iii app or the ADE), which accepts Claude Code's Bypass Permissions warning for you, or remove --dangerously-skip-permissions from harness.claude_args."
        );
        for word in [
            "terminal",
            "CLAUDE_CONFIG_DIR",
            "run `",
            "claude attach",
            "/login",
        ] {
            assert!(!reason.contains(word), "{word}: {reason}");
        }
        // Kept from what Claude Code ran with, for a turn that did not say:
        // neither the Chat's refusal nor harness.claude_args'.
        let (refused, reason) = refused_message(refusal_error(printed, false, &[]));
        assert!(!refused);
        assert!(reason.contains("which it ran with before"), "{reason}");
        assert!(!reason.contains("claude_args"), "{reason}");
        // As root, accepting changes nothing.
        let root = "--dangerously-skip-permissions cannot be used with root/sudo privileges for security reasons";
        let (refused, reason) = refused_message(refusal_error(root, false, &strings(&[FLAG])));
        assert!(!refused);
        assert!(
            reason.ends_with("Remove --dangerously-skip-permissions from harness.claude_args."),
            "{reason}"
        );
        assert!(!reason.contains("Turn off"), "{reason}");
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
        // Set to another value before: that value replaced in place, every
        // other byte as it was (no reordering, no new indentation).
        for (before, after) in [
            (
                "{\n    \"b\": 1,\n    \"skipDangerousModePermissionPrompt\" :  false ,\n    \"a\": [2, 3]\n}\n",
                "{\n    \"b\": 1,\n    \"skipDangerousModePermissionPrompt\" :  true ,\n    \"a\": [2, 3]\n}\n",
            ),
            (
                r#"{"z":{"skipDangerousModePermissionPrompt":"nested"},"skipDangerousModePermissionPrompt":null}"#,
                r#"{"z":{"skipDangerousModePermissionPrompt":"nested"},"skipDangerousModePermissionPrompt":true}"#,
            ),
            (
                "{\"skipDangerousModePermissionPrompt\": {\"x\": [1, {\"y\": 2}]}, \"b\": 1}",
                "{\"skipDangerousModePermissionPrompt\": true, \"b\": 1}",
            ),
        ] {
            std::fs::write(cfg.join("settings.json"), before).unwrap();
            assert_eq!(accept_warning(&cfg), Ok(true), "{before}");
            assert_eq!(read(&cfg.join("settings.json")), after);
            assert_eq!(accept_warning(&cfg), Ok(false));
        }
        // The key only spelled with an escape: left alone, with why.
        let escaped = r#"{"skipDangerousModePermissionProm\u0070t": false}"#;
        std::fs::write(cfg.join("settings.json"), escaped).unwrap();
        let error = accept_warning(&cfg).unwrap_err();
        assert!(error.contains("by hand"), "{error}");
        assert_eq!(read(&cfg.join("settings.json")), escaped);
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
    /// default; none once stopped), `stop` and `rm` end and forget it (with
    /// `out/stop-fails`, `stop` fails and the session runs on), and `attach`
    /// shows the prompt and keeps every byte typed (`out/typed`), after the
    /// Bypass Permissions warning with `out/warn` (until "Yes, I accept" is
    /// chosen: `out/accepted`; with `out/stuck` the warning comes back),
    /// or, with `out/die`, prints Claude Code's refusal as root and exits.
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
JOBS='@JOBS@'
echo "$*" >> "$OUT/calls"
case "$1" in
  --bg)
    if [ -e "$OUT/refuse" ] && [[ " $* " == *" --dangerously-skip-permissions "* ]]; then
      echo '--bg with bypassPermissions requires accepting the disclaimer first. Run `claude --dangerously-skip-permissions` once interactively.'
      exit 1
    fi
    printf '%s\n' "$*" >> "$OUT/starts"; rm -f "$OUT/stopped" "$OUT/removed"
    # Like the daemon: a job record, with the folder it started in.
    mkdir -p "$JOBS/0b1c2d3e"
    printf '{"cwd":"%s"}' "$PWD" > "$JOBS/0b1c2d3e/state.json"
    printf '%s' "$PWD" > "$OUT/cwd"
    echo 'backgrounded · 0b1c2d3e' ;;
  agents)
    # An interactive `claude` open in the same folder, as 2.1.348 lists
    # it: no id (QA-1).
    me='{"cwd":"/home/dev/acme-web","kind":"interactive","name":"acme-web","pid":4242,"sessionId":"6f1c2a9e-0d4b-4c1e-9a77-3b5f0e8d2c11","startedAt":1765800000000,"status":"busy"}'
    # Ended: listed only with --all, with its folder and no pid.
    if [ -e "$OUT/stopped" ]; then
      if [ "$3" = --all ] && [ -e "$OUT/bad_row" ]; then
        echo "[$me,{\"kind\":\"background\",\"sessionId\":\"@UUID@\",\"state\":\"stopped\"}]"
      elif [ "$3" = --all ] && [ ! -e "$OUT/removed" ]; then
        echo "[$me,{\"id\":\"0b1c2d3e\",\"cwd\":\"$(cat "$OUT/cwd")\",\"kind\":\"background\",\"sessionId\":\"@UUID@\",\"state\":\"stopped\"}]"
      else
        echo "[$me]"
      fi
      exit 0
    fi
    s=$(cat "$OUT/status" 2>/dev/null || echo idle)
    j=$(cat "$OUT/state" 2>/dev/null || echo done)
    echo "[$me,{\"id\":\"0b1c2d3e\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"@UUID@\",\"status\":\"$s\",\"state\":\"$j\"}]" ;;
  stop)
    if [ -e "$OUT/stop-fails" ]; then echo 'error: the background service did not answer'; exit 1; fi
    touch "$OUT/stopped"; echo "stopped $2" ;;
  rm)
    if [ -e "$OUT/hold_rm" ]; then
      rm -f "$OUT/hold_rm"; touch "$OUT/removing"
      while [ ! -e "$OUT/go_rm" ]; do sleep 0.05; done
    fi
    touch "$OUT/removed"; rm -rf "$JOBS/$2"; echo "removed $2" ;;
  attach)
    stty raw -echo 2>/dev/null
    if [ -e "$OUT/die" ]; then
      printf '\033[2J\033[H--dangerously-skip-permissions cannot be used with root/sudo privileges for security reasons\r\n'
      sleep 0.3; exit 1
    fi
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
          if [ $sel = 1 ] && [ -e "$OUT/stuck" ]; then echo 'pressed Yes, I accept' >> "$OUT/calls"; sel=0; draw 0; continue; fi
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
        .replace("@JOBS@", &root.join("claude-config/jobs").display().to_string())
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

    /// [`turn`] with the setting from `source` (contract §3).
    fn turn_from(turn_id: &str, cwd: &Path, text: &str, on: bool, source: &str) -> Value {
        let mut payload = turn(turn_id, cwd, text, Some(on));
        payload["skip_permissions"] = json!({ "on": on, "source": source });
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

        // Off while Claude Code works (2.1.347 lists `busy`): typed into
        // the running session.
        std::fs::write(out.join("status"), "busy").unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || file(&typed).contains("second")).await;
        assert_eq!(lines(&starts).len(), 1);
        assert!(
            !lines(&calls).iter().any(|c| c.starts_with("stop")),
            "{:?}",
            lines(&calls)
        );

        // Off when it is idle: stopped, forgotten by the daemon, resumed
        // with the new flags under the same Claude session id. A harness that
        // could not read the project's setting sends it off (`unresolved`,
        // D10): the same as off. Its last reply ended with a question (the
        // job `blocked`, waiting on nothing: QA-3), and an interactive
        // `claude` is open in the same folder (QA-1): neither holds it.
        std::fs::write(out.join("status"), "idle").unwrap();
        std::fs::write(out.join("state"), "blocked").unwrap();
        w.on_turn(turn_from("t3", &cwd, "third", false, "unresolved"))
            .await;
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

    // Prevents: a session its daemon forgot (`claude rm`, for a start with
    // other permission flags) resumed with no flag at all by a later turn
    // that asks what the old start recorded, once the start that was to
    // follow the forgetting did not happen (the turn stopped meanwhile):
    // Claude Code would run it without the worker's settings and the
    // recorded flag while the worker says it runs with them. The next
    // start passes every flag again (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_forgotten_for_a_start_that_never_came_starts_with_every_flag() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed) = (out.join("starts"), out.join("typed"));
        let settings = w.config.settings_file().to_string_lossy().into_owned();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || file(&typed).contains("first")).await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        w.end_turn("c1", "completed", json!({}), false).await;

        // Off: stopped, then forgotten by the daemon; the Stop comes while
        // it forgets, and nothing starts.
        std::fs::write(out.join("hold_rm"), "").unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the daemon forgets it", || out.join("removing").exists()).await;
        w.on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
            .await;
        std::fs::write(out.join("go_rm"), "").unwrap();
        eventually("the turn ends", || {
            crate::cli::worker::tests_support::turn_reports(&w)
                .iter()
                .any(|(t, _)| t == "t2")
        })
        .await;
        assert_eq!(lines(&starts).len(), 1, "{:?}", lines(&starts));
        assert!(!file(&typed).contains("second"));
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().map(|l| l.forgotten())),
            Some(Some(true))
        );

        // On again, as its first start recorded: every flag, not a resume
        // with none. The record says so on its own: the daemon's next
        // listing names the session in a row the lookup cannot read.
        std::fs::write(out.join("bad_row"), "").unwrap();
        w.on_turn(turn("t3", &cwd, "third", Some(true))).await;
        eventually("the third message", || file(&typed).contains("third")).await;
        assert_eq!(
            lines(&starts),
            [
                format!("--bg --settings {settings} --dangerously-skip-permissions"),
                format!(
                    "--bg --resume {UUID} --settings {settings} --dangerously-skip-permissions"
                ),
            ]
        );
        assert_eq!(
            w.with("c1", |s| s
                .launch
                .as_ref()
                .map(|l| (l.skip_permissions, l.forgotten()))),
            Some(Some((Some(true), false)))
        );
        w.stop();
    }

    // Prevents: a session the daemon no longer lists at all (it ended, and
    // the person ran `claude rm`) resumed with no flag by the next turn
    // that asks what its start recorded: no daemon keeps those options, and
    // Claude Code would run without the worker's settings and the flag. The
    // launch's one lookup (with ended sessions) says so, and it starts with
    // every flag; one it lists ended, or a row about it the lookup cannot
    // read, resumes as before, with no other call to the daemon (PR #2313
    // review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_the_daemon_no_longer_lists_starts_with_every_flag() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed, calls) = (out.join("starts"), out.join("typed"), out.join("calls"));
        let settings = w.config.settings_file().to_string_lossy().into_owned();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || file(&typed).contains("first")).await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        w.end_turn("c1", "completed", json!({}), false).await;
        // Claude Code ended each time: the daemon lists it ended, lists a
        // row about it the lookup cannot read, then does not list it.
        let plain = format!("--bg --resume {UUID}");
        let flagged =
            format!("--bg --resume {UUID} --settings {settings} --dangerously-skip-permissions");
        for (listed, turn_id, resumed) in [
            ("ended", "t2", &plain),
            ("unreadable", "t3", &plain),
            ("removed", "t4", &flagged),
        ] {
            w.set_pane("c1", None);
            std::fs::write(out.join("stopped"), "").unwrap();
            let _ = std::fs::remove_file(out.join("bad_row"));
            match listed {
                "unreadable" => std::fs::write(out.join("bad_row"), "").unwrap(),
                "removed" => std::fs::write(out.join("removed"), "").unwrap(),
                _ => {}
            }
            let (n, before) = (lines(&starts).len(), lines(&calls).len());
            w.on_turn(turn(turn_id, &cwd, turn_id, Some(true))).await;
            eventually("Claude Code starts again", || lines(&starts).len() == n + 1).await;
            assert_eq!(lines(&starts).last(), Some(resumed), "{listed}");
            // One question to the daemon before the start: the lookup.
            let made = lines(&calls)[before..].to_vec();
            let start = made.iter().position(|c| c.starts_with("--bg")).unwrap();
            let asked: Vec<&String> = made[..start]
                .iter()
                .filter(|c| c.starts_with("agents"))
                .collect();
            assert_eq!(asked, ["agents --json --all"], "{listed}: {made:?}");
            eventually("the message", || file(&typed).contains(turn_id)).await;
            w.end_turn("c1", "completed", json!({}), false).await;
        }
        w.stop();
    }

    // Prevents: a turn of an older harness (no setting in it) dropping the
    // flag its conversation's Claude Code ran with, and recording it off,
    // when Claude Code starts again with every flag (its daemon no longer
    // lists the session): the setting is kept, as the model and effort are.
    // A turn that turns it off still does (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_that_does_not_say_keeps_the_flag_its_session_ran_with() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed) = (out.join("starts"), out.join("typed"));
        let settings = w.config.settings_file().to_string_lossy().into_owned();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || file(&typed).contains("first")).await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        w.end_turn("c1", "completed", json!({}), false).await;
        let skip_recorded = || w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions));
        // Each time Claude Code ended, and its daemon no longer lists it.
        for (turn_id, skip, started, recorded) in [
            (
                "t2",
                None,
                format!(
                    "--bg --resume {UUID} --settings {settings} --dangerously-skip-permissions"
                ),
                Some(true),
            ),
            (
                "t3",
                Some(false),
                format!("--bg --resume {UUID} --settings {settings}"),
                Some(false),
            ),
            (
                "t4",
                None,
                format!("--bg --resume {UUID} --settings {settings}"),
                Some(false),
            ),
        ] {
            w.set_pane("c1", None);
            std::fs::write(out.join("stopped"), "").unwrap();
            std::fs::write(out.join("removed"), "").unwrap();
            let n = lines(&starts).len();
            w.on_turn(turn(turn_id, &cwd, turn_id, skip)).await;
            eventually("Claude Code starts again", || lines(&starts).len() == n + 1).await;
            assert_eq!(lines(&starts).last(), Some(&started), "{turn_id}");
            eventually("the message", || file(&typed).contains(turn_id)).await;
            assert_eq!(skip_recorded(), Some(recorded), "{turn_id}");
            w.end_turn("c1", "completed", json!({}), false).await;
        }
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

    // Prevents: the flag a turn that does not say keeps passed where
    // Claude Code's warning is not accepted (another account's folder, a
    // settings file put back): with nobody's consent to accept it, Claude
    // Code refuses it, and every later turn fails the same way. It starts
    // without the flag, as such a turn did before (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_kept_flag_goes_only_where_its_warning_is_accepted() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed) = (out.join("starts"), out.join("typed"));
        let settings = w.config.settings_file().to_string_lossy().into_owned();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || file(&typed).contains("first")).await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        w.end_turn("c1", "completed", json!({}), false).await;
        // The folder's acceptance is gone; Claude Code refuses the flag
        // there until it is accepted again.
        let accepted = root.join("claude-config/settings.json");
        assert!(warning_accepted(&root.join("claude-config")));
        std::fs::remove_file(&accepted).unwrap();
        std::fs::write(out.join("refuse"), "").unwrap();
        w.set_pane("c1", None);
        std::fs::write(out.join("stopped"), "").unwrap();
        std::fs::write(out.join("removed"), "").unwrap();
        w.on_turn(turn("t2", &cwd, "second", None)).await;
        eventually("the second message", || file(&typed).contains("second")).await;
        assert_eq!(
            lines(&starts).last(),
            Some(&format!("--bg --resume {UUID} --settings {settings}"))
        );
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(false))
        );
        assert!(!accepted.exists());
        w.stop();
    }

    // Prevents: a turn that does not say whether to skip permission prompts
    // (an older harness) taken for the person's consent, because the flag
    // Claude Code ran with came from `harness.claude_args` alone: Claude
    // Code's warning accepted for them and its acceptance written to their
    // settings when Claude Code starts again (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_that_does_not_say_consents_to_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[FLAG]);
        let out = root.join("out");
        let (starts, typed) = (out.join("starts"), out.join("typed"));
        w.on_turn(turn("t1", &cwd, "first", None)).await;
        eventually("the first message", || file(&typed).contains("first")).await;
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
        w.end_turn("c1", "completed", json!({}), false).await;
        // Claude Code ended, its daemon no longer lists it, and it shows
        // its warning as it starts again with every flag.
        w.set_pane("c1", None);
        std::fs::write(out.join("stopped"), "").unwrap();
        std::fs::write(out.join("removed"), "").unwrap();
        std::fs::write(out.join("warn"), "").unwrap();
        w.on_turn(turn("t2", &cwd, "second", None)).await;
        eventually("the turn fails", || failed(&w, "t2").is_some()).await;
        assert!(
            lines(&starts).last().unwrap().ends_with(FLAG),
            "{:?}",
            lines(&starts)
        );
        // Nothing accepted, nothing written to the person's settings.
        assert!(!out.join("accepted").exists());
        assert!(!root.join("claude-config/settings.json").exists());
        assert!(!file(&typed).contains("second"));

        // Accepted in that folder by hand, and shown all the same: still
        // nobody's to accept in Claude Code's terminal.
        std::fs::write(
            root.join("claude-config/settings.json"),
            format!("{{\"{ACCEPTED_KEY}\": true}}\n"),
        )
        .unwrap();
        w.set_pane("c1", None);
        std::fs::write(out.join("stopped"), "").unwrap();
        std::fs::write(out.join("removed"), "").unwrap();
        w.on_turn(turn("t3", &cwd, "third", None)).await;
        eventually("the turn fails", || failed(&w, "t3").is_some()).await;
        assert!(!out.join("accepted").exists());
        assert!(!file(&typed).contains("third"));
        w.stop();
    }

    /// A conversation whose Claude Code (the fake's) runs with the flag:
    /// its first turn typed, its transcript on disk.
    async fn running_with_the_flag(
        root: &Path,
    ) -> (std::sync::Arc<crate::cli::worker::Worker>, PathBuf, PathBuf) {
        let cwd = work(root);
        let w = fake_worker(root, &[]);
        let out = root.join("out");
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the first message", || {
            file(&out.join("typed")).contains("first")
        })
        .await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        (w, cwd, out)
    }

    // Prevents: Claude Code coming back in a removed rule's mode (QA-4): a
    // plain resume restores it (the daemon's saved `--permission-mode`, else
    // the transcript, on 2.1.348), so the start after a removed mode rule
    // has the daemon forget the session and passes the mode the remaining
    // rules give, under the same id; with the skip setting on, the skip
    // flag alone (Claude Code runs in bypass, and the rules screen says so).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_removed_mode_rule_restarts_claude_code_in_the_mode_the_rules_give() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let settings = w.config.settings_file().to_string_lossy().into_owned();
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"permissions":{"defaultMode":"manual"}}"#,
        )
        .unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(false))).await;
        eventually("the first message", || {
            file(&out.join("typed")).contains("first")
        })
        .await;
        let transcript = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        // What the rules restart leaves: the session stopped, the mark set.
        let removed = |w: &crate::cli::worker::Worker| {
            std::fs::write(out.join("stopped"), "").unwrap();
            w.with("c1", |s| s.launch.as_mut().unwrap().mode_reset = true);
        };
        removed(&w);
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || {
            file(&out.join("typed")).contains("second")
        })
        .await;
        assert_eq!(
            lines(&out.join("starts"))[1],
            format!("--bg --resume {UUID} --settings {settings} --permission-mode manual")
        );
        let calls = lines(&out.join("calls"));
        let at = |what: &str| calls.iter().rposition(|c| c == what);
        assert!(
            at("rm 0b1c2d3e").expect("forgotten") < at(&lines(&out.join("starts"))[1]).unwrap(),
            "{calls:?}"
        );
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().map(|l| l.mode_reset)),
            Some(Some(false))
        );
        assert_eq!(
            w.with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .as_deref(),
            Some(UUID)
        );
        // Once done, the next turns resume it as it is.
        w.on_turn(turn("t3", &cwd, "third", Some(false))).await;
        eventually("the third message", || {
            file(&out.join("typed")).contains("third")
        })
        .await;
        assert_eq!(started(&out), 2);

        // With the skip setting on: the skip flag, no mode beside it.
        removed(&w);
        w.on_turn(turn("t4", &cwd, "fourth", Some(true))).await;
        eventually("the fourth message", || {
            file(&out.join("typed")).contains("fourth")
        })
        .await;
        let last = lines(&out.join("starts")).pop().unwrap();
        assert_eq!(
            last,
            format!("--bg --resume {UUID} --settings {settings} {FLAG}")
        );
        assert_eq!(
            w.permissions_list("c1").unwrap()["mode"],
            "bypassPermissions"
        );
        w.stop();
    }

    fn started(out: &Path) -> usize {
        lines(&out.join("starts")).len()
    }

    fn called(out: &Path, what: &str) -> bool {
        lines(&out.join("calls"))
            .iter()
            .any(|c| c.starts_with(what))
    }

    // Prevents: a launch that chooses "Yes, I accept" for ever when Claude
    // Code's warning comes back after each Enter.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bypass_warning_that_stays_fails_the_turn_after_two_accepts() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        std::fs::write(out.join("warn"), "").unwrap();
        std::fs::write(out.join("stuck"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the turn fails", || failed(&w, "t1").is_some()).await;
        let report = failed(&w, "t1").unwrap();
        assert_eq!(report["failure"]["code"], REFUSED_CODE);
        let reason = report["reason"].as_str().unwrap();
        assert!(
            reason.contains("kept showing its Bypass Permissions warning"),
            "{reason}"
        );
        assert!(!reason.contains("claude attach"), "{reason}");
        assert!(!reason.contains("terminal"), "{reason}");
        let presses = lines(&out.join("calls"))
            .iter()
            .filter(|c| c.as_str() == "pressed Yes, I accept")
            .count();
        assert_eq!(presses, ACCEPTS as usize);
        assert!(file(&out.join("typed")).is_empty());
        w.stop();
    }

    // Prevents: a restart that cuts a running sub-agent or a Claude Code
    // waiting on the person; a hold the Chat is never told about, or told
    // at every turn; and a sub-agent that stopped writing (its end missed)
    // holding the restart for ever.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_running_sub_agent_or_a_busy_claude_code_holds_the_restart() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (w, cwd, out) = running_with_the_flag(&root).await;
        let held = |w: &crate::cli::worker::Worker| {
            crate::cli::worker::tests_support::calls(w)
                .into_iter()
                .filter(|(f, p)| {
                    f == "session::append"
                        && p["custom"]["data"]["message"] == crate::cli::turns::RESTART_HELD
                })
                .count()
        };
        // A sub-agent (Agent tool) runs in the background, writing.
        let transcript = root.join("agent-a1.jsonl");
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        let mut child = crate::cli::sess::Sess::new("c1_a1", &cwd.to_string_lossy());
        child.parent = Some("c1".into());
        child.agent_id = Some("a1".into());
        child.ready = true;
        child.file = Some(transcript.clone());
        w.world().sessions.insert("c1_a1".into(), child);
        w.with("c1", |s| s.children.push(("a1".into(), "c1_a1".into())));
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || {
            file(&out.join("typed")).contains("second")
        })
        .await;
        assert_eq!(started(&out), 1);
        assert!(!called(&out, "stop"));
        assert_eq!(held(&w), 1, "the Chat is told the restart waits");
        // Waiting on a dialog: held too, and not told again.
        w.with("c1_a1", |c| c.done = true);
        std::fs::write(out.join("status"), "waiting").unwrap();
        w.on_turn(turn("t3", &cwd, "third", Some(false))).await;
        eventually("the third message", || {
            file(&out.join("typed")).contains("third")
        })
        .await;
        assert_eq!(started(&out), 1);
        assert!(!called(&out, "stop"));
        assert_eq!(held(&w), 1);
        // A sub-agent quiet for longer than SUBAGENT_QUIET_MS no longer
        // holds it: the next idle turn restarts it, without the flag.
        w.with("c1_a1", |c| c.done = false);
        let quiet = std::time::SystemTime::now()
            - std::time::Duration::from_millis(crate::cli::folder::SUBAGENT_QUIET_MS + 60_000);
        std::fs::File::options()
            .write(true)
            .open(&transcript)
            .unwrap()
            .set_modified(quiet)
            .unwrap();
        assert_eq!(w.running_subagents("c1"), 0);
        std::fs::write(out.join("status"), "idle").unwrap();
        w.on_turn(turn("t4", &cwd, "fourth", Some(false))).await;
        eventually("the fourth message", || {
            file(&out.join("typed")).contains("fourth")
        })
        .await;
        assert_eq!(started(&out), 2);
        assert!(!lines(&out.join("starts"))[1].contains(FLAG));
        // Restarted: a later hold is told again.
        assert_eq!(w.with("c1", |s| s.restart_held_told), Some(false));
        w.stop();
    }

    // Prevents: a copy started (and the old session forgotten) beside a
    // session whose stop failed and that may still run: the conversation
    // would go on twice.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_that_fails_leaves_the_session_running_and_the_restart_pending() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (w, cwd, out) = running_with_the_flag(&root).await;
        std::fs::write(out.join("stop-fails"), "").unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || {
            file(&out.join("typed")).contains("second")
        })
        .await;
        assert!(called(&out, "stop"));
        assert_eq!(started(&out), 1);
        assert!(!called(&out, "rm"));
        assert!(failed(&w, "t2").is_none());
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(true))
        );
        // Stopped at a later idle turn: restarted then.
        std::fs::remove_file(out.join("stop-fails")).unwrap();
        w.on_turn(turn("t3", &cwd, "third", Some(false))).await;
        eventually("the third message", || {
            file(&out.join("typed")).contains("third")
        })
        .await;
        assert_eq!(started(&out), 2);
        assert_eq!(
            w.with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
            Some(Some(false))
        );
        w.stop();
    }

    // Prevents: `claude rm` deleting the worktree a session entered (its job
    // records it) to restart it under the same id: it continues as a copy.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_with_a_worktree_of_its_own_is_never_removed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (w, cwd, out) = running_with_the_flag(&root).await;
        let job = root.join("claude-config/jobs/0b1c2d3e/state.json");
        std::fs::create_dir_all(job.parent().unwrap()).unwrap();
        let cwd_text = cwd.to_string_lossy();
        std::fs::write(
            &job,
            json!({
                "cwd": cwd_text,
                "worktreePath": format!("{cwd_text}/.claude/worktrees/iso1"),
                "worktreeBranch": "worktree-iso1",
            })
            .to_string(),
        )
        .unwrap();
        w.on_turn(turn("t2", &cwd, "second", Some(false))).await;
        eventually("the second message", || {
            file(&out.join("typed")).contains("second")
        })
        .await;
        assert!(called(&out, "stop"));
        assert!(!called(&out, "rm"), "{:?}", lines(&out.join("calls")));
        // Resumed with the new flags: Claude Code starts a copy of it.
        assert_eq!(started(&out), 2);
        assert!(
            lines(&out.join("starts"))[1].starts_with(&format!("--bg --resume {UUID} --settings"))
        );
        w.stop();
    }

    // Prevents: a session that ends while its screen quotes a refusal of the
    // flag failing a turn that never wanted it with the setting's code; and
    // the refusal of a flag only harness.claude_args add told as the Chat's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refusal_is_the_turns_reason_only_when_the_turn_wanted_the_flag() {
        for skip in [None, Some(false)] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path().canonicalize().unwrap();
            let cwd = work(&root);
            let w = fake_worker(&root, &[]);
            let out = root.join("out");
            std::fs::write(out.join("die"), "").unwrap();
            w.on_turn(turn("t1", &cwd, "first", skip)).await;
            eventually("the turn fails", || failed(&w, "t1").is_some()).await;
            let report = failed(&w, "t1").unwrap();
            assert_ne!(report["failure"]["code"], REFUSED_CODE, "{report}");
            let reason = report["reason"].as_str().unwrap();
            assert!(
                reason.contains("ended before it showed its prompt"),
                "{reason}"
            );
            w.stop();
        }
        // Asked in the Chat: the refusal is the reason, with its code.
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        std::fs::write(out.join("die"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
        eventually("the turn fails", || failed(&w, "t1").is_some()).await;
        let report = failed(&w, "t1").unwrap();
        assert_eq!(report["failure"]["code"], REFUSED_CODE, "{report}");
        assert!(
            report["reason"].as_str().unwrap().contains("root/sudo"),
            "{report}"
        );
        w.stop();
        // Only harness.claude_args add it, and Claude Code refuses it at
        // `--bg`: a failed start that says what to do with them.
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[FLAG]);
        let out = root.join("out");
        std::fs::write(out.join("refuse"), "").unwrap();
        w.on_turn(turn("t1", &cwd, "first", Some(false))).await;
        eventually("the turn fails", || failed(&w, "t1").is_some()).await;
        let report = failed(&w, "t1").unwrap();
        assert_ne!(report["failure"]["code"], REFUSED_CODE, "{report}");
        let reason = report["reason"].as_str().unwrap();
        assert!(reason.contains("which harness.claude_args add"), "{reason}");
        assert!(
            reason.contains("Turn on Skip permission prompts"),
            "{reason}"
        );
        assert!(!reason.contains("terminal"), "{reason}");
        assert!(
            !reason.contains("Turn off Skip permission prompts"),
            "{reason}"
        );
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
