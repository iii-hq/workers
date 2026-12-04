//! One turn: start the agent in the conversation's folder, open its ACP
//! session, apply the model, effort and mode, prompt, stream what the agent
//! says into the transcript, and report the end to the harness.

use std::path::Path;
use std::pin::pin;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, sleep, timeout};

use crate::cache::{AgentCache, OptionKind, ProbeStatus, SelectOption};
use crate::config::AgentEntry;
use crate::manager::Manager;
use crate::probe::initialize_params;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::report::{self, Context, ErrorKind, Report, TurnOutcome};
use crate::rpc::{Inbound, RpcError};
use crate::runtime::{
    Conversation, Live, Phase, RunTimings, SessionRow, TurnEvent, TurnRequest, clear_turn, lock,
    save_row,
};
use crate::transcript::{End, Mapper, StopReason, Write, stop_reason, stopped_notice};
use crate::writer::TranscriptWriter;

/// Why a turn ended before the agent answered its prompt.
enum Failure {
    SignIn,
    /// Text a person reads.
    Other(String),
}

impl From<RpcError> for Failure {
    fn from(error: RpcError) -> Self {
        if error.is_auth_required() {
            Failure::SignIn
        } else {
            Failure::Other(error.to_string())
        }
    }
}

struct Turn {
    manager: Arc<Manager>,
    entry: AgentEntry,
    req: TurnRequest,
    row: SessionRow,
    mapper: Mapper,
    writer: TranscriptWriter,
    context: Option<Context>,
    last_progress: Option<Instant>,
}

pub(crate) async fn run(
    manager: Arc<Manager>,
    conv: Arc<Conversation>,
    entry: AgentEntry,
    req: TurnRequest,
    row: SessionRow,
    mut events: UnboundedReceiver<TurnEvent>,
) {
    let writer = TranscriptWriter::new(
        manager.host().clone(),
        &req.session_id,
        &req.turn_id,
        &entry.harness_id(),
        manager.options.run.stream_batch,
    );
    let mut turn = Turn {
        mapper: Mapper::new(&req.turn_id),
        writer,
        context: None,
        last_progress: None,
        manager,
        entry,
        req,
        row,
    };
    let mut live = None;
    let result = turn.drive(&conv, &mut live, &mut events).await;
    let report = turn.end(result).await;
    if let Some(live) = live {
        *lock(&conv.live) = Some(live);
    }
    let turn_id = turn.req.turn_id.clone();
    if let Some(handle) = lock(&conv.turn).as_mut().filter(|h| h.turn_id == turn_id) {
        handle.phase = Phase::Reporting;
    }
    turn.row.report = Some(report.clone());
    turn.save().await;
    let host = turn.manager.host().as_ref();
    // Delivered or stale, the turn is over for this worker either way.
    report::send_until_delivered(host, &report, &turn.timings().report_backoff).await;
    clear_turn(host, &turn.req.session_id, &turn_id).await;
    let mut slot = lock(&conv.turn);
    if slot.as_ref().is_some_and(|h| h.turn_id == turn_id) {
        *slot = None;
    }
}

impl Turn {
    fn timings(&self) -> &RunTimings {
        &self.manager.options.run
    }

    async fn drive(
        &mut self,
        conv: &Conversation,
        live: &mut Option<Live>,
        events: &mut UnboundedReceiver<TurnEvent>,
    ) -> Result<StopReason, Failure> {
        let cwd = self.folder()?;
        let left = lock(&conv.live).take();
        if let Some(left) = left {
            left.process.stop(self.timings().stop_grace).await;
        }
        let started = tokio::select! {
            started = self.start(&cwd) => started?,
            Some(TurnEvent::Cancel) = events.recv() => return Ok(StopReason::Aborted),
        };
        let live = live.insert(started);
        self.apply(live).await?;
        let model = live.values.model().and_then(|m| m.current);
        self.writer.set_model(model.as_deref().unwrap_or_default());
        // A turn stopped before its prompt never prompts.
        if let Ok(TurnEvent::Cancel) = events.try_recv() {
            return Ok(StopReason::Aborted);
        }
        self.prompt(live).await
    }

    fn folder(&self) -> Result<String, Failure> {
        let cwd = self.req.cwd.clone().filter(|c| !c.is_empty());
        let cwd = cwd.or_else(|| self.entry.cwd.as_ref().map(|c| c.display().to_string()));
        let Some(cwd) = cwd else {
            return Err(Failure::Other(format!(
                "This conversation has no folder: open the chat in a folder, or set a working folder for {} in the acp-client settings.",
                self.entry.name
            )));
        };
        // Checked before the spawn, which would fail with ENOENT, the error
        // of a missing command.
        if !Path::new(&cwd).is_dir() {
            return Err(Failure::Other(format!(
                "The folder {cwd} does not exist any more: open the chat in another folder."
            )));
        }
        Ok(cwd)
    }

