//! Sub-agents: each one a child conversation in the Chat.
//!
//! Claude Code keeps a session's sub-agents in
//! `<project>/<session>/subagents/agent-<id>.jsonl`, with a `.meta.json`
//! beside each (`agentType`, `description`, `finished`).
//!
//! A finished sub-agent can run again: a message the main agent sends to its
//! id (SendMessage) resumes it in the same transcript. Claude Code then writes
//! its `.meta.json` again without `finished` (and with it once the new run
//! ends), and writes the message into the transcript as a meta line from the
//! coordinator. Its child conversation reads `working` again and is followed
//! as before (`revive_if_resumed`), and shows the message.
//!
//! A sub-agent can also stop without finishing: its Claude Code process ends
//! under it (a restart, a move to another account's folder, a crash). Its
//! `.meta.json` never says `finished`, so its conversation ends here instead
//! (`done`, reason `stopped`): when Claude Code says so in the main
//! transcript (a `<task-notification>` with a status other than
//! `completed`), when this worker starts Claude Code again for the
//! conversation, and when this worker restarts and finds the conversation's
//! Claude Code gone or started after the sub-agent last wrote. A later resume
//! revives it as above.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use regex::Regex;
use serde_json::{Value, json};

use crate::cli::background::{Seen, parse_entry, timestamp_ms};
use crate::cli::bg;
use crate::cli::chat::{child_session_id, user_text};
use crate::cli::config::NS;
use crate::cli::link::way::Way;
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

/// The reason a sub-agent's conversation reads with `done` when it stopped
/// without finishing (the harness's own for a stopped turn).
pub const STOPPED_REASON: &str = "stopped";

/// How much earlier than `ps` says a process may have started: it counts
/// whole seconds.
const AGE_SLACK_MS: u64 = 2_000;

/// The tasks a line of the main transcript says stopped without finishing:
/// Claude Code's `<task-notification>` with a status other than `completed`
/// (`stopped` for a sub-agent whose process ended under it). A finished
/// sub-agent is its `.meta.json`'s to say. Every task's: the caller keeps
/// its sub-agents'.
fn stopped_in(entry: &Value) -> Vec<String> {
    parse_entry(entry)
        .into_iter()
        .filter_map(|seen| match seen {
            Seen::Notification(n) if n.status.as_deref().is_some_and(|s| s != "completed") => {
                Some(n.task_id)
            }
            _ => None,
        })
        .collect()
}

/// `ps -o etime=`'s elapsed time (`[[dd-]hh:]mm:ss`, on Linux and macOS), in
/// milliseconds.
fn parse_etime(text: &str) -> Option<u64> {
    let text = text.trim();
    let (days, clock) = match text.split_once('-') {
        Some((d, rest)) => (d.parse::<u64>().ok()?, rest),
        None => (0, text),
    };
    let parts: Vec<u64> = clock
        .split(':')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match parts[..] {
        [m, sec] => (0, m, sec),
        [h, m, sec] => (h, m, sec),
        _ => return None,
    };
    Some((((days * 24 + h) * 60 + m) * 60 + sec) * 1000)
}

