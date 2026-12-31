//! Claude Code's hooks, as the worker uses them to bring the terminal's
//! dialogs into the Chat.
//!
//! Each background session the worker starts gets `--settings <file>` with
//! three hooks (merged with the person's own settings, which stay untouched):
//!
//! - PreToolUse on AskUserQuestion: the worker opens the questions as a Chat
//!   question card and answers the hook with the person's choices in
//!   `updatedInput.answers`, so Claude Code skips its own dialog.
//! - PermissionRequest: a permission the terminal would ask for becomes a
//!   security card (allow, deny).
//! - UserPromptSubmit: Claude Code runs it for every prompt, the
//!   `<task-notification>` it hands the model when a background task ends
//!   included (between two steps of a running turn, too). When the person
//!   stopped that task from the Chat, the worker answers with
//!   `additionalContext` saying so: the notification itself reads as a
//!   failure ("failed with exit code 144", the stop's SIGTERM). The note
//!   reaches the model only, never the screen. So does what was said aloud in
//!   the conversation and Claude Code has not read (`turns.rs` `keep_said`),
//!   with the person's next message.
//!
//! The same file carries the stream proxy and the engine's address
//! (`III_URL`, for the `iii` tool) in its `env` block. A background
//! session runs under Claude Code's daemon, whose environment is the one of
//! whoever started the daemon, not the one of each `claude --bg`: what a
//! session needs from the worker has to come through its settings.
//!
//! So does which conversation it is, in a file of its own (`settings.rs`).
//!
//! - PreToolUse on every tool (`--gate`): a call a conversation rule the
//!   person removed in the Chat would still allow (Claude Code keeps session
//!   rules in memory until the session restarts) is answered
//!   `permissionDecision: "ask"`, so Claude Code asks again. Then iii's hooks
//!   are asked (`iii_hooks.rs`), which may refuse the call; every other
//!   call gets no answer, and Claude Code goes on as it would.
//!
//! The hook command is this binary (`provider-claude-code hook --socket <path>`). It
//! talks to the worker over a Unix socket in the worker's state folder, one
//! JSON line each way; an empty line means "ask in the terminal".

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::Notify;

use crate::cli::iii_hooks::{CHAT, HOOKS_ANSWER, WAITING_GATE_TIMEOUT_S, WAITS, known_file};