    async fn start(&mut self, cwd: &str) -> Result<Live, Failure> {
        let entry = &self.entry;
        let spec = SpawnSpec {
            command: &entry.command,
            args: &entry.args,
            env: &entry.env,
            cwd: Path::new(cwd),
        };
        let (process, inbound) = process::spawn(&spec).map_err(|error| match error {
            SpawnError::NotFound(_) => Failure::Other(format!(
                "`{}` was not found on the worker's PATH.",
                entry.command
            )),
            SpawnError::Failed(error) => Failure::Other(error),
        })?;
        match self.open(&process, cwd).await {
            Ok((acp_session_id, values)) => Ok(Live {
                process,
                inbound,
                acp_session_id,
                values,
            }),
            Err(failure) => {
                process.stop(self.timings().stop_grace).await;
                Err(failure)
            }
        }
    }

    /// `initialize`, then a new ACP session in `cwd`.
    async fn open(
        &mut self,
        process: &AgentProcess,
        cwd: &str,
    ) -> Result<(String, AgentCache), Failure> {
        let key = self.entry.key.clone();
        let mut values = AgentCache::new(&self.entry.fingerprint());
        let init = self
            .call(process, "initialize", initialize_params())
            .await?;
        values.absorb_initialize(&init);
        self.manager
            .update_cache(&key, |c| c.absorb_initialize(&init))
            .await;
        let params = json!({"cwd": cwd, "mcpServers": []});
        let session = self.call(process, "session/new", params).await?;
        let Some(id) = session.get("sessionId").and_then(Value::as_str) else {
            return Err(Failure::Other(
                "The agent opened a session without an id.".into(),
            ));
        };
        values.absorb_session(&session);
        self.manager
            .update_cache(&key, |c| {
                c.absorb_session(&session);
                // A session opened, so the agent is signed in now.
                if c.status == ProbeStatus::SignIn {
                    c.status = ProbeStatus::Ready;
                    c.detail = None;
                }
            })
            .await;
        self.row.acp_session_id = Some(id.to_string());
        self.row.fingerprint = self.entry.fingerprint();
        self.row.cwd = cwd.to_string();
        self.save().await;
        Ok((id.to_string(), values))
    }

    async fn call(
        &self,
        process: &AgentProcess,
        method: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        let limit = self.timings().rpc;
        match timeout(limit, process.rpc.request(method, params)).await {
            Ok(answer) => Ok(answer?),
            Err(_) => Err(Failure::Other(format!(
                "The agent did not answer {method} within {} s.",
                limit.as_secs_f32()
            ))),
        }
    }

    /// Sets the model, effort and mode the turn asks for where they differ
    /// from the session's.
    async fn apply(&mut self, live: &mut Live) -> Result<(), Failure> {
        let wanted = [
            (OptionKind::Model, self.req.model.clone()),
            (OptionKind::Effort, self.req.thinking_level.clone()),
            (OptionKind::Mode, self.entry.mode.clone()),
        ];
        for (kind, value) in wanted {
            let (Some(value), Some(option)) = (value, option(&live.values, kind)) else {
                continue;
            };
            if !option.values.iter().any(|(v, _)| *v == value) {
                let offers: Vec<&str> = option.values.iter().map(|(v, _)| v.as_str()).collect();
                return Err(Failure::Other(format!(
                    "{} has no {} \"{value}\". It offers: {}.",
                    self.entry.name,
                    label(kind),
                    offers.join(", ")
                )));
            }
            if option.current.as_deref() == Some(value.as_str()) {
                continue;
            }
            let session_id = &live.acp_session_id;
            let (method, params) = if live.values.is_config_option(&option.id) {
                (
                    "session/set_config_option",
                    json!({"sessionId": session_id, "configId": option.id, "value": value}),
                )
            } else if kind == OptionKind::Mode {
                (
                    "session/set_mode",
                    json!({"sessionId": session_id, "modeId": value}),
                )
            } else {
                (
                    "session/set_model",
                    json!({"sessionId": session_id, "modelId": value}),
                )
            };
            self.call(&live.process, method, params).await?;
            live.values.set_current(kind, &value);
        }
        Ok(())
    }

    async fn prompt(&mut self, live: &mut Live) -> Result<StopReason, Failure> {
        let prompt = prompt_blocks(&self.req.message, live.values.caps.prompt_image);
        let params = json!({"sessionId": live.acp_session_id, "prompt": prompt});
        let rpc = live.process.rpc.clone();
        let mut answer = pin!(rpc.request("session/prompt", params));
        let batch = self.timings().stream_batch;
        let answer = loop {
            tokio::select! {
                Some(message) = live.inbound.recv() => {
                    self.route(live, message).await;
                    self.writer.tick().await;
                }
                answer = &mut answer => break answer,
                () = sleep(batch) => self.writer.tick().await,
            }
        };
        // The reader hands over every update that came before the answer
        // before it resolves the answer.
        while let Ok(message) = live.inbound.try_recv() {
            self.route(live, message).await;
        }
        Ok(stop_reason(
            answer?.get("stopReason").and_then(Value::as_str),
        ))
    }

