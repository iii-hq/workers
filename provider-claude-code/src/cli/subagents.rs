//! Sub-agents: each one a child conversation in the Chat.
//!
//! Claude Code keeps a session's sub-agents in
//! `<project>/<session>/subagents/agent-<id>.jsonl`, with a `.meta.json`
//! beside each (`agentType`, `description`, `finished`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::cli::chat::{child_session_id, user_text};
use crate::cli::config::NS;
use crate::cli::sess::Sess;
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

/// How the Chat draws a sub-agent of each Claude Code type (`subagent_display`).
fn kind_of(agent_type: Option<&str>) -> (&'static str, &'static str) {
    match agent_type {
        Some("Explore") => ("search", "teal"),
        Some("Plan") => ("docs", "purple"),
        Some("general-purpose") | Some("claude") => ("agent", "blue"),
        Some("fork") => ("agent", "neutral"),
        _ => ("agent", "neutral"),
    }
}

fn read_json(file: &std::path::Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// How often, at most, a sub-agent whose transcript grows has its
/// conversation's stored status read back (`keep_child_working`).
pub const CHILD_STATUS_CHECK_MS: u64 = 10_000;

/// Whether a sub-agent that just wrote lines is due a look at its stored
/// status: a child the Chat confirmed, not done, and not looked at for
/// [`CHILD_STATUS_CHECK_MS`]. Marks the look, so a failed read waits too.
fn status_check_due(c: &mut Sess, now: u64) -> bool {
    if c.parent.is_none()
        || !c.ready
        || c.done
        || now.saturating_sub(c.status_checked_at) < CHILD_STATUS_CHECK_MS
    {
        return false;
    }
    c.status_checked_at = now;
    true
}

/// Whether a running sub-agent's conversation, as `session::get` answers it,
/// needs `working` written again. A conversation that is gone (`null`) gets
/// nothing.
fn needs_working(stored: &Value) -> bool {
    stored["meta"]["status"]
        .as_str()
        .is_some_and(|status| status != "working")
}

impl Worker {
    fn subagents_dir(&self, id: &str) -> Option<PathBuf> {
        let file = self.jsonl_path(id)?;
        let claude = self.with(id, |s| s.claude_session_id.clone()).flatten()?;
        Some(file.parent()?.join(claude).join("subagents"))
    }

    /// A child conversation for the sub-agent `agent_id` of `parent`.
    pub fn new_child(&self, parent: &str, agent_id: &str, child_id: &str) -> Option<String> {
        let dir = self.subagents_dir(parent)?;
        let mut w = self.world();
        let (cwd, bg, claude, config_dir) = {
            let p = w.sessions.get(parent)?;
            (
                p.cwd.clone(),
                p.bg.clone(),
                p.claude_session_id.clone(),
                p.config_dir.clone(),
            )
        };
        let mut c = Sess::new(child_id, &cwd);
        c.parent = Some(parent.to_string());
        c.agent_id = Some(agent_id.to_string());
        c.bg = bg;
        c.config_dir = config_dir;
        c.claude_session_id = claude;
        c.file = Some(dir.join(format!("agent-{agent_id}.jsonl")));
        c.started = true;
        w.sessions.insert(child_id.to_string(), c);
        w.by_agent
            .insert(agent_id.to_string(), child_id.to_string());
        if let Some(p) = w.sessions.get_mut(parent) {
            p.children.retain(|(a, _)| a != agent_id);
            p.children
                .push((agent_id.to_string(), child_id.to_string()));
        }
        Some(child_id.to_string())
    }

    /// Undoes `new_child` for a child whose conversation the Chat did not
    /// confirm: a later scan opens it again.
    fn drop_child(&self, parent: &str, agent_id: &str, child_id: &str) {
        let mut w = self.world();
        w.sessions.remove(child_id);
        if w.by_agent.get(agent_id).map(String::as_str) == Some(child_id) {
            w.by_agent.remove(agent_id);
        }
        if let Some(p) = w.sessions.get_mut(parent) {
            p.children.retain(|(a, _)| a != agent_id);
        }
    }

    /// `session::ensure` for the child conversation `child`, tried a few
    /// times. The session manager keeps no record of a deletion: a try made
    /// after the person deleted a child an earlier try created (its reply
    /// lost) would create it again. So a child no longer followed (`forget`)
    /// is not asked for, and one forgotten while a try ran is deleted again.
    async fn ensure_child(&self, child: &str, payload: Value) -> Option<Value> {
        let followed = || self.with(child, |_| ()).is_some();
        for attempt in 1..=5 {
            if !followed() {
                return None;
            }
            match self.call("session::ensure", payload.clone(), 10_000).await {
                Ok(_) if !followed() => {
                    tracing::info!(%child, "sub-agent conversation deleted while it was created; deleting it again");
                    self.call_void("session::delete", json!({ "session_id": child }));
                    return None;
                }
                Ok(created) => return Some(created),
                Err(error) if attempt == 5 => {
                    tracing::warn!(%error, %child, "creating a sub-agent's conversation failed")
                }
                Err(_) => sleep_ms(300).await,
            }
        }
        None
    }

    /// The child conversation of `agent_id`, when it belongs to `parent` and still runs.
    pub fn known_child(&self, parent: &str, agent_id: &str) -> Option<String> {
        let w = self.world();
        let cid = w.by_agent.get(agent_id)?;
        let c = w.sessions.get(cid)?;
        (c.parent.as_deref() == Some(parent) && !c.done && c.ready).then(|| cid.clone())
    }

    /// Opens new sub-agents as child conversations, and closes the ones
    /// Claude Code marks finished.
    pub async fn scan_children(self: &Arc<Self>, id: &str) {
        let go = self.with(id, |s| {
            if s.parent.is_some()
                || !s.started
                || now_ms().saturating_sub(s.last_child_scan) < 1_000
            {
                return false;
            }
            s.last_child_scan = now_ms();
            true
        });
        if go != Some(true) {
            return;
        }
        let Some(dir) = self.subagents_dir(id) else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        static META: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^agent-(.+)\.meta\.json$").unwrap());
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(agent_id) = META.captures(&name).map(|c| c[1].to_string()) else {
                continue;
            };
            let existing = self
                .with(id, |s| {
                    s.children
                        .iter()
                        .find(|(a, _)| a == &agent_id)
                        .map(|(_, c)| c.clone())
                })
                .flatten();
            if let Some(cid) = &existing
                && self.with(cid, |c| c.done).unwrap_or(true)
            {
                continue;
            }
            let Some(meta) = read_json(&entry.path()) else {
                continue;
            };
            let cid = match existing {
                Some(cid) => cid,
                None => {
                    let Some((sid, deleted)) = self.with(id, |s| {
                        (s.session_id.clone(), s.deleted_children.contains(&agent_id))
                    }) else {
                        return;
                    };
                    // The person deleted its conversation; its `.meta.json` stays.
                    if deleted {
                        continue;
                    }
                    let Some(cid) =
                        self.new_child(id, &agent_id, &child_session_id(&sid, &agent_id))
                    else {
                        continue;
                    };
                    let agent_type = meta["agentType"].as_str();
                    let (icon, color) = kind_of(agent_type);
                    let raw = meta["description"]
                        .as_str()
                        .filter(|d| !d.is_empty())
                        .or(agent_type)
                        .unwrap_or("Sub-agent");
                    let title: String = raw
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(60)
                        .collect();
                    self.with(&cid, |c| c.title = Some(title.clone()));
                    let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
                    tracing::info!(agent = %agent_id, child = %cid, "sub-agent → child conversation");
                    // First in the child's queue: its stream waits for the conversation to exist.
                    let me = self.clone();
                    let (parent, child, agent, agent_type) = (
                        id.to_string(),
                        cid.clone(),
                        agent_id.clone(),
                        agent_type.map(str::to_string),
                    );
                    let chain = self.with(&cid, |c| c.chain.clone());
                    let ensured = Arc::new(AtomicBool::new(false));
                    if let Some(chain) = chain {
                        let ok = ensured.clone();
                        let done = chain.push(Box::pin(async move {
                            let created = me.ensure_child(
                                &child,
                                json!({
                                    "session_id": child,
                                    "title": title,
                                    "harness": NS,
                                    "metadata": {
                                        "agent": NS,
                                        "parent_session_id": parent,
                                        "spawned_by": "agent",
                                        // The person talks to a sub-agent through the main conversation.
                                        "read_only": true,
                                        "subagent_display": { "name": title, "icon": icon, "color": color },
                                        "fs_scope": { "root": cwd },
                                        "claude_agent_id": agent,
                                        "claude_agent_type": agent_type,
                                    },
                                }),
                            )
                            .await;
                            if created.is_none() {
                                return;
                            }
                            ok.store(true, Ordering::SeqCst);
                            me.write("session::set-status", json!({ "session_id": child, "status": "working" })).await;
                        }));
                        let _ = done.await;
                    }
                    // Without the conversation, its entries would go nowhere:
                    // a later scan asks for it again (`session::ensure` is
                    // idempotent), unless the person deleted it meanwhile.
                    if !ensured.load(Ordering::SeqCst) {
                        if self.with(&cid, |_| ()).is_some() {
                            tracing::warn!(agent = %agent_id, child = %cid, "the sub-agent's child conversation was not created; trying again later");
                        }
                        self.drop_child(id, &agent_id, &cid);
                        continue;
                    }
                    self.with(&cid, |c| {
                        c.ready = true;
                        // Just written `working`: nothing to read back yet.
                        c.status_checked_at = now_ms();
                    });
                    self.save_state();
                    cid
                }
            };
            // Another scan is still opening this one.
            if self.with(&cid, |c| c.ready) != Some(true) {
                continue;
            }
            if meta["finished"] == true {
                // A read already running may have taken the file's size before
                // the last lines: the child is done only after a read that
                // started now and read the file. Else the next scan tries
                // again (it is still polled).
                if !self.poll_session(&cid).await {
                    continue;
                }
                self.with(&cid, |c| {
                    c.done = true;
                    c.done_at = now_ms();
                });
                self.write(
                    "session::set-status",
                    json!({ "session_id": cid, "status": "done" }),
                )
                .await;
                tracing::info!(agent = %agent_id, "sub-agent finished");
                self.save_state();
            }
        }
    }

    /// A sub-agent that writes lines runs: its conversation reads `working`.
    /// Something else may have written another status over it meanwhile (the
    /// harness's lost-turn repair once ended every live sub-agent as `error`,
    /// and nothing wrote `working` back), so the stored status is read back, at
    /// most every [`CHILD_STATUS_CHECK_MS`] while lines come, and `working`
    /// is written only when it reads otherwise. Called after a read of the
    /// child's transcript handled new lines.
    pub async fn keep_child_working(&self, cid: &str) {
        if self.with(cid, |c| status_check_due(c, now_ms())) != Some(true) {
            return;
        }
        let stored = match self
            .call("session::get", json!({ "session_id": cid }), 10_000)
            .await
        {
            Ok(stored) => stored,
            Err(error) => {
                tracing::debug!(%error, child = %cid, "reading a sub-agent's status failed; the next lines try again");
                return;
            }
        };
        if !needs_working(&stored) {
            return;
        }
        // Finished (its `done` is the scan's to write) or deleted meanwhile.
        if self.with(cid, |c| c.done) != Some(false) {
            return;
        }
        tracing::info!(child = %cid, stored = %stored["meta"]["status"], "a running sub-agent's conversation did not read working; writing it again");
        self.write(
            "session::set-status",
            json!({ "session_id": cid, "status": "working" }),
        )
        .await;
        // The scan marked it done while this wrote: its `done` may have
        // landed first, so it goes last.
        if self.with(cid, |c| c.done) == Some(true) {
            self.write(
                "session::set-status",
                json!({ "session_id": cid, "status": "done" }),
            )
            .await;
        }
    }

    /// A line of a sub-agent's transcript: its task, its replies and tool
    /// results, messages from the main agent.
    pub async fn handle_child_entry(self: &Arc<Self>, cid: &str, entry: &Value) {
        if entry["type"] == "assistant" {
            return self.on_assistant(cid, entry).await;
        }
        if entry["type"] != "user" || entry["isMeta"] == true {
            return;
        }
        let content = &entry["message"]["content"];
        if content
            .as_array()
            .is_some_and(|a| a.iter().any(|b| b["type"] == "tool_result"))
        {
            return self.on_tool_results(cid, content).await;
        }
        let text = user_text(content).trim().to_string();
        static NOTES: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"^<(system-reminder|command-|local-command|task-notification|bash-|user-memory)",
            )
            .unwrap()
        });
        if text.is_empty() || NOTES.is_match(&text) {
            return;
        }
        let Some((first, agent)) = self.with(cid, |c| {
            let first = !c.seeded;
            c.seeded = true;
            (first, c.agent_id.clone().unwrap_or_default())
        }) else {
            return;
        };
        if first {
            self.write(
                "session::append",
                json!({
                    "session_id": cid,
                    "entry_id": format!("e_spawn_{agent}"),
                    "message": { "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": now_ms() },
                    "origin": { "spawn": true },
                }),
            )
            .await;
            return;
        }
        let uuid = entry["uuid"].as_str().unwrap_or_default();
        self.write(
            "session::append",
            json!({
                "session_id": cid,
                "entry_id": format!("cc_u_{uuid}"),
                "message": { "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": now_ms() },
            }),
        )
        .await;
    }

    /// Why Claude Code answers with no prompt, when the worker can tell: a
    /// sub-agent that just finished (its notice lands in the transcript after
    /// the reply it brings).
    pub fn wake_reason(&self, id: &str) -> String {
        // (transcript, done, done at, title) of each sub-agent.
        type Child = (Option<PathBuf>, bool, u64, Option<String>);
        let children: Vec<Child> = {
            let w = self.world();
            let Some(s) = w.sessions.get(id) else {
                return "Claude Code went on by itself in the terminal.".into();
            };
            s.children
                .iter()
                .filter_map(|(_, cid)| w.sessions.get(cid))
                .map(|c| (c.file.clone(), c.done, c.done_at, c.title.clone()))
                .collect()
        };
        for (file, done, done_at, title) in children {
            let finished = if done {
                now_ms().saturating_sub(done_at) < 10_000
            } else {
                file.map(|f| {
                    PathBuf::from(format!(
                        "{}.meta.json",
                        f.to_string_lossy().trim_end_matches(".jsonl")
                    ))
                })
                .and_then(|f| read_json(&f))
                .is_some_and(|m| m["finished"] == true)
            };
            if finished {
                // Claude Code's own words for it, so the task notification
                // that lands after the reply reads the same and is not repeated.
                return match title {
                    Some(title) => format!("Agent \"{title}\" finished"),
                    None => "A sub-agent finished.".into(),
                };
            }
        }
        "Claude Code went on by itself in the terminal.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use futures::{SinkExt, StreamExt};
    use iii_sdk::{IIIClient, InitOptions, register_worker};

    use crate::cli::config::Config;

    fn child(ready: bool, done: bool) -> Sess {
        let mut c = Sess::new("c1", "/tmp");
        c.parent = Some("main".into());
        c.agent_id = Some("a1".into());
        c.ready = ready;
        c.done = done;
        c
    }

    // Sessions start their write chain on the runtime.
    #[tokio::test]
    async fn only_a_confirmed_running_sub_agent_is_looked_at_and_not_too_often() {
        let now = 1_000_000;
        // A main conversation, a child the Chat has not confirmed, a finished one.
        assert!(!status_check_due(&mut Sess::new("main", "/tmp"), now));
        assert!(!status_check_due(&mut child(false, false), now));
        assert!(!status_check_due(&mut child(true, true), now));

        let mut c = child(true, false);
        assert!(status_check_due(&mut c, now));
        assert_eq!(c.status_checked_at, now);
        // Lines keep coming: one look per period.
        assert!(!status_check_due(&mut c, now + 1));
        assert!(!status_check_due(&mut c, now + CHILD_STATUS_CHECK_MS - 1));
        assert!(status_check_due(&mut c, now + CHILD_STATUS_CHECK_MS));
    }

    #[test]
    fn working_is_written_again_only_over_another_status() {
        let stored = |status: &str| json!({ "meta": { "session_id": "c1", "status": status } });
        for status in ["error", "idle", "done"] {
            assert!(needs_working(&stored(status)), "{status}");
        }
        assert!(!needs_working(&stored("working")));
        // Deleted, or an answer without a status: nothing to write.
        assert!(!needs_working(&Value::Null));
        assert!(!needs_working(&json!({ "meta": { "session_id": "c1" } })));
    }

    /// The Chat's session store over an isolated SDK transport, never a live
    /// engine: one conversation's status, and every call.
    #[derive(Default)]
    struct Chat {
        status: String,
        calls: Vec<(String, Value)>,
        /// Marks the child done in this worker when `working` is written: the
        /// scan finishing it meanwhile.
        finish_on_working: Option<Arc<Worker>>,
    }

    impl Chat {
        fn answer(&mut self, function: &str, data: &Value) -> Value {
            self.calls.push((function.into(), data.clone()));
            match function {
                "session::get" => {
                    json!({ "meta": { "session_id": data["session_id"], "status": self.status } })
                }
                "session::set-status" => {
                    let previous = std::mem::replace(
                        &mut self.status,
                        data["status"].as_str().unwrap_or_default().into(),
                    );
                    if data["status"] == "working"
                        && let Some(worker) = &self.finish_on_working
                    {
                        worker.with("c1", |c| c.done = true);
                    }
                    json!({ "status": self.status, "previous_status": previous })
                }
                _ => Value::Null,
            }
        }
    }

    async fn stack(status: &str) -> (Arc<Worker>, Arc<Mutex<Chat>>, tempfile::TempDir) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let chat = Arc::new(Mutex::new(Chat {
            status: status.into(),
            ..Chat::default()
        }));
        let shared = chat.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let text =
                |v: Value| tokio_tungstenite::tungstenite::Message::Text(v.to_string().into());
            socket
                .send(text(json!({"type":"workerregistered","worker_id":"subagents-offline","features":["observe.v1","observe.v2","local-dispatch.v1"]})))
                .await
                .unwrap();
            let _ = ready.send(());
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(raw) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if request["type"] != "invokefunction" || request["invocation_id"].is_null() {
                    continue;
                }
                let function = request["function_id"].as_str().unwrap_or_default();
                let result = shared.lock().unwrap().answer(function, &request["data"]);
                let reply = json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function,"result":result});
                if socket.send(text(reply)).await.is_err() {
                    break;
                }
            }
        });
        let iii: IIIClient = register_worker(&url, InitOptions::default());
        wait.await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            claude_bin: dir.path().join("claude"),
            claude_args: Vec::new(),
            config_dir: dir.path().join("claude-config"),
            config_dir_env: None,
            state_dir: dir.path().to_path_buf(),
            stream: false,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
        };
        let worker = Worker::new(iii, config);
        worker
            .world()
            .sessions
            .insert("c1".into(), child(true, false));
        (worker, chat, dir)
    }

    fn calls(chat: &Mutex<Chat>) -> Vec<(String, Value)> {
        std::mem::take(&mut chat.lock().unwrap().calls)
    }

    fn get() -> (String, Value) {
        ("session::get".into(), json!({ "session_id": "c1" }))
    }

    fn set(status: &str) -> (String, Value) {
        (
            "session::set-status".into(),
            json!({ "session_id": "c1", "status": status }),
        )
    }

    // Prevents: a live sub-agent shown as failed until it finishes, after
    // something wrote `error` over its `working` (the harness's lost-turn
    // repair did, on every read of the child).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_running_sub_agent_left_in_error_reads_working_again() {
        let (w, chat, _dir) = stack("error").await;

        w.keep_child_working("c1").await;
        assert_eq!(calls(&chat), vec![get(), set("working")]);
        assert_eq!(chat.lock().unwrap().status, "working");

        // More lines within the period: no read, no write.
        w.keep_child_working("c1").await;
        assert_eq!(calls(&chat), vec![]);

        // Next period, already `working`: read back, nothing written.
        w.with("c1", |c| c.status_checked_at = 0);
        w.keep_child_working("c1").await;
        assert_eq!(calls(&chat), vec![get()]);

        // Finished: its `done` is the scan's; nothing here.
        w.with("c1", |c| {
            c.status_checked_at = 0;
            c.done = true;
        });
        chat.lock().unwrap().status = "done".into();
        w.keep_child_working("c1").await;
        assert_eq!(calls(&chat), vec![]);
    }

    // The read of a sub-agent's transcript is what brings it back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_line_of_a_sub_agent_left_in_error_brings_working_back() {
        let (w, chat, dir) = stack("error").await;
        let file = dir.path().join("agent-a1.jsonl");
        std::fs::write(&file, "").unwrap();
        w.with("c1", |c| {
            c.file = Some(file.clone());
            c.started = true;
        });
        let line = |uuid: &str| {
            // A meta line: handled, and nothing of it goes to the Chat.
            let entry = json!({ "type": "user", "isMeta": true, "uuid": uuid,
                "timestamp": format!("2026-12-13T00:00:0{}Z", uuid.len()), "message": { "content": "x" } });
            let mut text = std::fs::read_to_string(&file).unwrap();
            text.push_str(&format!("{entry}\n"));
            std::fs::write(&file, text).unwrap();
        };

        // Nothing new: nothing read back.
        assert!(w.poll_session("c1").await);
        assert_eq!(calls(&chat), vec![]);

        line("u1");
        assert!(w.poll_session("c1").await);
        assert_eq!(calls(&chat), vec![get(), set("working")]);

        // The next period's line reads it back `working`: nothing written.
        w.with("c1", |c| c.status_checked_at = 0);
        line("u22");
        assert!(w.poll_session("c1").await);
        assert_eq!(calls(&chat), vec![get()]);
    }

    // Prevents: a finished sub-agent left `working` when the scan's `done`
    // landed before this `working`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_finished_while_working_is_written_ends_done() {
        let (w, chat, _dir) = stack("error").await;
        chat.lock().unwrap().finish_on_working = Some(w.clone());

        w.keep_child_working("c1").await;

        assert_eq!(calls(&chat), vec![get(), set("working"), set("done")]);
        assert_eq!(chat.lock().unwrap().status, "done");
        chat.lock().unwrap().finish_on_working = None;
    }
}