/// A path as one single-quoted shell word.
fn shell_word(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// What the stream proxy needs in `claude`'s environment.
pub struct ProxyEnv {
    pub url: String,
    pub ca_crt: PathBuf,
}

/// Seconds Claude Code gives the UserPromptSubmit hook before it goes on
/// without it.
const PROMPT_HOOK_TIMEOUT_S: u64 = 10;
/// Set for the gate's command together with its timeout: it has the time to
/// wait for iii's hooks. A session started before has neither. An
/// environment variable, which an older binary passes over; one that does not
/// know a flag ends with code 2, and Claude Code blocks the call.
const GATE_WAITS: &str = "III_GATE_WAITS";
/// The key the gate's events carry, so the worker tells them from the
/// AskUserQuestion hook's.
pub const GATE: &str = "iii_gate";
/// The key the gate's events of a conversation with limits carry, so the
/// worker knows of the limits though it lost the conversation (`limited.rs`).
pub const LIMITED: &str = "iii_limited";
/// The answer to one of those that Claude Code's own rules judge: an answer
/// all the same, which an older worker behind the socket doesn't give. Claude
/// Code takes no decision from it.
const NOTHING: &str = "{}";

/// The settings every background session starts with, of no conversation in
/// particular ([`for_conversation`] says which).
pub fn settings(
    exe: &Path,
    socket: Option<&Path>,
    proxy: Option<&ProxyEnv>,
    engine_url: Option<&str>,
) -> Value {
    let mut settings = serde_json::Map::new();
    let mut env = json!({});
    if let Some(proxy) = proxy {
        let no_proxy = "localhost,127.0.0.1,::1";
        env = json!({
            "HTTPS_PROXY": proxy.url,
            "https_proxy": proxy.url,
            "NO_PROXY": no_proxy,
            "no_proxy": no_proxy,
            "NODE_EXTRA_CA_CERTS": proxy.ca_crt.to_string_lossy(),
        });
    }
    if let Some(url) = engine_url {
        env["III_URL"] = json!(url);
    }
    settings.insert("env".into(), env);
    if let Some(socket) = socket {
        let command = format!(
            "{} hook --socket {}",
            shell_word(&exe.to_string_lossy()),
            shell_word(&socket.to_string_lossy())
        );
        let hook = json!({ "type": "command", "command": command, "timeout": 86_400 });
        // A prompt waits for its hook: this one answers at once, or not at all.
        let prompt_hook =
            json!({ "type": "command", "command": command, "timeout": PROMPT_HOOK_TIMEOUT_S });
        let gate = json!({ "type": "command", "command": format!("{GATE_WAITS}=1 {command} --gate"), "timeout": WAITING_GATE_TIMEOUT_S });
        settings.insert(
            "hooks".into(),
            json!({
                "PreToolUse": [
                    { "matcher": "AskUserQuestion", "hooks": [hook] },
                    { "matcher": "*", "hooks": [gate] },
                ],
                "PermissionRequest": [{ "matcher": "*", "hooks": [hook] }],
                "UserPromptSubmit": [{ "hooks": [prompt_hook] }],
            }),
        );
    }
    let mut settings = Value::Object(settings);
    for_conversation(&mut settings, "", "");
    settings
}

/// `settings` for the conversation `session_id` of the harness `harness_id`:
/// what its shell has as `III_SESSION_ID` and `III_HARNESS_ID`.
pub fn for_conversation(settings: &mut Value, session_id: &str, harness_id: &str) {
    settings["env"]["III_SESSION_ID"] = json!(session_id);
    settings["env"]["III_HARNESS_ID"] = json!(harness_id);
}

/// What the Chat says of a conversation whose hooks the person turned off.
pub const TURNED_OFF: &str =
    "Hooks are off in your Claude Code settings, so iii's hooks don't run in this conversation.";

/// Keeps the worker's hooks in `settings` on in the folder `cwd`, whatever
/// the folder's settings say (`disableAllHooks`): these settings come before
/// theirs. Not when the person turned hooks off in their own settings, in
/// Claude Code's folder `config_dir`: `false` here would run every other hook
/// too, so theirs count as Claude Code reads them, with its `args`. Answers
/// whether hooks are off for that.
pub fn keep_on(settings: &mut Value, config_dir: &Path, cwd: &Path, args: &[String]) -> bool {
    if settings["hooks"].is_null() {
        return false;
    }
    let off = |source: &str, file: &Path| {
        let read =
            crate::cli::settings::reads(args, source).then(|| std::fs::read(file).ok())??;
        let read: Value = serde_json::from_slice(&read).ok()?;
        read["disableAllHooks"].as_bool()
    };
    if off("user", &config_dir.join("settings.json")) != Some(true) {
        settings["disableAllHooks"] = json!(false);
        return false;
    }
    // A folder that turns them on again comes before the person's. Claude
    // Code takes the local file from the main checkout, the other from the
    // folder itself (tried with 2.1.358).
    let local = crate::cli::check::local_folders(cwd);
    let local = local.last().map_or(cwd, |folder| folder.as_path());
    let folders = off("local", &local.join(".claude/settings.local.json"));
    folders.or_else(|| off("project", &cwd.join(".claude/settings.json"))) != Some(false)
}

/// Writes a settings file, readable by its owner only, also when somebody
/// had opened it to others. One that says the same already, and is so, is
/// left alone. Another is renamed over it, never half
/// written: a session its daemon starts just then would have no hooks, so no
/// permission gate. One that runs reads neither (Claude Code 2.1.357 doesn't
/// watch the file of `--settings`, renamed over or written in place).
pub fn write_settings(file: &Path, settings: &Value) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let text = format!("{}\n", serde_json::to_string_pretty(settings)?);
    let private = std::fs::symlink_metadata(file)
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o777 == 0o600);
    if private && std::fs::read(file).is_ok_and(|now| now == text.as_bytes()) {
        return Ok(());
    }
    let write = || crate::cli::rules::write_atomic_private(file, text.as_bytes());
    match write() {
        // Its temporary file went before the rename: another worker's boot
        // may have taken it for one a crash left.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => write(),
        written => written,
    }
    .with_context(|| format!("writing {}", file.display()))
}

/// Writes `bytes` to `file`, readable by its owner only.
pub fn write_private(file: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
        .with_context(|| format!("writing {}", file.display()))?;
    f.write_all(bytes)?;
    Ok(())
}

/// Set when the hook command goes away (Claude Code interrupted the tool).
#[derive(Clone, Default)]
pub struct Abort(Arc<(AtomicBool, Notify)>, Arc<Notify>);

impl Abort {
    pub fn aborted(&self) -> bool {
        self.0.0.load(Ordering::SeqCst)
    }
    pub fn fire(&self) {
        self.0.0.store(true, Ordering::SeqCst);
        self.0.1.notify_waiters();
    }
    /// Tell the hook command that the answer takes longer than the gate's
    /// own does ([`GATE_ANSWER`]).
    pub fn wait_longer(&self) {
        self.1.notify_one();
    }
    /// Resolves once aborted.
    pub async fn wait(&self) {
        loop {
            let notified = self.0.1.notified();
            if self.aborted() {
                return;
            }
            notified.await;
        }
    }
}

pub type OnHook = Arc<dyn Fn(Value, Abort) -> futures_lite::BoxFuture<Option<Value>> + Send + Sync>;

/// Boxed futures without another dependency.
pub mod futures_lite {
    pub type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;
}

