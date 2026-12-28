//! Writes one turn's transcript to session-manager. Streams, message
//! rewrites and result rewrites are coalesced into at most one write per
//! batch; every other write lands in order and is retried, because the next
//! write builds on it.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::host::Host;
use crate::transcript::{End, StopReason, Write};

pub const STREAM_BATCH: Duration = Duration::from_millis(100);
pub const WRITE_TIMEOUT_MS: u64 = 10_000;
/// iii's own retry for a write that races session-manager's registration
/// (`harness/src/turn_loop.rs`).
const ATTEMPTS: u32 = 10;
const BACKOFF: Duration = Duration::from_millis(250);
const APPEND: &str = "session::append";
const UPDATE: &str = "session::update-message";

pub struct TranscriptWriter {
    host: Arc<dyn Host>,
    session_id: String,
    turn_id: String,
    harness: String,
    model: String,
    batch: Duration,
    /// The latest full content of a streaming entry not written yet; with a
    /// stop reason, of a closed one rewritten.
    pending: Option<(String, Vec<Value>, Option<StopReason>)>,
    /// The latest content of a result entry not written yet.
    pending_result: Option<(String, Vec<Value>)>,
    last_stream: Option<Instant>,
    /// Why the turn failed, for the answer it closes with `error`.
    failure: Option<String>,
    muted: bool,
}

impl TranscriptWriter {
    pub fn new(
        host: Arc<dyn Host>,
        session_id: &str,
        turn_id: &str,
        harness: &str,
        batch: Duration,
    ) -> Self {
        TranscriptWriter {
            host,
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            harness: harness.to_string(),
            model: String::new(),
            batch,
            pending: None,
            pending_result: None,
            last_stream: None,
            failure: None,
            muted: false,
        }
    }