/// How long ago the process `pid` started, as `ps` says.
async fn process_age_ms(pid: u32) -> Option<u64> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new("ps")
            .args(["-o", "etime=", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_etime(&String::from_utf8_lossy(&output.stdout))
}

/// When `file` was last written, as precisely as its file system keeps it.
fn modified_at(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok()?.modified().ok()
}

/// When `file` was last written, in milliseconds since the epoch.
pub(crate) fn modified_ms(file: &Path) -> Option<u64> {
    epoch_ms(modified_at(file)?)
}

/// `at` in milliseconds since the epoch.
fn epoch_ms(at: SystemTime) -> Option<u64> {
    Some(at.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Marks a finished sub-agent as running again: Claude Code resumed it.
/// False when it was not finished (another scan revived it first).
/// The status a sub-agent that ended while `working` was written for it
/// reads again: `done`, and the reason `stopped` when it stopped without
/// finishing ([`Worker::end_stopped_child`]), which a bare `done` clears.
/// None when it runs.
fn done_again(cid: &str, c: &Sess) -> Option<Value> {
    if !c.done {
        return None;
    }
    let mut done = json!({ "session_id": cid, "status": "done" });
    if c.done_at == 0 {
        done["reason"] = json!(STOPPED_REASON);
    }
    Some(done)
}

fn revive(c: &mut Sess, now: u64) -> bool {
    if !c.done {
        return false;
    }
    c.done = false;
    c.done_at = 0;
    // `working` is written now: nothing to read back yet.
    c.status_checked_at = now;
    true
}

/// What the main agent sent a sub-agent (SendMessage), without the line
/// Claude Code puts before it ("The coordinator sent a message while you were
/// working:").
fn main_agent_message(text: &str) -> &str {
    match text.split_once('\n') {
        Some((first, rest)) if first.starts_with("The coordinator ") && first.ends_with(':') => {
            rest.trim()
        }
        _ => text,
    }
}

/// Whether a line of a sub-agent's transcript is a message the main agent
/// sent it (SendMessage): Claude Code writes it as a meta line whose origin is
/// the coordinator.
fn from_main_agent(entry: &Value) -> bool {
    entry["origin"]["kind"] == "coordinator"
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
    pub(crate) fn subagents_dir(&self, id: &str) -> Option<PathBuf> {
        let file = self.jsonl_path(id)?;
        let claude = self.with(id, |s| s.claude_session_id.clone()).flatten()?;
        Some(file.parent()?.join(claude).join("subagents"))
    }

    /// The transcript of the sub-agent `cid` beside its main conversation's,
    /// in the folder that one's Claude Code runs in now. A conversation moved
    /// to another account's folder (`move_folder`) has its transcript and its
    /// `subagents/` copied there, and Claude Code writes only there from then
    /// on: a child that kept the file it was opened on would read the old
    /// copy, which no longer changes. So the child follows (its file and its
    /// folder) once its transcript is there. `None` until then, and for a
    /// conversation that is not a sub-agent's: `jsonl_path` reads its own file.
    pub(crate) fn subagent_transcript(&self, cid: &str) -> Option<PathBuf> {
        let (parent, agent, file) = self
            .with(cid, |c| {
                Some((c.parent.clone()?, c.agent_id.clone()?, c.file.clone()))
            })
            .flatten()?;
        let now = self
            .subagents_dir(&parent)?
            .join(format!("agent-{agent}.jsonl"));
        if !now.exists() {
            return None;
        }
        if file.as_ref() != Some(&now) {
            let folder = self.with(&parent, |p| p.config_dir.clone()).flatten();
            self.with(cid, |c| {
                c.file = Some(now.clone());
                c.config_dir = folder;
            });
            tracing::debug!(child = %cid, file = %now.display(), "the sub-agent's transcript is read in its main conversation's folder");
        }
        Some(now)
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
            if let Some(cid) = &existing {
                match self.with(cid, |c| c.done) {
                    Some(false) => {}
                    Some(true) => {
                        let file = dir.join(format!("agent-{agent_id}.jsonl"));
                        self.revive_if_resumed(&agent_id, cid, &file, &entry.path())
                            .await;
                        continue;
                    }
                    // Deleted meanwhile.
                    None => continue,
                }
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

    /// A finished sub-agent whose transcript `file` changed since it was last
    /// read. The main agent may have sent it a message (SendMessage), which
    /// resumes it in the same transcript: Claude Code then writes its
    /// `.meta.json` (`meta_file`) again without `finished`. Its conversation
    /// reads `working` again, and it is followed as a running one until a scan
    /// finds `finished` once more. A new run that already ended (`finished`
    /// again), or lines written after the end, are only read: the Chat still
    /// gets them. A finished sub-agent whose transcript did not change costs
    /// one look at its size. One restored after it wrote while this worker
    /// was away is looked at once although nothing is left to read: what was
    /// written meanwhile is not replayed.
    async fn revive_if_resumed(
        self: &Arc<Self>,
        agent_id: &str,
        cid: &str,
        file: &Path,
        meta_file: &Path,
    ) {
        let Ok(size) = std::fs::metadata(file).map(|m| m.len()) else {
            return;
        };
        let due = self.with(cid, |c| {
            let away = std::mem::take(&mut c.wrote_while_away);
            away || c.offset != size
        });
        if due != Some(true) {
            return;
        }
        let Some(meta) = read_json(meta_file) else {
            return;
        };
        if meta["finished"] == true {
            self.poll_session(cid).await;
            return;
        }
        if self.with(cid, |c| revive(c, now_ms())) != Some(true) {
            return;
        }
        tracing::info!(agent = %agent_id, child = %cid, "sub-agent resumed");
        self.write(
            "session::set-status",
            json!({ "session_id": cid, "status": "working" }),
        )
        .await;
        // Ended again while `working` was written: its `done` may have
        // landed first, so it goes last.
        if let Some(done) = self.with(cid, |c| done_again(cid, c)).flatten() {
            self.write("session::set-status", done).await;
        }
        self.save_state();
    }

    /// Ends the running sub-agent `cid` that stopped without finishing: its
    /// conversation reads `done`, reason `stopped`. Its last lines are read
    /// first, so a later line is new (`revive_if_resumed`). Nothing happens
    /// when it wrote a line after `unless_after` (a timestamp: it was resumed
    /// since), or when it is not running. Boxed: reading the main transcript
    /// is what may get here, and this reads a transcript too.
    fn end_stopped_child<'a>(
        self: &'a Arc<Self>,
        cid: &'a str,
        unless_after: Option<u64>,
        why: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if self.with(cid, |c| c.ready && !c.done) != Some(true) {
                return;
            }
            // A read running now may have taken the file's size before the
            // last lines: the next one reads them. None in a second: left
            // running, its last lines may say it was resumed.
            let mut read = false;
            for _ in 0..20 {
                if self.poll_session(cid).await {
                    read = true;
                    break;
                }
                sleep_ms(50).await;
            }
            if !read {
                tracing::debug!(child = %cid, %why, "a stopped sub-agent's transcript could not be read; left running");
                return;
            }
            let ended = self.with(cid, |c| {
                let resumed = unless_after.is_some_and(|at| {
                    c.last_ts
                        .as_deref()
                        .and_then(timestamp_ms)
                        .is_some_and(|last| last > at)
                });
                if c.done || resumed {
                    return false;
                }
                c.done = true;
                // Not "just finished" (`wake_reason`): it stopped.
                c.done_at = 0;
                true
            });
            if ended != Some(true) {
                return;
            }
            let agent = self
                .with(cid, |c| c.agent_id.clone())
                .flatten()
                .unwrap_or_default();
            tracing::info!(%agent, child = %cid, %why, "sub-agent stopped");
            let written = self
                .write(
                    "session::set-status",
                    json!({ "session_id": cid, "status": "done", "reason": STOPPED_REASON }),
                )
                .await;
            if written.is_none() {
                // The Chat still reads `working`: running here too, so the
                // next sign that it stopped (a launch, a restart) ends it.
                self.with(cid, |c| {
                    if c.done && c.done_at == 0 {
                        c.done = false;
                    }
                });
                return;
            }
            self.save_state();
        })
    }

    /// A line of the main conversation `id`'s transcript: the sub-agents
    /// Claude Code says stopped without finishing end
    /// ([`Self::end_stopped_child`]). Claude Code writes each notification
    /// more than once (queued, then delivered, at once); a copy finds it
    /// ended already, and one older than its newest line does nothing: it
    /// was resumed since.
    pub async fn on_main_entry_for_children(self: &Arc<Self>, id: &str, entry: &Value) {
        let stopped = stopped_in(entry);
        if stopped.is_empty() {
            return;
        }
        let at = entry["timestamp"].as_str().and_then(timestamp_ms);
        for agent in stopped {
            let Some(cid) = self
                .with(id, |s| {
                    s.children
                        .iter()
                        .find(|(a, _)| *a == agent)
                        .map(|(_, c)| c.clone())
                })
                .flatten()
            else {
                continue;
            };
            self.end_stopped_child(&cid, at, "Claude Code says it stopped")
                .await;
        }
    }

    /// Ends every running sub-agent of the conversation `id` whose
    /// transcript was last written before `started` (when the Claude Code
    /// process that runs the conversation now started): nothing writes it
    /// any more. One that this process resumed has written since, also
    /// between this look and the read of its last lines.
    ///
    /// The file's time and `started` are compared as precisely as both are
    /// kept: in whole milliseconds, a line written just before `started`,
    /// in the same millisecond, would read as written after it, and its
    /// sub-agent would stay running.
    pub async fn end_children_stopped_before(
        self: &Arc<Self>,
        id: &str,
        started: SystemTime,
        why: &str,
    ) {
        let children: Vec<String> = self
            .with(id, |s| s.children.iter().map(|(_, c)| c.clone()).collect())
            .unwrap_or_default();
        for cid in children {
            if self.with(&cid, |c| c.ready && !c.done) != Some(true) {
                continue;
            }
            let Some(written) = self.jsonl_path(&cid).as_deref().and_then(modified_at) else {
                continue;
            };
            if written < started {
                self.end_stopped_child(&cid, epoch_ms(started), why).await;
            }
        }
    }

    /// At this worker's start: the sub-agents still running when it stopped
    /// end when the conversation's Claude Code no longer runs, or runs in a
    /// process that started after they last wrote (Claude Code restarted
    /// meanwhile). Nothing when Claude Code cannot say.
    pub async fn end_children_of_a_gone_process(self: &Arc<Self>, id: &str, booted: SystemTime) {
        let Some((bg_id, running, way)) =
            self.with(id, |s| (s.bg.clone(), s.children.clone(), s.way))
        else {
            return;
        };
        let any = running
            .iter()
            .any(|(_, cid)| self.with(cid, |c| c.ready && !c.done) == Some(true));
        // Over the stream it ended with the worker before this one.
        if any && way == Way::Stream {
            return self
                .end_children_stopped_before(id, booted, "its Claude Code process is gone")
                .await;
        }
        let Some(bg_id) = bg_id.filter(|_| any) else {
            return;
        };
        let asked_at = SystemTime::now();
        let started = match bg::find(&self.claude_config(id), &bg_id).await {
            Ok(Some(row)) if row.running() => {
                let Some(pid) = row.pid else {
                    return;
                };
                let Some(age) = process_age_ms(pid).await else {
                    return;
                };
                SystemTime::now()
                    .checked_sub(Duration::from_millis(age.saturating_add(AGE_SLACK_MS)))
                    .unwrap_or(UNIX_EPOCH)
            }
            // No process: none of them runs, but one a newer process
            // resumed since writes after this.
            Ok(_) => asked_at,
            Err(error) => {
                tracing::debug!(%error, session = %id, "listing the background sessions failed; its sub-agents are left as they are");
                return;
            }
        };
        self.end_children_stopped_before(id, started, "its Claude Code process is gone")
            .await;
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
        // It ended while this wrote: its `done` may have landed first, so it
        // goes last.
        if let Some(done) = self.with(cid, |c| done_again(cid, c)).flatten() {
            self.write("session::set-status", done).await;
        }
    }

    /// A line of a sub-agent's transcript: its task, its replies and tool
    /// results, messages from the main agent.
    pub async fn handle_child_entry(self: &Arc<Self>, cid: &str, entry: &Value) {
        if entry["type"] == "assistant" {
            return self.on_assistant(cid, entry).await;
        }
        if entry["type"] != "user" || (entry["isMeta"] == true && !from_main_agent(entry)) {
            return;
        }
        let content = &entry["message"]["content"];
        if content
            .as_array()
            .is_some_and(|a| a.iter().any(|b| b["type"] == "tool_result"))
        {
            return self.on_tool_results(cid, content).await;
        }
        let text = user_text(content);
        let text = if from_main_agent(entry) {
            main_agent_message(text.trim())
        } else {
            text.trim()
        }
        .to_string();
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
    use crate::cli::worker::slug_for;
    use crate::cli::worker::tests_support::{calls as recorded, record_calls, worker};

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
        /// Marks the child done in this worker, with this `done_at`, when
        /// `working` is written: the scan finishing it meanwhile (a time), or
        /// a stop (0).
        finish_on_working: Option<(Arc<Worker>, u64)>,
        /// Fails every write of this status.
        refuse: Option<&'static str>,
    }

    impl Chat {
        /// The call's result; None for an error.
        fn answer(&mut self, function: &str, data: &Value) -> Option<Value> {
            self.calls.push((function.into(), data.clone()));
            if function == "session::set-status"
                && self.refuse.is_some_and(|status| data["status"] == status)
            {
                return None;
            }
            Some(match function {
                "session::get" => {
                    json!({ "meta": { "session_id": data["session_id"], "status": self.status } })
                }
                "session::set-status" => {
                    let previous = std::mem::replace(
                        &mut self.status,
                        data["status"].as_str().unwrap_or_default().into(),
                    );
                    if data["status"] == "working"
                        && let Some((worker, at)) = &self.finish_on_working
                    {
                        worker.with("c1", |c| {
                            c.done = true;
                            c.done_at = *at;
                        });
                    }
                    json!({ "status": self.status, "previous_status": previous })
                }
                _ => Value::Null,
            })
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
                let reply = match shared.lock().unwrap().answer(function, &request["data"]) {
                    Some(result) => {
                        json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function,"result":result})
                    }
                    None => {
                        json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function,"error":{"code":"unavailable","message":"refused"}})
                    }
                };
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
            engine_url: None,
            connection: Default::default(),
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

    fn set_stopped() -> (String, Value) {
        (
            "session::set-status".into(),
            json!({ "session_id": "c1", "status": "done", "reason": STOPPED_REASON }),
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
        chat.lock().unwrap().finish_on_working = Some((w.clone(), 1));

        w.keep_child_working("c1").await;

        assert_eq!(calls(&chat), vec![get(), set("working"), set("done")]);
        assert_eq!(chat.lock().unwrap().status, "done");
        chat.lock().unwrap().finish_on_working = None;
    }

    // Prevents: a sub-agent stopped while `working` was written for it shown
    // as finished: the `done` written again without its reason cleared
    // `stopped`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_stopped_while_working_is_written_keeps_its_reason() {
        let (w, chat, _dir) = stack("error").await;
        chat.lock().unwrap().finish_on_working = Some((w.clone(), 0));

        w.keep_child_working("c1").await;

        assert_eq!(calls(&chat), vec![get(), set("working"), set_stopped()]);
        chat.lock().unwrap().finish_on_working = None;
    }

    // Prevents: a sub-agent ended as stopped from lines read before its
    // newest ones (another read held its transcript): those may say it was
    // resumed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_sub_agent_whose_last_lines_cannot_be_read_is_left_running() {
        let (w, chat, _dir) = stack("working").await;
        w.with("c1", |c| {
            c.started = true;
            c.busy = true;
        });

        w.end_stopped_child("c1", None, "test").await;
        assert_eq!(calls(&chat), vec![]);
        assert_eq!(w.with("c1", |c| c.done), Some(false));

        w.with("c1", |c| c.busy = false);
        w.end_stopped_child("c1", None, "test").await;
        assert_eq!(calls(&chat), vec![set_stopped()]);
        assert_eq!(w.with("c1", |c| c.done), Some(true));
    }

    // Prevents: a sub-agent left `working` in the Chat for good while this
    // worker held it ended: the stop's write failed, and nothing tried it
    // again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_the_chat_did_not_store_leaves_the_sub_agent_running() {
        let (w, chat, _dir) = stack("working").await;
        w.with("c1", |c| c.started = true);
        chat.lock().unwrap().refuse = Some("done");

        w.end_stopped_child("c1", None, "test").await;
        assert_eq!(calls(&chat), vec![set_stopped(); 5]);
        assert_eq!(w.with("c1", |c| c.done), Some(false));

        // The next sign that it stopped ends it.
        chat.lock().unwrap().refuse = None;
        w.end_stopped_child("c1", None, "test").await;
        assert_eq!(calls(&chat), vec![set_stopped()]);
        assert_eq!(w.with("c1", |c| c.done), Some(true));
    }

    // Sessions start their write chain on the runtime.
    #[tokio::test]
    async fn only_a_finished_sub_agent_is_revived() {
        let mut c = child(true, true);
        c.done_at = 5;
        assert!(revive(&mut c, 1_000));
        assert!(!c.done);
        assert_eq!(c.done_at, 0);
        // `working` was just written: not read back at once.
        assert_eq!(c.status_checked_at, 1_000);
        // Another scan revived it first: nothing to write again.
        assert!(!revive(&mut c, 2_000));
        assert_eq!(c.status_checked_at, 1_000);
    }

    #[test]
    fn the_main_agents_message_is_shown_without_claude_codes_lead_in() {
        assert_eq!(
            main_agent_message(
                "The coordinator sent a message while you were working:\nResume A4b.\nItems 1-9."
            ),
            "Resume A4b.\nItems 1-9."
        );
        // Any other first line stays.
        assert_eq!(main_agent_message("Resume A4b:\nnow"), "Resume A4b:\nnow");
        assert_eq!(main_agent_message("Resume A4b."), "Resume A4b.");
        let line = |origin: Value| json!({ "type": "user", "isMeta": true, "origin": origin });
        assert!(from_main_agent(&line(json!({ "kind": "coordinator" }))));
        assert!(!from_main_agent(&line(Value::Null)));
        assert!(!from_main_agent(&line(json!({ "kind": "human" }))));
    }

    // Fixture folders: a Claude Code folder with the main conversation `u1`
    // of `CWD` and the files of its sub-agent `a1`, as Claude Code lays them out.

    const CWD: &str = "/home/dev/app";

    fn project(config_dir: &Path) -> PathBuf {
        config_dir.join("projects").join(slug_for(CWD))
    }

    fn agent_file(config_dir: &Path) -> PathBuf {
        project(config_dir).join("u1/subagents/agent-a1.jsonl")
    }

    /// Claude Code's `.meta.json` for `a1`: written again without `finished`
    /// when the main agent resumes it, with it when a run ends.
    fn write_meta(config_dir: &Path, finished: bool) {
        let mut meta = json!({ "agentType": "general-purpose", "description": "Android parity" });
        if finished {
            meta["finished"] = json!(true);
        }
        std::fs::write(
            project(config_dir).join("u1/subagents/agent-a1.meta.json"),
            meta.to_string(),
        )
        .unwrap();
    }

    fn append(file: &Path, entries: &[Value]) {
        let mut out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap();
        for entry in entries {
            std::io::Write::write_all(&mut out, format!("{entry}\n").as_bytes()).unwrap();
        }
    }

    /// A prompt line of the sub-agent's transcript.
    fn prompt(uuid: &str, second: u32, text: &str) -> Value {
        json!({ "type": "user", "uuid": uuid, "timestamp": format!("2026-12-14T10:00:{second:02}Z"),
            "message": { "role": "user", "content": text } })
    }

    /// The lines Claude Code writes when the main agent resumes the sub-agent
    /// with SendMessage: its message as a meta line from the coordinator, then
    /// a meta line of its own (never shown).
    fn resumed(uuid: &str, second: u32, text: &str) -> [Value; 2] {
        let ts = format!("2026-12-14T11:00:{second:02}Z");
        [
            json!({ "type": "user", "isMeta": true, "uuid": uuid, "timestamp": ts, "origin": { "kind": "coordinator" },
                "message": { "role": "user", "content": format!("The coordinator sent a message while you were working:\n{text}") } }),
            json!({ "type": "user", "isMeta": true, "uuid": format!("{uuid}-r"), "timestamp": ts,
                "message": { "role": "user", "content": "<system-reminder>\nreport through SubagentHandback\n</system-reminder>" } }),
        ]
    }

    /// `config_dir` with the main conversation's transcript and a running `a1`.
    fn lay_out(config_dir: &Path) {
        std::fs::create_dir_all(project(config_dir).join("u1/subagents")).unwrap();
        std::fs::write(project(config_dir).join("u1.jsonl"), "{}\n").unwrap();
        append(
            &agent_file(config_dir),
            &[prompt("p0", 0, "Port the fixes to Android")],
        );
        write_meta(config_dir, false);
    }

    fn main_conversation(w: &Worker) {
        let mut s = Sess::new("main", CWD);
        s.claude_session_id = Some("u1".into());
        s.started = true;
        w.world().sessions.insert("main".into(), s);
    }

    async fn scan(w: &Arc<Worker>) {
        w.with("main", |s| s.last_child_scan = 0);
        w.scan_children("main").await;
    }

    fn the_child(w: &Worker) -> String {
        w.with("main", |s| s.children[0].1.clone()).unwrap()
    }

    /// The statuses written since [`record_calls`].
    fn statuses(w: &Worker) -> Vec<String> {
        recorded(w)
            .into_iter()
            .filter(|(function, _)| function == "session::set-status")
            .map(|(_, payload)| payload["status"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// The (status, reason) pairs written since [`record_calls`].
    fn ends(w: &Worker) -> Vec<(String, Option<String>)> {
        recorded(w)
            .into_iter()
            .filter(|(function, _)| function == "session::set-status")
            .map(|(_, payload)| {
                (
                    payload["status"].as_str().unwrap_or_default().to_string(),
                    payload["reason"].as_str().map(str::to_string),
                )
            })
            .collect()
    }

    fn stopped() -> (String, Option<String>) {
        ("done".into(), Some(STOPPED_REASON.into()))
    }

    /// Claude Code's notice, in the main transcript, that a task stopped
    /// without finishing: delivered (a user line), or queued.
    fn stop_notice(task: &str, at: &str, queued: bool) -> Value {
        let text = format!(
            "<task-notification>\n<task-id>{task}</task-id>\n<status>stopped</status>\n<summary>Background agent \"Android parity\" didn't finish before the previous session ended</summary>\n</task-notification>"
        );
        if queued {
            json!({ "type": "queue-operation", "operation": "enqueue", "timestamp": at, "content": text })
        } else {
            json!({ "type": "user", "uuid": format!("n-{at}"), "timestamp": at, "message": { "role": "user", "content": text } })
        }
    }

    /// Sets when `file` was last written to `ago` before now.
    fn written_ago(file: &Path, ago: std::time::Duration) {
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - ago)
            .unwrap();
    }

    /// `claude` for `w` that lists `agents` as `rows`.
    fn fake_claude(w: &Worker, rows: &str) {
        use std::os::unix::fs::PermissionsExt;
        let bin = &w.config.claude_bin;
        std::fs::write(
            bin,
            format!("#!/bin/sh\ncase \"$1\" in agents) echo '{rows}' ;; esac\n"),
        )
        .unwrap();
        std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A process another test forks meanwhile may hold the file open for
        // writing a moment (ETXTBSY): ready once it runs.
        for _ in 0..100 {
            if std::process::Command::new(bin).status().is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the fake claude never ran");
    }

    /// `a1` opened and running, its prompt read; the main conversation runs
    /// in the background session `ab12cd34`.
    async fn opened_and_running(w: &Arc<Worker>) -> String {
        w.with("main", |s| s.bg = Some("ab12cd34".into()));
        scan(w).await;
        let cid = the_child(w);
        assert!(w.poll_session(&cid).await);
        assert_eq!(w.with(&cid, |c| c.done), Some(false));
        cid
    }

    /// The user messages appended since [`record_calls`], as (entry id, text).
    fn messages(w: &Worker) -> Vec<(String, String)> {
        recorded(w)
            .into_iter()
            .filter(|(function, payload)| {
                function == "session::append" && payload["message"]["role"] == "user"
            })
            .map(|(_, payload)| {
                (
                    payload["entry_id"].as_str().unwrap_or_default().to_string(),
                    payload["message"]["content"][0]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                )
            })
            .collect()
    }

    /// `a1` opened as a child conversation, its prompt read, then finished.
    async fn opened_and_finished(w: &Arc<Worker>, config_dir: &Path) -> String {
        scan(w).await;
        let cid = the_child(w);
        assert!(w.poll_session(&cid).await);
        assert_eq!(
            messages(w),
            [(
                "e_spawn_a1".to_string(),
                "Port the fixes to Android".to_string()
            )]
        );
        write_meta(config_dir, true);
        scan(w).await;
        assert_eq!(statuses(w), ["working", "done"]);
        assert_eq!(w.with(&cid, |c| c.done), Some(true));
        cid
    }

    // Prevents: a sub-agent the main agent resumed after it finished
    // (SendMessage to its id) shown as finished while it runs, its new lines
    // never read: a finished child was never looked at again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_finished_sub_agent_resumed_by_the_main_agent_runs_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let folder = w.config.config_dir.clone();
        lay_out(&folder);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_finished(&w, &folder).await;

        // Nothing changed: no status written, nothing read.
        record_calls(&w);
        scan(&w).await;
        assert_eq!(recorded(&w), vec![]);

        // The main agent resumes it: Claude Code drops `finished` and writes on.
        write_meta(&folder, false);
        append(
            &agent_file(&folder),
            &resumed("m1", 1, "Resume A4b, items 1-9."),
        );
        scan(&w).await;
        assert_eq!(statuses(&w), ["working"]);
        assert_eq!(w.with(&cid, |c| c.done), Some(false));
        assert_eq!(w.known_child("main", "a1"), Some(cid.clone()));
        // Followed as a running one again: the main agent's message shows.
        assert!(w.poll_session(&cid).await);
        assert_eq!(
            messages(&w),
            [("cc_u_m1".to_string(), "Resume A4b, items 1-9.".to_string())]
        );

        // Its new run ends: finished again.
        record_calls(&w);
        write_meta(&folder, true);
        scan(&w).await;
        assert_eq!(statuses(&w), ["done"]);
        assert_eq!(w.with(&cid, |c| c.done), Some(true));
    }

    // A new run that ended before a scan looked: its lines still reach the
    // Chat, and it stays finished.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_resumed_run_that_ended_between_two_scans_is_read_and_stays_finished() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let folder = w.config.config_dir.clone();
        lay_out(&folder);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_finished(&w, &folder).await;

        record_calls(&w);
        append(&agent_file(&folder), &resumed("m1", 1, "One more check."));
        scan(&w).await;
        assert_eq!(statuses(&w), Vec::<String>::new());
        assert_eq!(
            messages(&w),
            [("cc_u_m1".to_string(), "One more check.".to_string())]
        );
        assert_eq!(w.with(&cid, |c| c.done), Some(true));
        // Read once.
        record_calls(&w);
        scan(&w).await;
        assert_eq!(recorded(&w), vec![]);
    }

    // Prevents: sub-agents read in the folder their main conversation left
    // (moved to its account's folder), whose copy no longer changes; and,
    // after a restart, one the main agent resumed there left finished.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sub_agents_are_followed_in_the_folder_their_conversation_moved_to() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let slot = w.config.config_dir.clone();
        lay_out(&slot);
        main_conversation(&w);
        record_calls(&w);
        scan(&w).await;
        let cid = the_child(&w);
        assert!(w.poll_session(&cid).await);
        assert!(w.jsonl_path(&cid).unwrap().starts_with(&slot));

        // The conversation moves to the account's folder (H25): its
        // transcript and `subagents/` are copied there.
        let work = dir.path().join("accounts/work");
        let from = w.claude_config("main");
        w.move_folder("main", &from, Some(&work), None)
            .await
            .unwrap();
        assert!(agent_file(&work).is_file());

        // Claude Code writes the running sub-agent's lines there only.
        record_calls(&w);
        append(
            &agent_file(&work),
            &[prompt("p1", 1, "A note from the main agent")],
        );
        assert!(w.poll_session(&cid).await);
        assert_eq!(
            messages(&w),
            [(
                "cc_u_p1".to_string(),
                "A note from the main agent".to_string()
            )]
        );
        assert_eq!(w.jsonl_path(&cid), Some(agent_file(&work)));
        assert_eq!(w.claude_config(&cid).config_dir_env, Some(work.clone()));
        let old = std::fs::metadata(agent_file(&slot)).unwrap().len();

        // It finishes there; the worker restarts.
        write_meta(&work, true);
        scan(&w).await;
        assert_eq!(w.with(&cid, |c| c.done), Some(true));
        w.save_state();
        w.flush_state().await;
        let again = worker(dir.path());
        again.load_state().await;
        assert_eq!(again.with(&cid, |c| c.done), Some(true));
        assert_eq!(again.jsonl_path(&cid), Some(agent_file(&work)));

        // Resumed by the main agent: its transcript there grows.
        record_calls(&again);
        scan(&again).await;
        assert_eq!(recorded(&again), vec![]);
        write_meta(&work, false);
        append(
            &agent_file(&work),
            &resumed("m2", 2, "Resume after the restart."),
        );
        scan(&again).await;
        assert_eq!(statuses(&again), ["working"]);
        assert!(again.poll_session(&cid).await);
        assert_eq!(
            messages(&again),
            [(
                "cc_u_m2".to_string(),
                "Resume after the restart.".to_string()
            )]
        );
        // The old folder's copy was never written again.
        assert_eq!(std::fs::metadata(agent_file(&slot)).unwrap().len(), old);
    }

    // Prevents: a sub-agent resumed while this worker was away (a deploy)
    // shown as finished while it runs a quiet command: its restored read
    // was at the end already, and only a grown transcript was looked at.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_resumed_while_the_worker_was_away_runs_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let folder = w.config.config_dir.clone();
        lay_out(&folder);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_finished(&w, &folder).await;
        w.save_state();
        w.flush_state().await;

        write_meta(&folder, false);
        append(&agent_file(&folder), &resumed("m1", 14, "Resume A4b."));
        let again = worker(dir.path());
        again.load_state().await;
        record_calls(&again);
        scan(&again).await;
        assert_eq!(statuses(&again), ["working"]);
        // What it wrote meanwhile is not replayed.
        assert!(again.poll_session(&cid).await);
        assert_eq!(messages(&again), []);
        // Looked at once: a later scan finds nothing new.
        scan(&again).await;
        assert_eq!(statuses(&again), ["working"]);
    }

    #[test]
    fn a_stop_notice_names_the_stopped_task_in_each_of_its_forms() {
        let at = "2026-12-14T11:01:13.198Z";
        assert_eq!(stopped_in(&stop_notice("a1", at, false)), ["a1"]);
        assert_eq!(stopped_in(&stop_notice("a1", at, true)), ["a1"]);
        let queued = json!({ "type": "attachment", "timestamp": at, "attachment": {
            "type": "queued_command", "prompt": stop_notice("a1", at, true)["content"] } });
        assert_eq!(stopped_in(&queued), ["a1"]);
        // Finished: the `.meta.json` says so. A monitor's event has no status.
        let completed = json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content":
            "<task-notification>\n<task-id>a1</task-id>\n<status>completed</status>\n</task-notification>" } });
        assert!(stopped_in(&completed).is_empty());
        let event = json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content":
            "<task-notification>\n<task-id>b1</task-id>\n<event>line</event>\n</task-notification>" } });
        assert!(stopped_in(&event).is_empty());
    }

    #[test]
    fn ps_elapsed_times_read_on_linux_and_macos() {
        assert_eq!(parse_etime("05:07"), Some(307_000));
        assert_eq!(parse_etime("      33:21\n"), Some(2_001_000));
        assert_eq!(parse_etime("01:02:03"), Some(3_723_000));
        assert_eq!(parse_etime("2-01:02:03"), Some(176_523_000));
        assert_eq!(parse_etime(""), None);
        assert_eq!(parse_etime("ELAPSED"), None);
        assert_eq!(parse_etime("1:2:3:4"), None);
    }

    // Prevents: a sub-agent whose Claude Code process ended under it (a
    // restart) shown as running for good: its `.meta.json` never says
    // `finished`, and Claude Code says so only in the main transcript.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_claude_code_says_stopped_ends_and_a_resume_revives_it() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let folder = w.config.config_dir.clone();
        lay_out(&folder);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_running(&w).await;
        // A turn runs: the notice does not wake Claude Code here.
        w.with("main", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", now_ms()))
        });
        assert!(w.poll_session("main").await);

        // Claude Code restarted: it queues the notice, then delivers it.
        record_calls(&w);
        let main_file = project(&folder).join("u1.jsonl");
        append(
            &main_file,
            &[
                stop_notice("a1", "2026-12-14T10:59:13.198Z", true),
                stop_notice("a1", "2026-12-14T10:59:13.364Z", false),
            ],
        );
        assert!(w.poll_session("main").await);
        assert_eq!(ends(&w), [stopped()]);
        assert_eq!(w.with(&cid, |c| c.done), Some(true));

        // The main agent resumes it: running again.
        record_calls(&w);
        write_meta(&folder, false);
        append(
            &agent_file(&folder),
            &resumed("m1", 14, "Resume where you stopped."),
        );
        scan(&w).await;
        assert_eq!(statuses(&w), ["working"]);

        // A notice older than its newest line (it was resumed since) does nothing.
        record_calls(&w);
        assert!(w.poll_session(&cid).await);
        append(
            &main_file,
            &[stop_notice("a1", "2026-12-14T11:00:05.000Z", false)],
        );
        assert!(w.poll_session("main").await);
        assert_eq!(ends(&w), vec![]);
        assert_eq!(w.with(&cid, |c| c.done), Some(false));
    }

    // Prevents: sub-agents left running when this worker starts Claude Code
    // again (a move to the account's folder, another model): their process
    // is gone, and Claude Code may say nothing about them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sub_agents_last_written_before_claude_code_started_again_end() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        lay_out(&w.config.config_dir);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_running(&w).await;
        let file = agent_file(&w.config.config_dir);

        // Written since the process started: kept.
        record_calls(&w);
        let minute_ago = SystemTime::now() - Duration::from_secs(60);
        w.end_children_stopped_before("main", minute_ago, "test")
            .await;
        assert_eq!(recorded(&w), vec![]);
        assert_eq!(w.with(&cid, |c| c.done), Some(false));

        written_ago(&file, Duration::from_secs(5));
        w.end_children_stopped_before("main", SystemTime::now(), "test")
            .await;
        assert_eq!(ends(&w), [stopped()]);
        assert_eq!(w.with(&cid, |c| c.done), Some(true));
    }

    // Prevents: a sub-agent left running because its transcript was last
    // written just before Claude Code started again, in the same
    // millisecond: compared in whole milliseconds, the write read as one
    // made after the start (the flaky end of
    // `after_a_restart_sub_agents_of_a_gone_claude_code_process_end`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_transcript_written_just_before_the_start_ends_its_sub_agent() {
        // Half a millisecond into a millisecond, well after the lines.
        let started =
            timestamp_ms("2026-12-14T11:00:10Z").map(at_ms).unwrap() + Duration::from_micros(500);
        for (written, ends_it) in [
            (started - Duration::from_micros(300), true),
            (started + Duration::from_micros(300), false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path());
            lay_out(&w.config.config_dir);
            main_conversation(&w);
            record_calls(&w);
            let cid = opened_and_running(&w).await;
            let file = agent_file(&w.config.config_dir);
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(written)
                .unwrap();
            assert_eq!(modified_at(&file), Some(written), "kept to the microsecond");
            assert_eq!(
                modified_ms(&file),
                epoch_ms(started),
                "the same millisecond"
            );
            record_calls(&w);
            w.end_children_stopped_before("main", started, "test").await;
            let expected = if ends_it { vec![stopped()] } else { vec![] };
            assert_eq!(ends(&w), expected, "{written:?}");
            assert_eq!(w.with(&cid, |c| c.done), Some(ends_it));
        }
    }

    /// `ms` milliseconds after the epoch.
    fn at_ms(ms: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(ms)
    }

    // Prevents: a sub-agent the new Claude Code resumed just after its
    // transcript was looked at ended as stopped: its resume was read, then
    // ignored.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_resumed_while_its_stop_is_looked_at_keeps_running() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        lay_out(&w.config.config_dir);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_running(&w).await;
        let file = agent_file(&w.config.config_dir);

        // Its resume (11:00:14) is written after Claude Code started again
        // (11:00:10), but the file's time is still the one looked at.
        let started = timestamp_ms("2026-12-14T11:00:10Z").map(at_ms).unwrap();
        append(&file, &resumed("m1", 14, "Go on."));
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(started - Duration::from_secs(60))
            .unwrap();
        record_calls(&w);
        w.end_children_stopped_before("main", started, "test").await;
        assert_eq!(ends(&w), []);
        assert_eq!(w.with(&cid, |c| c.done), Some(false));
    }

    #[tokio::test]
    async fn late_cleanup_keeps_a_child_that_wrote_after_boot() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        lay_out(&w.config.config_dir);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_running(&w).await;
        w.with("main", |s| s.way = Way::Stream);
        let booted = SystemTime::now() - Duration::from_secs(60);
        written_ago(&agent_file(&w.config.config_dir), Duration::from_secs(5));
        w.end_children_of_a_gone_process("main", booted).await;
        assert_eq!(w.with(&cid, |c| c.done), Some(false));
    }

    // Prevents: after this worker restarts, sub-agents saved as running kept
    // `working` though the conversation's Claude Code is gone or restarted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn after_a_restart_sub_agents_of_a_gone_claude_code_process_end() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let folder = w.config.config_dir.clone();
        lay_out(&folder);
        main_conversation(&w);
        record_calls(&w);
        let cid = opened_and_running(&w).await;
        w.save_state();
        w.flush_state().await;
        let restored = || async {
            let again = worker(dir.path());
            again.load_state().await;
            assert_eq!(again.with(&cid, |c| c.done), Some(false));
            record_calls(&again);
            again
        };

        // Claude Code cannot be asked: left as it is.
        let again = restored().await;
        again
            .end_children_of_a_gone_process("main", SystemTime::now())
            .await;
        assert_eq!(recorded(&again), vec![]);

        // Still running, in a process that started after its last line:
        // ended. One it wrote since that start is kept.
        let process = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let rows = format!(
            "[{{\"id\":\"ab12cd34\",\"pid\":{},\"status\":\"busy\",\"state\":\"working\"}}]",
            process.id()
        );
        fake_claude(&again, &rows);
        again
            .end_children_of_a_gone_process("main", SystemTime::now())
            .await;
        assert_eq!(recorded(&again), vec![]);
        written_ago(&agent_file(&folder), std::time::Duration::from_secs(60));
        let again = restored().await;
        fake_claude(&again, &rows);
        again
            .end_children_of_a_gone_process("main", SystemTime::now())
            .await;
        assert_eq!(ends(&again), [stopped()]);
        let mut process = process;
        let _ = process.kill();
        let _ = process.wait();

        // Not running any more: every running one ends.
        append(&agent_file(&folder), &[prompt("p2", 2, "fresh")]);
        let again = restored().await;
        fake_claude(&again, "[]");
        again
            .end_children_of_a_gone_process("main", SystemTime::now())
            .await;
        assert_eq!(ends(&again), [stopped()]);
        assert_eq!(again.with(&cid, |c| c.done), Some(true));
    }
}