/// Serves the hook command on `socket`. `on_hook(event, abort)` answers the
/// JSON Claude Code reads (or None for nothing); `abort` fires when the hook
/// command goes away.
pub fn start_server(socket: &Path, on_hook: OnHook) -> Result<()> {
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)
        .with_context(|| format!("binding the hook socket {}", socket.display()))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    }
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let on_hook = on_hook.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut reader = BufReader::new(read);
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    let _ = write.write_all(b"\n").await;
                    return;
                };
                let limited = event[LIMITED] == true;
                let abort = Abort::default();
                // The hook command keeps its side open while it waits: anything
                // read now (an end of file) means it went away.
                let watcher = {
                    let abort = abort.clone();
                    tokio::spawn(async move {
                        let mut byte = [0u8; 1];
                        let _ = reader.read(&mut byte).await;
                        abort.fire();
                    })
                };
                let answer = on_hook(event, abort.clone());
                tokio::pin!(answer);
                let answer = tokio::select! {
                    biased;
                    answer = &mut answer => answer,
                    () = abort.1.notified() => {
                        let _ = write.write_all(WAIT_LINE.as_bytes()).await;
                        answer.await
                    }
                };
                watcher.abort();
                if abort.aborted() {
                    return;
                }
                let mut text = answer
                    .map(|a| serde_json::to_string(&a).unwrap_or_default())
                    .unwrap_or_default();
                if text.is_empty() && limited {
                    text.push_str(NOTHING);
                }
                text.push('\n');
                let _ = write.write_all(text.as_bytes()).await;
                let _ = write.shutdown().await;
            });
        }
    });
    Ok(())
}

/// Where the hook command puts the id it draws for its event: the same in
/// every retry, so a worker that restarted finds the card already open for
/// it. Claude Code's own `tool_use_id` is missing from some events
/// (PermissionRequest).
pub const REQUEST_ID: &str = "iii_request_id";

/// The line that says the answer takes longer, before the answer's own.
const WAIT_LINE: &str = "{\"iii_wait\":true}\n";

fn with_request_id(
    input: &str,
    gate: bool,
    limited: bool,
    waits: bool,
    chat: Option<&str>,
) -> String {
    match serde_json::from_str::<Value>(input) {
        Ok(Value::Object(mut event)) => {
            event.insert(
                REQUEST_ID.into(),
                Value::String(crate::cli::util::random_hex(12)),
            );
            if gate {
                event.insert(GATE.into(), Value::Bool(true));
                event.insert(WAITS.into(), Value::Bool(waits));
                if let Some(chat) = chat {
                    event.insert(CHAT.into(), Value::String(chat.to_string()));
                }
            }
            if limited {
                event.insert(LIMITED.into(), Value::Bool(true));
            }
            serde_json::to_string(&Value::Object(event)).unwrap_or_else(|_| input.to_string())
        }
        _ => input.to_string(),
    }
}

/// A UserPromptSubmit event.
fn is_prompt_event(input: &str) -> bool {
    serde_json::from_str::<Value>(input)
        .is_ok_and(|event| event["hook_event_name"] == "UserPromptSubmit")
}

/// Whether the hook command waits through a worker restart for `input`:
/// not for a prompt (what its hook adds is a note, not an answer someone
/// waits for) and not for the gate (every tool call passes it).
fn held(input: &str, gate: bool) -> bool {
    !gate && !is_prompt_event(input)
}

const RETRY_FOR: Duration = Duration::from_secs(90);
const RETRY_EVERY: Duration = Duration::from_secs(1);

enum Try {
    Answer(String),
    /// Connected, then the worker went away before answering.
    Dropped,
    Unreachable,
}

/// How long the gate waits for the worker's answer, well inside its hook's
/// timeout: past it, the files the worker left answer. A worker that asks
/// iii's hooks says so first, and gets [`HOOKS_ANSWER`].
const GATE_ANSWER: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 3_000 });

fn post(socket: &Path, input: &str, wait: Option<Duration>) -> Try {
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) else {
        return Try::Unreachable;
    };
    if wait.is_some()
        && (stream.set_read_timeout(wait).is_err() || stream.set_write_timeout(wait).is_err())
    {
        return Try::Dropped;
    }
    let mut line = input.trim_end().replace('\n', " ");
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() {
        return Try::Dropped;
    }
    // The answer's line, not the end of the stream: a worker slow to close
    // it does not hold the gate past its deadline.
    let mut out = String::new();
    let mut reader = std::io::BufReader::new(&stream);
    let _ = std::io::BufRead::read_line(&mut reader, &mut out);
    if out == WAIT_LINE {
        out.clear();
        if wait.is_none() || stream.set_read_timeout(Some(HOOKS_ANSWER)).is_ok() {
            let _ = std::io::BufRead::read_line(&mut reader, &mut out);
        }
    }
    match out.strip_suffix('\n') {
        Some(answer) => Try::Answer(answer.to_string()),
        None => Try::Dropped,
    }
}

