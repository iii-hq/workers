//! Chat turns: starting (or resuming) the background session, pasting the
//! prompt, following slash commands, stopping, and noticing a turn Claude
//! Code ended without saying so.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::cli::bg::{self, Started};
use crate::cli::config::{NS, PROVIDER};
use crate::cli::pane::{self, Pane};
use crate::cli::sess::{LAUNCH_VERSION, LastEnd, Launch, Turn, Want};
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

const READY_TIMEOUT_MS: u64 = 45_000;
/// What a retried turn types: Claude Code goes on from its own transcript,
/// where the failed request's prompt still is.
pub const RETRY_PROMPT: &str = "continue";
const CANCEL_GRACE_MS: u64 = 8_000;
/// A slash command that wrote nothing to the transcript in this long opened a screen.
const SLASH_GRACE_MS: u64 = 6_000;
/// A turn whose session sits idle at the prompt this long, with nothing new, ended without telling us.
const IDLE_END_MS: u64 = 30_000;
/// How long the start waits for the harness to resume the turns it left
/// running, and how often it asks.
const HARNESS_WAIT_MS: u64 = 30_000;
const HARNESS_POLL_MS: u64 = 500;

#[derive(Debug)]
pub enum EnsureError {
    NotTrusted,
    Failed(String),
}

impl Worker {
    // -----------------------------------------------------------------------
    // The background session

    fn launch_flags(&self, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let mut flags = vec![
            "--settings".to_string(),
            self.config.settings_file().to_string_lossy().into_owned(),
        ];
        if let Some(model) = model {
            flags.extend(["--model".to_string(), model.to_string()]);
        }
        if let Some(effort) = effort {
            flags.extend(["--effort".to_string(), effort.to_string()]);
        }
        flags.extend(self.config.claude_args.iter().cloned());
        flags
    }

    /// The attach client of a running session, attaching one when needed.
    async fn attach(&self, id: &str, bg_id: &str) -> Result<Arc<Pane>, String> {
        if let Some(pane) = self.pane(id).filter(|p| p.id == bg_id) {
            return Ok(pane);
        }
        let pane = Pane::attach(&self.config, bg_id).map_err(|e| e.to_string())?;
        self.set_pane(id, Some(pane.clone()));
        Ok(pane)
    }