    pub fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }

    /// The answer closed with `error` from here on failed because of `end`: its
    /// last text says why, and `error_message` that this text is no answer. One
    /// that ends otherwise says nothing.
    pub fn closing_with(&mut self, end: &End) {
        self.failure = match end {
            End::Error(why) => Some(why.clone()),
            End::Stop(_) => None,
        };
    }

    pub async fn apply(&mut self, writes: Vec<Write>) {
        for write in writes {
            if self.muted {
                return;
            }
            match write {
                Write::Stream { entry_id, content } => self.hold(entry_id, content, None).await,
                Write::Rewrite {
                    entry_id,
                    content,
                    stop_reason,
                } => self.hold(entry_id, content, Some(stop_reason)).await,
                Write::UpdateResult { entry_id, content } => {
                    if self
                        .pending_result
                        .as_ref()
                        .is_some_and(|(id, _)| *id != entry_id)
                    {
                        self.flush().await;
                    }
                    self.pending_result = Some((entry_id, content));
                }
                write => {
                    // The close carries the full content, so its stream is moot.
                    if let Write::CloseAssistant { entry_id, .. } = &write
                        && self.pending.as_ref().is_some_and(|(id, ..)| id == entry_id)
                    {
                        self.pending = None;
                    }
                    self.flush().await;
                    self.write(write).await;
                }
            }
        }
    }

    async fn hold(&mut self, entry_id: String, content: Vec<Value>, stop: Option<StopReason>) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(id, ..)| *id != entry_id)
        {
            self.flush().await;
        }
        self.pending = Some((entry_id, content, stop));
    }

    /// Something waits for the next `tick` or `flush`.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some() || self.pending_result.is_some()
    }

    /// Writes what is pending once a batch has passed since the last write.
    pub async fn tick(&mut self) {
        if self.last_stream.is_none_or(|at| at.elapsed() >= self.batch) {
            self.flush().await;
        }
    }

    /// Writes the pending stream, then the pending result, now.
    pub async fn flush(&mut self) {
        let stream = self.pending.take();
        let result = self.pending_result.take();
        if self.muted || (stream.is_none() && result.is_none()) {
            return;
        }
        self.last_stream = Some(Instant::now());
        if let Some((entry_id, content, stop)) = stream {
            self.write_stream(entry_id, content, stop).await;
        }
        // Retried: no later write carries this content again.
        if let Some((entry_id, content)) = result {
            self.write(Write::UpdateResult { entry_id, content }).await;
        }
    }

    /// Not retried: the next stream or the close carries the full content
    /// again. A rewrite keeps the message closed with its stop reason; the
    /// next rewrite carries it again, and a lost last one costs only a
    /// call's progress, which its result replaces.
    async fn write_stream(&self, entry_id: String, content: Vec<Value>, stop: Option<StopReason>) {
        let mut payload = json!({
            "session_id": self.session_id,
            "entry_id": entry_id,
            "content": content,
            "origin": self.origin(),
        });
        match stop {
            Some(stop) => payload["stop_reason"] = json!(stop),
            None => payload["streaming"] = json!(true),
        }
        if let Err(error) = self.host.call(UPDATE, payload, WRITE_TIMEOUT_MS).await {
            tracing::warn!(session_id = %self.session_id, turn_id = %self.turn_id, %entry_id, %error, "a streamed transcript write failed");
        }
    }

    /// A stale turn writes nothing more.
    pub fn mute(&mut self) {
        self.muted = true;
        self.pending = None;
        self.pending_result = None;
    }

    fn origin(&self) -> Value {
        json!({"turn_id": self.turn_id})
    }

    async fn write(&self, write: Write) {
        let (function_id, entry_id, mut payload) = match write {
            Write::OpenAssistant { entry_id, content } => {
                let model = if self.model.is_empty() {
                    &self.harness
                } else {
                    &self.model
                };
                let message = json!({
                    "role": "assistant",
                    "content": content,
                    "stop_reason": StopReason::End,
                    "streaming": true,
                    "agent": self.harness,
                    "provider": self.harness,
                    "model": model,
                    "timestamp": now_ms(),
                });
                (APPEND, entry_id, json!({"message": message}))
            }
            Write::CloseAssistant {
                entry_id,
                content,
                stop_reason,
            } => {
                let mut update =
                    json!({"content": content, "stop_reason": stop_reason, "timestamp": now_ms()});
                if stop_reason == StopReason::Error
                    && let Some(why) = &self.failure
                {
                    update["error_message"] = json!(why);
                }
                (UPDATE, entry_id, update)
            }
            Write::AppendResult {
                entry_id,
                call_id,
                function_id,
                content,
                details,
                is_error,
            } => {
                let message = json!({
                    "role": "function_result",
                    "function_call_id": call_id,
                    "function_id": function_id,
                    "content": content,
                    "details": details,
                    "is_error": is_error,
                    "timestamp": now_ms(),
                });
                (APPEND, entry_id, json!({"message": message}))
            }
            Write::UpdateResult { entry_id, content } => {
                (UPDATE, entry_id, json!({"content": content}))
            }
            Write::Notice { entry_id, data } => (
                APPEND,
                entry_id,
                json!({"custom": {"custom_type": "notice", "data": data}}),
            ),
            Write::User { entry_id, content } => {
                let message = json!({"role": "user", "content": content, "timestamp": now_ms()});
                (APPEND, entry_id, json!({"message": message}))
            }
            Write::Stream { .. } | Write::Rewrite { .. } => {
                unreachable!("streams and rewrites go through flush")
            }
        };
        payload["session_id"] = json!(self.session_id);
        payload["entry_id"] = json!(entry_id);
        payload["origin"] = self.origin();
        // Safe to repeat: an append is idempotent on `entry_id` and an update
        // replaces the whole content.
        for attempt in 1..=ATTEMPTS {
            match self
                .host
                .call(function_id, payload.clone(), WRITE_TIMEOUT_MS)
                .await
            {
                Ok(_) => return,
                Err(error) if attempt < ATTEMPTS => {
                    tracing::debug!(session_id = %self.session_id, %entry_id, attempt, %error, "retrying a transcript write");
                    tokio::time::sleep(BACKOFF).await;
                }
                Err(error) => {
                    tracing::warn!(session_id = %self.session_id, turn_id = %self.turn_id, %entry_id, %error, "a transcript write failed; it is lost");
                }
            }
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