/// The `hook` subcommand. Without the worker (no socket, a refused
/// connection) it prints nothing, and Claude Code asks in the terminal. When
/// the worker goes away while a card is open (a restart), it asks again for a
/// while: the new worker picks the open card up. The gate (`gate`) never
/// waits for a restart: what the worker left beside its socket answers, and a
/// command of a conversation with limits (`limited`) is asked about, or
/// refused when it can't be read.
pub async fn run_hook_command(socket: &Path, gate: bool, limited: bool) {
    let mut input = String::new();
    let read = std::io::stdin().read_to_string(&mut input).is_ok();
    if !limited && (!read || input.trim().is_empty()) {
        return;
    }
    let socket = socket.to_path_buf();
    let waits = std::env::var_os(GATE_WAITS).is_some();
    // Which chat its settings file is of ([`for_conversation`]). A Claude Code
    // the person starts has no gate, whatever its environment says.
    let chat = std::env::var("III_SESSION_ID").ok();
    let chat = chat.filter(|chat| !chat.is_empty());
    let answer = tokio::task::spawn_blocking(move || {
        hook_answer(&socket, &input, gate, limited, waits, chat.as_deref())
    })
    .await
    .unwrap_or_else(|_| match limited {
        true => crate::cli::limited::refused().to_string(),
        false => String::new(),
    });
    if !answer.trim().is_empty() {
        let mut out = std::io::stdout();
        let _ = out.write_all(answer.as_bytes());
        let _ = out.flush();
    }
}

/// What the hook command prints for the event `event` (`gate`: the
/// PreToolUse gate; `limited`: of a conversation with limits; `waits`: it has
/// the time to wait for iii's hooks).
fn hook_answer(
    socket: &Path,
    event: &str,
    gate: bool,
    limited: bool,
    waits: bool,
    chat: Option<&str>,
) -> String {
    if limited && let Some(refused) = crate::cli::limited::unread(event) {
        return refused.to_string();
    }
    let held = held(event, gate);
    let input = with_request_id(event, gate, limited, waits, chat);
    let wait = gate.then_some(GATE_ANSWER);
    let mut result = post(socket, &input, wait);
    // Only a worker that took the event and then went away is waited
    // for; while it restarts, its socket refuses connections for a moment.
    if held && matches!(result, Try::Dropped) {
        let until = Instant::now() + RETRY_FOR;
        while !matches!(result, Try::Answer(_)) && Instant::now() < until {
            std::thread::sleep(RETRY_EVERY);
            result = post(socket, &input, wait);
        }
    }
    match result {
        // A worker that knows nothing of limits says nothing of them.
        Try::Answer(answer) if !limited || !answer.trim().is_empty() => answer,
        // The worker away, or too slow for the gate's deadline: a call a
        // removed rule would still allow asks, and any command of a
        // conversation with limits.
        _ if gate => {
            let answer = gate_offline(socket, chat, event);
            if answer.is_empty() && limited {
                return serde_json::from_str(event)
                    .ok()
                    .and_then(|event| crate::cli::limited::unanswered(&event))
                    .map(|answer| answer.to_string())
                    .unwrap_or_default();
            }
            answer
        }
        _ => String::new(),
    }
}