    /// Starts Claude Code for the conversation, unless its background session
    /// already runs as this turn wants it. Another model or effort from the
    /// Chat's pickers restarts it between turns: Claude Code continues the
    /// conversation in a copy of the session (a new id), and nothing the
    /// person set as a default changes. A session that stopped (Claude Code
    /// stops idle ones after a while) is continued as it was.
    pub async fn ensure_claude(
        self: &Arc<Self>,
        id: &str,
        want: &Want,
    ) -> Result<bool, EnsureError> {
        // Before anything starts or is typed: a pinned account without the
        // stream proxy, or a boot that wrote no settings (worker.rs).
        if let Some(reason) = self.launch_refusal(id) {
            return Err(EnsureError::Failed(reason));
        }
        let Some((bg_id, claude, started, launch, cwd)) = self.with(id, |s| {
            (
                s.bg.clone(),
                s.claude_session_id.clone(),
                s.started,
                s.launch.clone(),
                s.cwd.clone(),
            )
        }) else {
            return Err(EnsureError::Failed("conversation gone".into()));
        };
        let hooks = self.hooks_on.load(std::sync::atomic::Ordering::SeqCst);
        let stream = self.stream_on.load(std::sync::atomic::Ordering::SeqCst);
        let running = match (&bg_id, self.pane(id)) {
            (Some(bg_id), Some(pane)) if &pane.id == bg_id => true,
            (Some(bg_id), _) => bg::find(&self.config, bg_id)
                .await
                .map_err(|e| EnsureError::Failed(e.to_string()))?
                .is_some(),
            _ => false,
        };
        let fits_flags = launch.as_ref().is_some_and(|l| {
            l.version == LAUNCH_VERSION
                && want
                    .model
                    .as_ref()
                    .is_none_or(|m| Some(m) == l.model.as_ref())
                && want
                    .effort
                    .as_ref()
                    .is_none_or(|e| Some(e) == l.effort.as_ref())
        });
        let fits_setup = launch
            .as_ref()
            .is_some_and(|l| l.hooks == hooks && l.stream == stream);
        if running && fits_flags && fits_setup {
            if let Some(bg_id) = &bg_id {
                self.attach(id, bg_id).await.map_err(EnsureError::Failed)?;
            }
            return Ok(false);
        }
        let model = want
            .model
            .clone()
            .or_else(|| launch.as_ref().and_then(|l| l.model.clone()));
        let effort = want
            .effort
            .clone()
            .or_else(|| launch.as_ref().and_then(|l| l.effort.clone()));
        if running && let Some(bg_id) = &bg_id {
            self.set_pane(id, None);
            if let Err(error) = bg::stop(&self.config, bg_id).await {
                tracing::warn!(%error, "stopping the background session to restart it failed");
            }
        }
        let has_transcript = started && claude.is_some() && self.jsonl_path(id).is_some();
        let cwd_path = Path::new(&cwd);
        let flags = self.launch_flags(model.as_deref(), effort.as_deref());
        let result = match (&claude, has_transcript) {
            // The same session again (it reads its settings file anew).
            (Some(uuid), true) if fits_flags => {
                bg::start(&self.config, cwd_path, Some(uuid), &[]).await
            }
            // A copy with the new model or effort.
            (Some(uuid), true) => bg::start(&self.config, cwd_path, Some(uuid), &flags).await,
            _ => bg::start(&self.config, cwd_path, None, &flags).await,
        };
        let (new_bg, new_claude) = match result {
            Ok(Started::Ok { id: b, session_id }) => (b, session_id),
            Ok(Started::NotTrusted) => return Err(EnsureError::NotTrusted),
            Err(error) => return Err(EnsureError::Failed(error.to_string())),
        };
        if let Some(old) = bg_id.as_ref().filter(|old| **old != new_bg) {
            // The old session ended above; its conversation stays on disk.
            if let Err(error) = bg::rm(&self.config, old).await {
                tracing::debug!(%error, "removing the previous background session failed");
            }
        }
        let copy = claude.as_ref().is_some_and(|c| *c != new_claude);
        self.with(id, |s| {
            s.bg = Some(new_bg.clone());
            s.claude_session_id = Some(new_claude.clone());
            s.started = true;
            s.launch = Some(Launch {
                version: LAUNCH_VERSION,
                hooks,
                stream,
                model: model.clone(),
                effort: effort.clone(),
            });
            if copy {
                // The copy's transcript starts with the conversation so far:
                // read it from the start, skipping what was handled.
                s.offset = 0;
                s.partial.clear();
                s.tail_bytes = None;
                s.floor = s.last_ts.clone();
            }
        });
        self.save_state();
        let how = format!(
            "{}{}",
            model
                .as_deref()
                .map(crate::cli::catalog::model_name)
                .unwrap_or_else(|| "default model".into()),
            effort
                .as_deref()
                .map(|e| format!(", {e} effort"))
                .unwrap_or_default()
        );
        tracing::info!(
            session = %id, bg = %new_bg, claude = %new_claude, %cwd, %how,
            "{}", if claude.is_none() { "started claude in the background" } else if copy { "restarted claude as a copy" } else { "continued claude" }
        );
        let line = if claude.is_none() {
            format!(
                "Claude Code is running in the background ({how}). To open the same terminal: claude attach {new_bg}"
            )
        } else {
            format!(
                "Restarted Claude Code ({how}); the conversation goes on. To open the same terminal: claude attach {new_bg}"
            )
        };
        self.notice(id, &line).await;
        let pane = self
            .attach(id, &new_bg)
            .await
            .map_err(EnsureError::Failed)?;
        let until = now_ms() + READY_TIMEOUT_MS;
        while now_ms() < until {
            if !pane.alive() {
                return Err(EnsureError::Failed(
                    "the background session ended as it started".into(),
                ));
            }
            if pane::shows_prompt(&pane.screen()) {
                break;
            }
            sleep_ms(300).await;
        }
        Ok(true)
    }