    async fn route(&mut self, live: &mut Live, message: Inbound) {
        let update = match message {
            Inbound::Notification { method, mut params } if method == "session/update" => {
                params["update"].take()
            }
            Inbound::Request { id, .. } => {
                // A permission request: with no card to ask the person, the
                // agent is told no.
                let declined = json!({"outcome": {"outcome": "cancelled"}});
                let _ = live.process.rpc.respond(id, Ok(declined));
                return;
            }
            Inbound::Notification { .. } => return,
        };
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("usage_update") => {
                live.values.absorb_update(&update);
                self.usage(&update);
            }
            Some("config_option_update" | "current_mode_update" | "available_commands_update") => {
                live.values.absorb_update(&update);
                self.manager
                    .update_cache(&self.entry.key, |c| c.absorb_update(&update))
                    .await;
            }
            _ => {
                let writes = self.mapper.update(&update);
                let opened = writes.iter().find_map(|w| match w {
                    Write::OpenAssistant { entry_id, .. } => Some(entry_id.clone()),
                    _ => None,
                });
                if let Some(entry_id) = opened {
                    self.row.assistant_entry_id = Some(entry_id);
                    self.save().await;
                }
                self.writer.apply(writes).await;
            }
        }
    }

    /// Keeps the context window and reports it, the first time and then at
    /// most once per `progress_every`. Never retried: the next one, or the
    /// completed report, carries a newer one.
    fn usage(&mut self, update: &Value) {
        let used = update.get("used").and_then(Value::as_u64);
        let size = update.get("size").and_then(Value::as_u64);
        let (Some(used), Some(size)) = (used, size) else {
            return;
        };
        let context = Context { used, size };
        self.context = Some(context);
        let every = self.timings().progress_every;
        if self.last_progress.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        self.last_progress = Some(Instant::now());
        let host = self.manager.host().clone();
        let report = Report::progress(&self.req.session_id, &self.req.turn_id, context);
        tokio::spawn(async move {
            if let Err(error) = report::send_once(host.as_ref(), &report).await {
                tracing::warn!(session_id = %report.session_id, turn_id = %report.turn_id, %error, "a progress report failed");
            }
        });
    }

    /// Closes the transcript and answers the turn's completed report.
    async fn end(&mut self, result: Result<StopReason, Failure>) -> Report {
        use TurnOutcome::{Cancelled, Completed, Failed};
        let (end, status, reason, error_kind) = match result {
            Ok(StopReason::Aborted) => (End::Stop(StopReason::Aborted), Cancelled, None, None),
            Ok(stop) => (End::Stop(stop), Completed, None, None),
            Err(Failure::SignIn) => {
                let key = &self.entry.key;
                let cache = self.manager.cache(key).await;
                let text = cache
                    .unwrap_or_else(|| AgentCache::new(""))
                    .sign_in_detail();
                let detail = text.clone();
                self.manager
                    .update_cache(key, move |c| {
                        c.status = ProbeStatus::SignIn;
                        c.detail = Some(detail);
                    })
                    .await;
                let kind = Some(ErrorKind::AuthRequired);
                (End::Error(text.clone()), Failed, Some(text), kind)
            }
            Err(Failure::Other(text)) => (End::Error(text.clone()), Failed, Some(text), None),
        };
        let writes = self.mapper.finish(end);
        self.writer.apply(writes).await;
        if status == Cancelled {
            let notice = self.mapper.notice("stopped", stopped_notice());
            self.writer.apply(notice).await;
        }
        self.writer.flush().await;
        let (session_id, turn_id) = (&self.req.session_id, &self.req.turn_id);
        Report::completed(
            session_id,
            turn_id,
            status,
            reason,
            error_kind,
            self.context,
        )
    }

    /// A lost row write costs only the boot sweep's view of this turn.
    async fn save(&self) {
        if let Err(error) = save_row(self.manager.host().as_ref(), &self.row).await {
            tracing::warn!(session_id = %self.req.session_id, turn_id = %self.req.turn_id, %error, "could not save the session row");
        }
    }
}

fn option(values: &AgentCache, kind: OptionKind) -> Option<SelectOption> {
    match kind {
        OptionKind::Model => values.model(),
        OptionKind::Effort => values.effort(),
        OptionKind::Mode => values.mode(),
    }
}

fn label(kind: OptionKind) -> &'static str {
    match kind {
        OptionKind::Model => "model",
        OptionKind::Effort => "effort level",
        OptionKind::Mode => "mode",
    }
}

/// A user message as an ACP prompt: its text, its images when the agent
/// takes images, never its files.
fn prompt_blocks(message: &Value, images: bool) -> Vec<Value> {
    let content = message.get("content").and_then(Value::as_array);
    let blocks: Vec<Value> = content
        .into_iter()
        .flatten()
        .filter_map(|block| match block.get("type")?.as_str()? {
            "text" => Some(json!({"type": "text", "text": block.get("text")?})),
            "image" if images => Some(json!({
                "type": "image",
                "mimeType": block.get("mime")?,
                "data": block.get("data")?,
            })),
            _ => None,
        })
        .collect();
    if blocks.is_empty() {
        vec![json!({"type": "text", "text": ""})]
    } else {
        blocks
    }
}