/// The gate's answer while the worker does not answer, from what it left
/// beside `socket`: a refusal in a chat of iii's whose hooks have to agree, or
/// may have to
/// ([`crate::cli::iii_hooks::offline`]), else an ask for a call a removed
/// rule covers ([`crate::cli::rules::gate_file`]); nothing for any other call.
fn gate_offline(socket: &Path, chat: Option<&str>, event: &str) -> String {
    let Ok(event) = serde_json::from_str::<Value>(event) else {
        return String::new();
    };
    let removed = || {
        let bytes = std::fs::read(crate::cli::rules::gate_file(socket)).ok()?;
        let removing = serde_json::from_slice::<Value>(&bytes).ok()?;
        crate::cli::rules::gate_offline(&removing, &event)
    };
    crate::cli::iii_hooks::offline(&known_file(socket), chat, &event)
        .or_else(removed)
        .map(|answer| answer.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The harness has said that no hook has to agree in the chat `c1`.
    fn no_hook_has_to_agree(socket: &Path) {
        std::fs::write(known_file(socket), r#"{"c1":false}"#).unwrap();
    }

    // Prevents: an older worker behind the socket, or an event that can't be
    // read, letting a command of a conversation with limits run.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_worker_that_says_nothing_of_limits_is_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        no_hook_has_to_agree(&socket);
        let event =
            json!({ "session_id": "u1", "tool_name": "Bash", "tool_input": { "command": "ls" } });
        let ask = async |event: String, limited: bool| {
            let socket = socket.clone();
            tokio::task::spawn_blocking(move || {
                hook_answer(&socket, &event, true, limited, true, Some("c1"))
            })
            .await
            .unwrap()
        };
        // An older one: an empty line for every call it has nothing against.
        let older = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let answers = std::thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = older.accept().unwrap();
                let mut line = String::new();
                std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line)
                    .unwrap();
                (&stream).write_all(b"\n").unwrap();
            }
        });
        assert!(ask(event.to_string(), true).await.contains("\"ask\""));
        assert_eq!(ask(event.to_string(), false).await, "");
        answers.join().unwrap();
        // This one says that Claude Code's own rules judge it.
        let on_hook: OnHook = Arc::new(|_, _| Box::pin(async { None }));
        start_server(&socket, on_hook).unwrap();
        assert_eq!(ask(event.to_string(), true).await, NOTHING);
        assert_eq!(ask(event.to_string(), false).await, "");
        for event in ["", "{", "[1]"] {
            let answer = ask(event.into(), true).await;
            assert!(answer.contains("\"deny\""), "{event}: {answer}");
        }
    }

    // Prevents: a command of a conversation with limits running while no
    // worker is there to ask about it.
    #[test]
    fn with_no_worker_a_shell_command_of_a_conversation_with_limits_asks() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        no_hook_has_to_agree(&socket);
        let call = |tool: &str| {
            json!({ "session_id": "u1", "tool_name": tool, "tool_input": { "command": "ls" } })
                .to_string()
        };
        for tool in ["Bash", "Monitor"] {
            let answer = hook_answer(&socket, &call(tool), true, true, true, Some("c1"));
            let answer: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer["hookSpecificOutput"]["permissionDecision"], "ask");
            assert_eq!(
                hook_answer(&socket, &call(tool), true, false, true, Some("c1")),
                ""
            );
        }
        assert_eq!(
            hook_answer(&socket, &call("Read"), true, true, true, Some("c1")),
            ""
        );
        // One that takes the call and never answers.
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let silent = std::thread::spawn(move || {
            let taken = listener.accept();
            std::thread::sleep(Duration::from_secs(1));
            drop(taken);
        });
        let answer = hook_answer(&socket, &call("Bash"), true, true, true, Some("c1"));
        assert!(answer.contains("\"ask\""), "{answer}");
        silent.join().unwrap();
    }

    // Prevents: an answer given, then its connection left open, held until
    // the worker closed it (the gate past its hook's timeout) (PR #2225
    // review).
    #[test]
    fn the_answer_is_read_without_waiting_for_the_connection_to_close() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let hold = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&conn), &mut line).unwrap();
            conn.write_all(b"{\"ok\":1}\n").unwrap();
            std::thread::sleep(Duration::from_secs(2));
            drop(conn);
        });
        let started = Instant::now();
        let answer = post(&socket, r#"{"n":1}"#, None);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert!(matches!(answer, Try::Answer(ref a) if a == r#"{"ok":1}"#));
        hold.join().unwrap();
    }

    // Prevents: a worker that takes the gate's event and does not answer
    // holding the gate past its hook's timeout (Claude Code then goes on
    // with no answer, and a removed rule allows) (PR #2225 review).
    #[test]
    fn a_gate_the_worker_does_not_answer_in_time_asks_from_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        no_hook_has_to_agree(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let hold = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_secs(2));
            drop(conn);
        });
        std::fs::write(
            crate::cli::rules::gate_file(&socket),
            serde_json::json!({ "u1": [{ "text": "Bash(make *)", "entries": [
                { "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "make *" }], "behavior": "allow" },
            ] }] })
            .to_string(),
        )
        .unwrap();
        let event = serde_json::json!({
            "hook_event_name": "PreToolUse", "session_id": "u1", "cwd": "/w",
            "tool_name": "Bash", "tool_input": { "command": "make all" },
        })
        .to_string();
        let started = Instant::now();
        let answer = hook_answer(&socket, &event, true, false, true, Some("c1"));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        let asked: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
        hold.join().unwrap();
    }

    // Prevents: a removed conversation rule allowing calls without a
    // question while the worker is away (Claude Code holds it until it
    // restarts; the gate had no answer then), or the gate asking for every
    // call of every session during an outage (PR #2225 review).
    #[tokio::test]
    async fn the_gate_asks_for_removed_rules_while_the_worker_is_away() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        no_hook_has_to_agree(&socket);
        let event = |session: &str, command: &str| {
            serde_json::json!({
                "hook_event_name": "PreToolUse", "session_id": session, "cwd": "/w",
                "tool_name": "Bash", "tool_input": { "command": command },
            })
            .to_string()
        };
        let file = crate::cli::rules::gate_file(&socket);
        assert_eq!(
            gate_offline(&socket, Some("c1"), &event("u1", "make all")),
            ""
        );
        std::fs::write(
            &file,
            serde_json::json!({ "u1": [{ "text": "Bash(make *)", "entries": [
                { "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "make *" }], "behavior": "allow" },
            ] }] })
            .to_string(),
        )
        .unwrap();
        let asked: serde_json::Value =
            serde_json::from_str(&gate_offline(&socket, Some("c1"), &event("u1", "make all")))
                .unwrap();
        assert_eq!(asked["hookSpecificOutput"]["permissionDecision"], "ask");
        assert_eq!(
            gate_offline(&socket, Some("c1"), &event("u1", "npm test")),
            ""
        );
        assert_eq!(
            gate_offline(&socket, Some("c1"), &event("u2", "make all")),
            ""
        );
    }

    // Prevents: a hook of iii that thinks longer than the gate's own three
    // seconds being cut short, and a session whose gate has only five in all
    // waiting for it.
    #[tokio::test]
    async fn the_gate_waits_longer_once_the_worker_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hook.sock");
        no_hook_has_to_agree(&socket);
        let on_hook: OnHook = Arc::new(|event, abort| {
            Box::pin(async move {
                if event[WAITS] == true {
                    abort.wait_longer();
                }
                tokio::time::sleep(GATE_ANSWER * 3).await;
                Some(json!({ "late": true }))
            })
        });
        start_server(&socket, on_hook).unwrap();
        let ask = |waits: bool| {
            let socket = socket.clone();
            let ask = move || {
                hook_answer(
                    &socket,
                    r#"{"tool_name":"Bash"}"#,
                    true,
                    false,
                    waits,
                    Some("c1"),
                )
            };
            tokio::task::spawn_blocking(ask)
        };
        assert_eq!(ask(true).await.unwrap(), r#"{"late":true}"#);
        assert_eq!(ask(false).await.unwrap(), "");
    }

    // Prevents: a project's `disableAllHooks` turning off the hooks iii adds,
    // and a person who turned hooks off getting every hook back.
    #[test]
    fn the_hooks_stay_on_but_for_a_person_who_turned_them_off() {
        let with_hooks = || settings(Path::new("/w"), Some(Path::new("/s")), None, None);
        // The person's settings, the folder's, its local ones; whether the
        // worker says `false`, and whether hooks are off.
        for (person, folder, local, kept_on, off) in [
            (None, None, None, true, false),
            (None, Some(true), None, true, false),
            (None, None, Some(true), true, false),
            (Some(false), Some(true), None, true, false),
            (Some(true), None, None, false, true),
            (Some(true), Some(true), None, false, true),
            // Claude Code reads the folder's before the person's.
            (Some(true), Some(false), None, false, false),
            (Some(true), Some(false), Some(true), false, true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let (config, cwd) = (root.path().join("config"), root.path().join("web"));
            for (file, value) in [
                (config.join("settings.json"), person),
                (cwd.join(".claude/settings.json"), folder),
                (cwd.join(".claude/settings.local.json"), local),
            ] {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                if let Some(value) = value {
                    std::fs::write(file, json!({ "disableAllHooks": value }).to_string()).unwrap();
                }
            }
            let mut settings = with_hooks();
            let case = format!("{person:?} {folder:?} {local:?}");
            assert_eq!(keep_on(&mut settings, &config, &cwd, &[]), off, "{case}");
            assert_eq!(settings["disableAllHooks"] == false, kept_on, "{case}");
        }
        // In a worktree the local file is the main checkout's.
        let root = tempfile::tempdir().unwrap();
        let (config, main) = (root.path().join("config"), root.path().join("main"));
        let tree = root.path().join("tree");
        for dir in [&config, &main.join(".git"), &main.join(".claude"), &tree] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let gitdir = format!("gitdir: {}", main.join(".git/worktrees/tree").display());
        std::fs::write(tree.join(".git"), gitdir).unwrap();
        let says = |file: PathBuf, off: bool| {
            std::fs::write(file, json!({ "disableAllHooks": off }).to_string()).unwrap();
        };
        says(config.join("settings.json"), true);
        assert!(keep_on(&mut with_hooks(), &config, &tree, &[]));
        says(main.join(".claude/settings.local.json"), false);
        assert!(!keep_on(&mut with_hooks(), &config, &tree, &[]));
        // A file that Claude Code is told not to read says nothing.
        for (sources, off) in [("user", true), ("user,local", false), ("local", false)] {
            let args = ["--setting-sources".to_string(), sources.to_string()];
            let kept = keep_on(&mut with_hooks(), &config, &tree, &args);
            assert_eq!(kept, off, "{sources}");
        }
        // Without the worker's hooks there is nothing to keep on.
        let mut none = settings(Path::new("/w"), None, None, None);
        assert!(!keep_on(
            &mut none,
            Path::new("/none"),
            Path::new("/none"),
            &[]
        ));
        assert!(none.get("disableAllHooks").is_none());
    }

    #[test]
    fn shell_words_survive_quotes() {
        assert_eq!(shell_word("/a b/c"), "'/a b/c'");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
    }

    #[test]
    fn settings_carry_the_hooks_and_the_proxy() {
        let proxy = ProxyEnv {
            url: "http://127.0.0.1:1".into(),
            ca_crt: "/x/ca.crt".into(),
        };
        let v = settings(
            Path::new("/bin/provider-claude-code"),
            Some(Path::new("/s/hook.sock")),
            Some(&proxy),
            None,
        );
        assert_eq!(v["env"]["HTTPS_PROXY"], "http://127.0.0.1:1");
        assert_eq!(v["env"]["NODE_EXTRA_CA_CERTS"], "/x/ca.crt");
        assert!(v["env"].get("III_URL").is_none());
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/bin/provider-claude-code' hook --socket '/s/hook.sock'"
        );
        assert_eq!(v["hooks"]["PermissionRequest"][0]["matcher"], "*");
        // Every tool call passes the gate, briefly, flagged as such.
        let gate = &v["hooks"]["PreToolUse"][1];
        assert_eq!(gate["matcher"], "*");
        assert_eq!(
            gate["hooks"][0]["command"],
            "III_GATE_WAITS=1 '/bin/provider-claude-code' hook --socket '/s/hook.sock' --gate"
        );
        assert_eq!(gate["hooks"][0]["timeout"], WAITING_GATE_TIMEOUT_S);
        // Every prompt, a task's notification included, goes past the
        // worker, which may add a note for the model; briefly.
        let prompt = &v["hooks"]["UserPromptSubmit"][0];
        assert!(prompt.get("matcher").is_none());
        assert_eq!(
            prompt["hooks"][0]["command"],
            "'/bin/provider-claude-code' hook --socket '/s/hook.sock'"
        );
        assert_eq!(prompt["hooks"][0]["timeout"], PROMPT_HOOK_TIMEOUT_S);
    }

    // Prevents: a session that needs iii starting an engine of its own, since
    // the daemon it runs under has no III_URL, or another engine's.
    #[test]
    fn settings_carry_the_engine_address_with_and_without_the_proxy() {
        let proxy = ProxyEnv {
            url: "http://127.0.0.1:1".into(),
            ca_crt: "/x/ca.crt".into(),
        };
        let env = |proxy: Option<&ProxyEnv>, engine_url: Option<&str>| -> Value {
            settings(Path::new("/bin/p"), None, proxy, engine_url)["env"].clone()
        };
        let both = env(Some(&proxy), Some("ws://127.0.0.1:2"));
        assert_eq!(both["III_URL"], "ws://127.0.0.1:2");
        assert_eq!(both["HTTPS_PROXY"], "http://127.0.0.1:1");
        let alone = env(None, Some("ws://127.0.0.1:2"));
        assert_eq!(alone["III_URL"], "ws://127.0.0.1:2");
        assert!(alone.get("HTTPS_PROXY").is_none());
        assert!(env(Some(&proxy), None).get("III_URL").is_none());
    }

    // Prevents: a session acting on another conversation, whose ids it has
    // from the daemon it runs under: one started from that conversation's
    // shell. Settings with no conversation to name empty them.
    #[test]
    fn settings_name_the_conversation_or_none() {
        let mut v = settings(Path::new("/bin/p"), None, None, None);
        assert_eq!(
            v["env"],
            json!({ "III_SESSION_ID": "", "III_HARNESS_ID": "" })
        );
        for_conversation(&mut v, "s_1", "claude-code");
        assert_eq!(
            v["env"],
            json!({ "III_SESSION_ID": "s_1", "III_HARNESS_ID": "claude-code" })
        );
    }

    #[test]
    fn a_settings_file_is_its_owners_and_written_when_it_changes() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("claude-settings/s_1.json");
        write_settings(&file, &json!({ "a": 1 })).unwrap();
        let made = std::fs::metadata(&file).unwrap();
        assert_eq!(made.permissions().mode() & 0o777, 0o600);
        // The same again is the same file still.
        write_settings(&file, &json!({ "a": 1 })).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().ino(), made.ino());
        write_settings(&file, &json!({ "a": 2 })).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\n  \"a\": 2\n}\n"
        );
        let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(), 0o600);
        // Somebody opened it to others: not after this, changed or not.
        for a in [2, 3] {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            write_settings(&file, &json!({ "a": a })).unwrap();
            assert_eq!(mode(), 0o600, "{a}");
        }
        // Nor through a link to a file that is.
        let open = dir.path().join("open.json");
        std::fs::copy(&file, &open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&open, &file).unwrap();
        write_settings(&file, &json!({ "a": 3 })).unwrap();
        assert!(std::fs::symlink_metadata(&file).unwrap().is_file());
        assert_eq!(mode(), 0o600);
    }

    // Prevents: every turn refused because another worker's boot swept the
    // temporary file of the shared settings as they were written.
    #[test]
    fn a_settings_file_whose_temporary_file_went_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("claude-settings.json");
        let swept = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !swept.load(Ordering::SeqCst) {
                    for found in std::fs::read_dir(dir.path()).unwrap().flatten() {
                        let temporary = found.path().extension().is_some_and(|e| e == "tmp");
                        // Gone before its rename, or this would fail.
                        if temporary && std::fs::remove_file(found.path()).is_ok() {
                            return swept.store(true, Ordering::SeqCst);
                        }
                    }
                }
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            let mut n = 0;
            while !swept.load(Ordering::SeqCst) {
                assert!(std::time::Instant::now() < deadline, "none was swept");
                n += 1;
                let written = write_settings(&file, &json!({ "n": n }));
                swept.fetch_or(written.is_err(), Ordering::SeqCst);
                written.unwrap();
            }
            let now: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(now["n"], n);
        });
    }

    // Prevents: a session that starts while its settings are written finding
    // none: no hooks, so no permission gate.
    #[test]
    fn a_settings_file_is_never_read_half_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("claude-settings/s_1.json");
        let at = |n: usize| json!({ "n": n, "hooks": "h".repeat(64 * 1024) });
        write_settings(&file, &at(0)).unwrap();
        let written = AtomicBool::new(false);
        let reads = std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut reads = 0;
                while !written.load(Ordering::SeqCst) {
                    let read = std::fs::read(&file).unwrap();
                    let read: Value = serde_json::from_slice(&read)
                        .unwrap_or_else(|e| panic!("{} bytes read: {e}", read.len()));
                    assert_eq!(read["hooks"].as_str().map(str::len), Some(64 * 1024));
                    reads += 1;
                }
                reads
            });
            for n in 1..=200 {
                write_settings(&file, &at(n)).unwrap();
            }
            written.store(true, Ordering::SeqCst);
            reader.join().unwrap()
        });
        assert!(reads > 0);
        // Nor anything left beside it.
        let beside = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(beside, 1);
    }

    #[test]
    fn only_a_prompt_s_hook_is_not_held_through_a_restart() {
        assert!(is_prompt_event(
            r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#
        ));
        assert!(!is_prompt_event(
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#
        ));
        assert!(!is_prompt_event("not json"));
        let permission = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#;
        let prompt = r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#;
        assert!(held(permission, false));
        assert!(!held(prompt, false));
        // Prevents: every tool call stalling for 90 s while the worker
        // restarts.
        let call = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash"}"#;
        assert!(!held(call, true));
    }

    #[test]
    fn the_event_gets_an_id_of_its_own() {
        let a: Value = serde_json::from_str(&with_request_id(
            r#"{"tool_name":"Bash"}"#,
            false,
            false,
            false,
            None,
        ))
        .unwrap();
        let b: Value = serde_json::from_str(&with_request_id(
            r#"{"tool_name":"Bash"}"#,
            false,
            false,
            false,
            None,
        ))
        .unwrap();
        assert_eq!(a["tool_name"], "Bash");
        assert_eq!(a[REQUEST_ID].as_str().unwrap().len(), 24);
        assert_ne!(a[REQUEST_ID], b[REQUEST_ID]);
        assert!(a.get(GATE).is_none());
        assert_eq!(
            with_request_id("not json", false, false, false, None),
            "not json"
        );
        let g: Value = serde_json::from_str(&with_request_id(
            r#"{"tool_name":"Bash"}"#,
            true,
            false,
            false,
            Some("c1"),
        ))
        .unwrap();
        assert_eq!(g[GATE], true);
        assert_eq!(g[CHAT], "c1");
    }

    #[tokio::test]
    async fn the_server_answers_and_notices_a_hook_that_left() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("h.sock");
        let seen_abort = Arc::new(AtomicBool::new(false));
        let flag = seen_abort.clone();
        let on_hook: OnHook = Arc::new(move |event: Value, abort: Abort| {
            let flag = flag.clone();
            Box::pin(async move {
                if event["wait"] == true {
                    abort.wait().await;
                    flag.store(true, Ordering::SeqCst);
                    return None;
                }
                Some(json!({ "echo": event["n"] }))
            })
        });
        start_server(&socket, on_hook).unwrap();
        let s = socket.clone();
        let answer = tokio::task::spawn_blocking(move || post(&s, r#"{"n":7}"#, None))
            .await
            .unwrap();
        assert!(matches!(answer, Try::Answer(ref a) if a == r#"{"echo":7}"#));

        let s = socket.clone();
        tokio::task::spawn_blocking(move || {
            let mut stream = std::os::unix::net::UnixStream::connect(&s).unwrap();
            stream.write_all(b"{\"wait\":true}\n").unwrap();
            std::thread::sleep(Duration::from_millis(100));
            drop(stream);
        })
        .await
        .unwrap();
        for _ in 0..50 {
            if seen_abort.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(seen_abort.load(Ordering::SeqCst));
    }
}