    // -----------------------------------------------------------------------
    // Turns

    /// `<ns>::harness::turn`.
    pub async fn on_turn(self: &Arc<Self>, payload: Value) -> Value {
        let session_id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let turn_id = payload["turn_id"].as_str().unwrap_or_default().to_string();
        if session_id.is_empty() || turn_id.is_empty() {
            return json!({ "accepted": false });
        }
        if self.with(&session_id, |s| s.parent.is_some()) == Some(true) {
            tracing::info!(turn = %turn_id, "turn refused: the conversation is a sub-agent's");
            return json!({ "accepted": false });
        }
        let created = {
            let mut w = self.world();
            if w.sessions.contains_key(&session_id) {
                false
            } else {
                let cwd = payload["cwd"]
                    .as_str()
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "/".into());
                w.sessions.insert(
                    session_id.clone(),
                    crate::cli::sess::Sess::new(&session_id, &cwd),
                );
                true
            }
        };
        // The account the harness resolved for this turn (none without tmux),
        // which the stream proxy signs the conversation's requests with.
        let account = crate::cli::accounts::SessAccount::from_turn(&payload);
        let moved = self
            .with(&session_id, |s| {
                s.failure = None;
                let moved = s.account != account;
                if moved {
                    tracing::info!(session = %session_id, from = ?s.account.as_ref().map(|a| &a.id), to = ?account.as_ref().map(|a| &a.id), "the conversation's Claude Code account changed");
                }
                s.account = account;
                moved
            })
            .unwrap_or(false);
        if created || moved {
            self.save_state();
        }
        // `harness::retry` re-runs a failed turn without a new message: Claude
        // Code goes on from its own transcript.
        let message = if payload["retry"] == true {
            json!({ "role": "user", "content": [{ "type": "text", "text": RETRY_PROMPT }] })
        } else {
            payload["message"].clone()
        };
        enum Plan {
            Follow { wake: bool, ended: bool },
            Answer,
            Run,
        }
        let plan = self.with(&session_id, |s| {
            if let Some(old) = &s.turn {
                tracing::info!(old = %old.id, new = %turn_id, "turn replaced");
            }
            let mut turn = Turn::new(&turn_id, now_ms());
            let plan = if let Some(key) = s.external.pop_front() {
                // A prompt typed in the terminal, or output Claude Code started by itself: already running there.
                turn.prompt_seen = true;
                turn.wake = key.starts_with("cc_wake_");
                if turn.wake {
                    s.waking = false;
                }
                let ended = std::mem::take(&mut s.ended_without_turn);
                Plan::Follow {
                    wake: turn.wake,
                    ended,
                }
            } else if !s.asks.is_empty() {
                // Claude Code waits in a hook: this message answers its card.
                turn.prompt_seen = true;
                Plan::Answer
            } else {
                Plan::Run
            };
            s.turn = Some(turn);
            plan
        });
        match plan {
            Some(Plan::Follow { wake, ended }) => {
                tracing::info!(turn = %turn_id, "turn follows {}", if wake { "output that started by itself" } else { "a prompt typed in the terminal" });
                if ended {
                    // Claude Code finished before this turn started.
                    let (me, sid, tid) = (self.clone(), session_id.clone(), turn_id.clone());
                    tokio::spawn(async move {
                        sleep_ms(300).await;
                        if me.with(&sid, |s| s.turn_id()).flatten().as_deref() == Some(tid.as_str())
                        {
                            me.end_turn(&sid, "completed", json!({}), false).await;
                        }
                    });
                }
            }
            Some(Plan::Answer) => {
                tracing::info!(turn = %turn_id, "turn answers a question card");
                let (me, sid, message) = (self.clone(), session_id.clone(), message.clone());
                tokio::spawn(async move { me.answer_by_message(&sid, &message).await });
            }
            Some(Plan::Run) => {
                let provider = payload["provider"].as_str();
                let want = Want {
                    model: if provider.is_none_or(|p| p == PROVIDER) {
                        payload["model"]
                            .as_str()
                            .and_then(crate::cli::catalog::model_id)
                    } else {
                        None
                    },
                    effort: payload["thinking_level"]
                        .as_str()
                        .and_then(crate::cli::catalog::effort_for)
                        .map(str::to_string),
                };
                tracing::info!(turn = %turn_id, model = ?want.model, effort = ?want.effort, retry = payload["retry"] == true, "turn");
                let (me, sid, message) = (self.clone(), session_id.clone(), message.clone());
                tokio::spawn(async move { me.run_turn(&sid, &message, want).await });
            }
            None => return json!({ "accepted": false }),
        }
        json!({ "accepted": true })
    }

    fn turn_is(&self, id: &str, turn_id: &str) -> bool {
        self.with(id, |s| s.turn.as_ref().is_some_and(|t| t.id == turn_id)) == Some(true)
    }

    async fn run_turn(self: &Arc<Self>, id: &str, message: &Value, want: Want) {
        let Some(turn_id) = self.with(id, |s| s.turn_id()).flatten() else {
            return;
        };
        match self.ensure_claude(id, &want).await {
            Ok(_) => {}
            Err(EnsureError::NotTrusted) => {
                if !self.trust_then_start(id, &want).await {
                    return;
                }
            }
            Err(EnsureError::Failed(reason)) => {
                tracing::warn!(%reason, "starting Claude Code failed");
                if self.turn_is(id, &turn_id) {
                    self.end_turn(
                        id,
                        "failed",
                        json!({ "reason": format!("Could not start Claude Code: {reason}"), "error_kind": "agent_exited" }),
                        false,
                    )
                    .await;
                }
                return;
            }
        }
        // The turn that types the prompt: the Chat's, or the one a trust card's answer opened.
        let Some(turn_id) = self.with(id, |s| s.turn_id()).flatten() else {
            return;
        };
        let text = self.prompt_for(id, message).await;
        if !self.turn_is(id, &turn_id) {
            return;
        }
        if text.trim().is_empty() {
            self.end_turn(
                id,
                "failed",
                json!({ "reason": "The message was empty when it reached Claude Code." }),
                false,
            )
            .await;
            return;
        }
        let mut prompt = text.clone();
        let trimmed = text.trim();
        if trimmed.starts_with('/')
            && trimmed
                .chars()
                .nth(1)
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            // A slash command: it may answer in the transcript, run as a prompt, or open a screen.
            let rest = &trimmed[1..];
            let (name, args) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
            if let Some(target) = crate::cli::catalog::alias(name) {
                prompt = format!("/{target}{args}");
            }
            self.with(id, |s| {
                if let Some(t) = &mut s.turn {
                    t.slash = true;
                }
            });
            self.watch_slash(id, &turn_id);
        }
        let typed = match self.pane(id) {
            Some(pane) => pane
                .paste_and_enter(&prompt)
                .await
                .map_err(|e| e.to_string()),
            None => Err("no terminal attached".to_string()),
        };
        if let Err(error) = typed {
            tracing::warn!(%error, "typing the prompt failed");
            self.end_turn(
                id,
                "failed",
                json!({ "reason": format!("Could not reach Claude Code: {error}"), "error_kind": "agent_exited" }),
                false,
            )
            .await;
        }
    }

    /// The folder is not trusted yet: asks the person on a card, trusts it
    /// the way the terminal would, and starts Claude Code. Answers whether
    /// Claude Code runs now.
    async fn trust_then_start(self: &Arc<Self>, id: &str, want: &Want) -> bool {
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        let question = format!(
            "{}{}",
            crate::cli::cards::TRUST_PREFIX,
            crate::cli::util::random_hex(6)
        );
        let request = crate::cli::ask::trust_card(&cwd);
        let answer = self
            .open_card(id, &question, request, crate::cli::hooks::Abort::default())
            .await;
        let allowed = answer.as_ref().is_some_and(|a| {
            !a.cancelled
                && crate::cli::ask::chosen(&card_answer_json(a)) == Some(crate::cli::ask::TRUST)
        });
        let fail = |reason: String| async move {
            if self.with(id, |s| s.turn.is_some()) == Some(true) {
                self.end_turn(id, "failed", json!({ "reason": reason }), false)
                    .await;
            }
        };
        if !allowed {
            self.notice(
                id,
                "Claude Code does not open in a folder you do not trust.",
            )
            .await;
            fail("The folder was not trusted.".into()).await;
            return false;
        }
        match bg::trust_folder(&self.config, Path::new(&cwd)).await {
            Ok(true) => {
                self.notice(id, &format!("Claude Code now trusts the folder {cwd}."))
                    .await
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "trusting the folder failed"),
        }
        match self.ensure_claude(id, want).await {
            Ok(_) => {
                // The prompt about to be typed is the worker's, in the running turn.
                self.with(id, |s| {
                    if let Some(t) = &mut s.turn {
                        t.prompt_seen = false;
                    }
                });
                true
            }
            Err(EnsureError::NotTrusted) => {
                fail("Claude Code still does not trust the folder.".into()).await;
                false
            }
            Err(EnsureError::Failed(reason)) => {
                fail(format!("Could not start Claude Code: {reason}")).await;
                false
            }
        }
    }

    /// Ends the running turn. `keep_cards`: the turn ends because a card
    /// opened, which stays open for its answer.
    pub async fn end_turn(
        self: &Arc<Self>,
        id: &str,
        status: &str,
        extra: Value,
        keep_cards: bool,
    ) {
        let Some((turn, asks, failure, model)) = self
            .with(id, |s| {
                let turn = s.turn.take()?;
                s.last_end = Some(LastEnd {
                    at: now_ms(),
                    wake: turn.wake,
                });
                let asks = if keep_cards {
                    Vec::new()
                } else {
                    std::mem::take(&mut s.asks)
                };
                let model = s.launch.as_ref().and_then(|l| l.model.clone());
                // A turn that ends for a card goes on after its answer.
                let failure = if keep_cards { None } else { s.failure.take() };
                Some((turn, asks, failure, model))
            })
            .flatten()
        else {
            return;
        };
        // A limit, an account without a token, an API error: the turn fails,
        // with the row the Chat draws (its limit card, for a limit). Stopped,
        // it is cancelled all the same.
        let (status, extra) = match failure {
            Some(failure) if status != "cancelled" => {
                tracing::info!(turn = %turn.id, code = failure.code(), "the turn failed");
                self.write(
                    "session::append",
                    json!({
                        "session_id": id,
                        "entry_id": format!("cc_e_{}", turn.id),
                        "custom": failure.row(model.as_deref()),
                        "origin": { "turn_id": turn.id },
                    }),
                )
                .await;
                let reason = failure.reason();
                (
                    "failed",
                    json!({ "reason": reason, "result_error": reason, "failure": failure.report() }),
                )
            }
            _ => (status, extra),
        };
        if !keep_cards {
            // A card the turn leaves open has nobody left to answer it, also one
            // a previous worker opened (the harness keeps it open after the turn).
            for (question, mut pending) in asks {
                self.withdraw_card(id, &question);
                if let Some(tx) = pending.tx.take() {
                    let _ = tx.send(Some(crate::cli::sess::CardAnswer {
                        cancelled: true,
                        ..Default::default()
                    }));
                }
            }
            let (me, sid, tid) = (self.clone(), id.to_string(), turn.id.clone());
            tokio::spawn(async move {
                if let Ok(list) = me
                    .call("harness::ask::list", json!({ "session_id": sid }), 10_000)
                    .await
                {
                    for e in list["entries"].as_array().into_iter().flatten() {
                        if e["state"] == "open"
                            && e["turn_id"] == tid.as_str()
                            && let Some(q) = e["question_id"].as_str()
                        {
                            me.withdraw_card(&sid, q);
                        }
                    }
                }
            });
        }
        let mut payload =
            json!({ "session_id": id, "turn_id": turn.id, "kind": "completed", "status": status });
        if let Value::Object(extra) = extra {
            for (k, v) in extra {
                payload[k] = v;
            }
        }
        match self.call("harness::turn::report", payload, 10_000).await {
            Ok(answer) => {
                tracing::info!(turn = %turn.id, %status, stale = answer["stale"] == true, "turn ended")
            }
            Err(error) => tracing::warn!(%error, "harness::turn::report failed"),
        }
    }

    /// `<ns>::harness::cancel`: Escape in the session, then the turn ends
    /// (as cancelled) when Claude Code does not say so first.
    pub async fn on_cancel(self: &Arc<Self>, payload: Value) -> Value {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let turn_id = payload["turn_id"].as_str().unwrap_or_default().to_string();
        if !self.turn_is(&id, &turn_id) {
            return json!({ "cancelling": false });
        }
        if let Some(pane) = self.pane(&id) {
            let _ = pane.escape();
        }
        let me = self.clone();
        tokio::spawn(async move {
            sleep_ms(CANCEL_GRACE_MS).await;
            if me.turn_is(&id, &turn_id) {
                me.end_turn(&id, "cancelled", json!({}), false).await;
            }
        });
        json!({ "cancelling": true })
    }

    // -----------------------------------------------------------------------
    // Output that starts without a prompt (a background task ending, a wake-up)

    /// Whether Claude Code is answering with no Chat turn for it, and none on the way.
    pub fn needs_wake(&self, id: &str) -> bool {
        self.with(id, |s| {
            // A card waiting for its answer: Claude Code is still in the turn that asked.
            s.parent.is_none()
                && s.turn.is_none()
                && !s.waking
                && s.external.is_empty()
                && s.asks.is_empty()
        }) == Some(true)
    }

    /// Opens a Chat turn for output Claude Code started by itself: a notice
    /// (not a message from the person) sent with `harness::send`, so the Chat
    /// shows the conversation working and its Stop reaches the session. The
    /// turn is not typed into Claude Code; it ends on Claude Code's
    /// turn_duration, as any other.
    pub async fn wake(self: &Arc<Self>, id: &str, reason: &str) {
        if !self.needs_wake(id) {
            return;
        }
        let key = format!("cc_wake_{}", uuid::Uuid::new_v4());
        self.with(id, |s| {
            s.waking = true;
            s.woke_for = Some(reason.to_string());
            s.ended_without_turn = false;
            s.external.push_back(key.clone());
        });
        tracing::info!(session = %id, %reason, "Claude Code answers without a prompt; opening a turn");
        let sent = self
            .call(
                "harness::send",
                json!({
                    "harness": NS,
                    "session_id": id,
                    "idempotency_key": key,
                    "message": {
                        "role": "custom", "custom_type": "notice",
                        "content": [{ "type": "text", "text": reason }],
                        "details": { "reason": "info", "message": reason },
                        "timestamp": now_ms(),
                    },
                }),
                30_000,
            )
            .await;
        if let Err(error) = sent {
            tracing::warn!(%error, "harness::send of a wake failed");
            self.with(id, |s| {
                s.external.retain(|k| k != &key);
                s.waking = false;
            });
        }
    }

    // -----------------------------------------------------------------------
    // Slash commands and the screens they open

    /// Follows a slash command from the Chat. Claude Code answers it in the
    /// transcript (handled there) or runs it as a prompt (a turn like any
    /// other); a command that opens a screen in the terminal gets the screen
    /// copied into the Chat, and closed. One that shows nothing ends once the
    /// session sits idle.
    fn watch_slash(self: &Arc<Self>, id: &str, turn_id: &str) {
        let (me, id, turn_id) = (self.clone(), id.to_string(), turn_id.to_string());
        tokio::spawn(async move {
            let started = now_ms();
            sleep_ms(1_200).await;
            loop {
                let open = me.with(&id, |s| {
                    s.turn
                        .as_ref()
                        .is_some_and(|t| t.id == turn_id && !t.command_seen)
                });
                if open != Some(true) {
                    return;
                }
                let capture = me.pane(&id).map(|p| p.screen()).unwrap_or_default();
                if let Some(screen) = pane::screen_of(&capture) {
                    me.with(&id, |s| {
                        if let Some(t) = &mut s.turn {
                            t.command_seen = true;
                        }
                        // Closing it writes "… dismissed" or "… cancelled" to the transcript.
                        s.quiet_until = now_ms() + 5_000;
                    });
                    tracing::info!(session = %id, "a command opened a screen; copying it into the Chat and closing it");
                    me.command_output(&id, &screen, true).await;
                    me.close_screen(&id).await;
                    if me.turn_is(&id, &turn_id) {
                        me.end_turn(&id, "completed", json!({}), false).await;
                    }
                    return;
                }
                if now_ms() - started > SLASH_GRACE_MS && pane::idle_screen(&capture) {
                    me.end_turn(&id, "completed", json!({}), false).await;
                    return;
                }
                sleep_ms(700).await;
            }
        });
    }

    /// Closes the screen in the session: Escape while one shows (twice on an
    /// empty prompt would open Rewind).
    async fn close_screen(&self, id: &str) {
        for _ in 0..3 {
            let Some(pane) = self.pane(id) else {
                return;
            };
            if pane::screen_of(&pane.screen()).is_none() {
                return;
            }
            let _ = pane.escape();
            sleep_ms(600).await;
        }
    }

    // -----------------------------------------------------------------------
    // Liveness, and turns picked up after a restart

    pub async fn liveness(self: &Arc<Self>) {
        let running: Vec<(String, Turn, bool, u64, Option<String>)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.started)
                .filter_map(|s| {
                    s.turn.clone().map(|t| {
                        (
                            s.session_id.clone(),
                            t,
                            !s.asks.is_empty(),
                            s.last_activity,
                            s.bg.clone(),
                        )
                    })
                })
                .collect()
        };
        for (id, turn, asking, last_activity, bg_id) in running {
            if now_ms() - turn.started_at < 5_000 {
                continue;
            }
            let pane = match self.pane(&id) {
                Some(pane) => pane,
                None => {
                    // The attach client left: the session ended, or only the client did.
                    let alive = match &bg_id {
                        Some(b) => bg::find(&self.config, b).await.ok().flatten().is_some(),
                        None => false,
                    };
                    match (alive, &bg_id) {
                        (true, Some(b)) => match self.attach(&id, b).await {
                            Ok(pane) => pane,
                            Err(_) => continue,
                        },
                        _ => {
                            if self.turn_is(&id, &turn.id) {
                                self.end_turn(&id, "failed", json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }), false).await;
                            }
                            continue;
                        }
                    }
                }
            };
            // A turn Claude Code ended without a turn_duration (a command, an error): the session sits idle.
            if !turn.prompt_seen || asking {
                continue;
            }
            if now_ms()
                - last_activity
                    .max(turn.started_at)
                    .max(pane.last_output_ms())
                < IDLE_END_MS
            {
                continue;
            }
            if !pane::idle_screen(&pane.screen()) {
                self.with(&id, |s| {
                    if let Some(t) = &mut s.turn {
                        t.idle_since = None;
                    }
                });
                continue;
            }
            // Idle on two checks in a row: a session that just closed a dialog has not written its transcript yet.
            let first = self.with(&id, |s| match &mut s.turn {
                Some(t) if t.id == turn.id && t.idle_since.is_none() => {
                    t.idle_since = Some(now_ms());
                    true
                }
                _ => false,
            });
            if first == Some(true) {
                continue;
            }
            tracing::info!(turn = %turn.id, "turn ended: the session sits idle at its prompt");
            self.end_turn(&id, "completed", json!({}), false).await;
        }
    }

    /// After a restart, the turns the harness still runs for this worker's
    /// conversations: picked up again so their end is reported (the worker
    /// keeps a turn in memory only), or ended now if Claude Code finished
    /// meanwhile.
    /// `harness::status` of a conversation, asked again every half second
    /// while the harness has not registered it, for at most `wait_ms` (shared
    /// by every conversation the start resumes).
    async fn harness_status(&self, id: &str, wait_ms: &mut u64) -> anyhow::Result<Value> {
        loop {
            match self
                .call("harness::status", json!({ "session_id": id }), 10_000)
                .await
            {
                Err(error)
                    if *wait_ms > 0 && format!("{error:#}").contains("function_not_found") =>
                {
                    sleep_ms(HARNESS_POLL_MS).await;
                    *wait_ms = wait_ms.saturating_sub(HARNESS_POLL_MS);
                }
                other => return other,
            }
        }
    }

    pub async fn resume_turns(self: &Arc<Self>) {
        let ids: Vec<(String, Option<String>)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.turn.is_none())
                .map(|s| (s.session_id.clone(), s.bg.clone()))
                .collect()
        };
        // The engine starts this worker and the harness together, and the
        // harness can come second: its status is waited for, a while.
        let mut wait_ms = HARNESS_WAIT_MS;
        for (id, bg_id) in ids {
            self.withdraw_stale_trust_cards(&id).await;
            let status = match self.harness_status(&id, &mut wait_ms).await {
                Ok(status) => status,
                Err(error) => {
                    tracing::warn!(%error, session = %id, "harness::status failed");
                    continue;
                }
            };
            let Some(turn_id) = status["turn_id"]
                .as_str()
                .filter(|_| status["status"] == "running")
            else {
                continue;
            };
            self.with(&id, |s| {
                let mut t = Turn::new(turn_id, now_ms());
                t.prompt_seen = true;
                s.turn = Some(t);
            });
            let running = match &bg_id {
                Some(b) => bg::find(&self.config, b).await.ok().flatten().is_some(),
                None => false,
            };
            if !running {
                self.end_turn(
                    &id,
                    "failed",
                    json!({ "reason": "Claude Code exited.", "error_kind": "agent_exited" }),
                    false,
                )
                .await;
            } else if self.idle_in_transcript(&id) {
                self.end_turn(&id, "completed", json!({}), false).await;
            } else {
                if let Some(b) = &bg_id {
                    let _ = self.attach(&id, b).await;
                }
                tracing::info!(turn = %turn_id, session = %id, "turn resumed");
            }
        }
    }

    /// A Chat conversation was deleted: stop following it. A main
    /// conversation's background session ends and leaves the daemon's list
    /// (Claude Code keeps the transcript); a sub-agent's conversation only
    /// stops getting writes.
    pub async fn forget(self: &Arc<Self>, id: &str) {
        let removed = {
            let mut w = self.world();
            let Some(mut s) = w.sessions.remove(id) else {
                return;
            };
            if let Some(agent) = &s.agent_id {
                w.by_agent.remove(agent);
            }
            if let Some(parent) = s.parent.clone() {
                if let Some(p) = w.sessions.get_mut(&parent) {
                    p.children.retain(|(_, c)| c != id);
                    // Claude Code keeps the sub-agent's files: not opened again.
                    p.deleted_children.extend(s.agent_id.clone());
                }
                None
            } else {
                for (agent, cid) in std::mem::take(&mut s.children) {
                    w.by_agent.remove(&agent);
                    w.sessions.remove(&cid);
                }
                for (_, mut pending) in std::mem::take(&mut s.asks) {
                    if let Some(tx) = pending.tx.take() {
                        let _ = tx.send(Some(crate::cli::sess::CardAnswer {
                            cancelled: true,
                            ..Default::default()
                        }));
                    }
                }
                Some(s.bg.clone())
            }
        };
        self.save_state();
        match removed {
            None => {
                tracing::info!(session = %id, "sub-agent conversation deleted; no longer followed")
            }
            Some(bg_id) => {
                self.set_pane(id, None);
                if let Some(b) = bg_id {
                    let _ = bg::stop(&self.config, &b).await;
                    let _ = bg::rm(&self.config, &b).await;
                }
                tracing::info!(session = %id, "conversation deleted; its background session ended");
            }
        }
    }
}

/// A card's answer as the card helpers read it.
pub fn card_answer_json(a: &crate::cli::sess::CardAnswer) -> Value {
    json!({ "answers": a.answers, "answer_text": a.answer_text, "dismissed": a.dismissed })
}

#[allow(dead_code)]
fn _durations() -> Duration {
    Duration::from_millis(SLASH_GRACE_MS)
}
