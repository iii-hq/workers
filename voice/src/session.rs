//! Dictation sessions: one open recognizer stream per caller, fed by
//! `voice::dictation::push`, delivering transcript events straight to the
//! caller's function and as calls of `voice::on-transcript` to its observers.
//!
//! Each session keeps the audio of the utterance in progress. When the
//! streaming recognizer ends an utterance, that audio goes through the
//! second-pass model (when it is loaded) and the `final` event carries the
//! refined text; the streaming text stands otherwise. Events carry a
//! per-session sequence number so a receiver can drop anything it already
//! saw. A session that goes quiet for `session_idle_secs` is closed by the
//! sweep with reason `idle`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iii_sdk::IIIClient;
use tokio::sync::Mutex;

use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::config::{SttBackend, WorkerConfig};
use crate::configuration::ConfigCell;
use crate::engine::{self, Engine, FinalLoaded, Segment, Stream, Transcript};
use crate::events::{
    Emitter, EventKind, SessionStartedEvent, SessionStoppedEvent, TranscriptEvent, TranscriptKind,
};
use crate::models::ProgressSink;

/// Bytes accepted per push, decoded. 64 KiB is two seconds of 16 kHz PCM.
pub const MAX_PUSH_BYTES: usize = 64 * 1024;
/// Audio kept for the utterance in progress, in samples: past this the
/// oldest audio is dropped, so a runaway utterance cannot grow memory.
const MAX_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 60;
/// Audio kept from before the streaming recognizer's utterance start, so the
/// second pass hears the onset of the first word.
const ONSET_PAD_SAMPLES: usize = 8_000;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Where a finished utterance goes for its final text. Live words always
/// come from the local streaming model; the second pass follows the
/// configured engine, so the model a person picked is the one that writes
/// the transcript.
pub enum Refiner {
    Local(Arc<FinalLoaded>),
    WhisperCpp {
        engine: Arc<Engine>,
        cfg: Arc<WorkerConfig>,
    },
    Remote {
        iii: Arc<IIIClient>,
        cfg: Arc<WorkerConfig>,
    },
}

/// A second pass that has not answered by then keeps the streaming text;
/// dictation stop, idle cleanup, and worker shutdown must not stall on a slow
/// provider or child process. Direct file transcription keeps its configured
/// backend timeout.
const REFINE_TIMEOUT_MS: u64 = 30_000;

async fn refine_within<T>(
    future: impl std::future::Future<Output = Result<T, String>>,
    timeout_ms: u64,
) -> Result<T, String> {
    tokio::time::timeout(Duration::from_millis(timeout_ms), future)
        .await
        .map_err(|_| "second pass timed out".to_string())?
}

/// What one second pass answered.
#[derive(Debug, PartialEq)]
struct Refined {
    text: String,
    /// The `provider::model` llm-router says wrote it; other engines run the
    /// model the session label already names.
    model: Option<String>,
}

impl From<String> for Refined {
    fn from(text: String) -> Self {
        Self { text, model: None }
    }
}

/// Keep the model a second pass reported, once each. A blank answer leaves
/// the streaming text in place, so its model wrote nothing.
fn note_model(models: &mut Vec<String>, refined: &Refined) {
    if let Some(model) = &refined.model
        && !refined.text.trim().is_empty()
        && !models.contains(model)
    {
        models.push(model.clone());
    }
}

/// The second-pass model a remote engine is asked for.
fn remote_label(cfg: &WorkerConfig) -> String {
    match cfg.stt.backend {
        SttBackend::Router => crate::router::dictation_model(cfg)
            .unwrap_or("router")
            .to_string(),
        SttBackend::Openai => cfg.stt.openai.model.clone(),
        SttBackend::Local | SttBackend::WhisperCpp => String::new(),
    }
}

impl Refiner {
    async fn refine(&self, audio: Vec<f32>) -> Result<Refined, String> {
        match self {
            Refiner::Local(loaded) => refine_within(loaded.refine(&audio), REFINE_TIMEOUT_MS)
                .await
                .map(Refined::from),
            Refiner::WhisperCpp { engine, cfg } => refine_within(
                engine.whisper.transcribe(cfg, audio, None),
                REFINE_TIMEOUT_MS,
            )
            .await
            .map(|transcript| transcript.text.into()),
            Refiner::Remote { iii, cfg } => match cfg.stt.backend {
                SttBackend::Router => {
                    crate::router::transcribe_within(iii, cfg, &audio, None, REFINE_TIMEOUT_MS)
                        .await
                        .map(|(transcript, model)| Refined {
                            text: transcript.text,
                            model: Some(model),
                        })
                }
                SttBackend::Openai => refine_within(
                    engine::remote_transcribe(cfg, &audio, None),
                    REFINE_TIMEOUT_MS,
                )
                .await
                .map(|transcript| transcript.text.into()),
                SttBackend::Local | SttBackend::WhisperCpp => Ok(String::new().into()),
            },
        }
    }

    fn label(&self) -> String {
        match self {
            Refiner::Local(loaded) => loaded.key.model.clone(),
            Refiner::WhisperCpp { cfg, .. } => cfg.stt.whisper_cpp.model.clone(),
            Refiner::Remote { cfg, .. } => remote_label(cfg),
        }
    }
}

/// One committed segment on its way to the second pass.
struct RefineJob {
    index: usize,
    audio: Vec<f32>,
    refiner: Option<Arc<Refiner>>,
}

impl RefineJob {
    async fn run(self) -> Option<Refined> {
        let refiner = self.refiner?;
        match refiner.refine(self.audio).await {
            Ok(refined) => Some(refined),
            Err(e) => {
                tracing::warn!(error = %e, "second pass failed; streaming text stands");
                None
            }
        }
    }
}

/// Second passes finish in any order; Final events must leave in segment
/// order. Each staged segment waits here until every earlier one has its
/// text. A settled `None` keeps the streaming text.
#[derive(Default)]
struct RefineQueue {
    pending: VecDeque<(usize, Option<String>)>,
}

impl RefineQueue {
    fn stage(&mut self, index: usize) {
        self.pending.push_back((index, None));
    }

    fn settle(&mut self, index: usize, refined: Option<String>) -> Vec<(usize, Option<String>)> {
        if let Some(slot) = self.pending.iter_mut().find(|(i, _)| *i == index) {
            slot.1 = Some(refined.unwrap_or_default());
        }
        let mut ready = Vec::new();
        while self.pending.front().is_some_and(|(_, text)| text.is_some()) {
            let (index, text) = self.pending.pop_front().expect("front was checked");
            let text = text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            ready.push((index, text));
        }
        ready
    }

    fn clear(&mut self) {
        self.pending.clear();
    }
}

pub struct Session {
    pub id: String,
    pub output_function_id: String,
    /// The live model and, after `+`, the second-pass model asked for.
    pub model: String,
    /// Models the router reported for the second passes that answered.
    final_models: Vec<String>,
    stream: Stream,
    refiner: Option<Arc<Refiner>>,
    seq: u64,
    last_push_seq: Option<u64>,
    segments: Vec<Segment>,
    partial: String,
    /// Audio since the last committed segment, for the second pass.
    utterance: Vec<f32>,
    /// Committed segments whose second pass has not settled yet.
    queue: RefineQueue,
    /// Second passes still running; drained on stop.
    passes: Vec<tokio::task::JoinHandle<()>>,
    pub started_at: Instant,
    last_audio: Instant,
}

impl Session {
    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn event(
        &mut self,
        kind: TranscriptKind,
        text: String,
        reason: Option<String>,
    ) -> TranscriptEvent {
        TranscriptEvent {
            session_id: self.id.clone(),
            seq: self.next_seq(),
            kind,
            text,
            segment: self.stream.segment(),
            timestamp_ms: now_ms(),
            reason,
        }
    }

    pub fn idle_secs(&self) -> u64 {
        self.last_audio.elapsed().as_secs()
    }

    pub fn duration_secs(&self) -> f32 {
        self.stream.fed_secs()
    }

    /// Keep the utterance buffer bounded.
    fn buffer(&mut self, samples: &[f32]) {
        self.utterance.extend_from_slice(samples);
        if self.utterance.len() > MAX_UTTERANCE_SAMPLES {
            let excess = self.utterance.len() - MAX_UTTERANCE_SAMPLES;
            self.utterance.drain(..excess);
        }
    }

    /// Commit one streaming segment: its transcript slot is reserved now and
    /// its audio goes to the second pass, which runs off the session lock so
    /// live words keep flowing meanwhile. The utterance buffer keeps only a
    /// short tail so the next utterance's onset survives.
    fn stage(&mut self, seg: Segment) -> RefineJob {
        let audio = self.utterance.clone();
        let keep = self.utterance.len().min(ONSET_PAD_SAMPLES);
        let tail = self.utterance.split_off(self.utterance.len() - keep);
        self.utterance = tail;
        self.partial.clear();
        let index = self.segments.len();
        self.segments.push(seg);
        self.queue.stage(index);
        RefineJob {
            index,
            audio,
            refiner: self.refiner.clone(),
        }
    }

    /// Take one finished second pass and turn every segment that is now
    /// complete, front of the queue first, into its Final event.
    fn settle(&mut self, index: usize, refined: Option<String>) -> Vec<TranscriptEvent> {
        let mut events = Vec::new();
        for (index, refined) in self.queue.settle(index, refined) {
            if let Some(refined) = refined {
                self.segments[index].text = refined;
            }
            let text = self.segments[index].text.clone();
            let segment = self.segments[index].segment;
            let mut event = self.event(TranscriptKind::Final, text, None);
            event.segment = segment;
            events.push(event);
        }
        events
    }

    fn transcript(&self) -> Transcript {
        let mut segments = self.segments.clone();
        if !self.partial.trim().is_empty() {
            segments.push(Segment {
                segment: self.stream.segment(),
                text: self.partial.clone(),
                start_secs: None,
                end_secs: None,
            });
        }
        Transcript {
            text: engine::join_segments(&segments),
            segments,
            duration_secs: self.stream.fed_secs(),
            detected_language: None,
        }
    }
}

/// Summary of an open session for `voice::dictation::list`.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct SessionSummary {
    pub session_id: String,
    /// The live model and, after `+`, the second-pass model this session
    /// asks for, fixed when it started.
    pub model: String,
    /// On the `router` backend, each `provider::model` the router reported
    /// for a second pass so far. Absent until one answers with text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub final_models: Vec<String>,
    pub started_at_ms: i64,
    pub duration_secs: f32,
    pub segments: u32,
    pub idle_secs: u64,
}

pub struct Sessions {
    inner: Mutex<HashMap<String, Arc<Mutex<Session>>>>,
    iii: Arc<IIIClient>,
    engine: Arc<Engine>,
    emitter: Arc<Emitter>,
    cfg: ConfigCell,
    progress: Mutex<Option<ProgressSink>>,
}

impl Sessions {
    pub fn new(
        iii: Arc<IIIClient>,
        engine: Arc<Engine>,
        emitter: Arc<Emitter>,
        cfg: ConfigCell,
    ) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            iii,
            engine,
            emitter,
            cfg,
            progress: Mutex::new(None),
        }
    }

    /// Where background model downloads report progress.
    pub async fn set_progress_sink(&self, sink: ProgressSink) {
        *self.progress.lock().await = Some(sink);
    }

    pub async fn config(&self) -> Arc<WorkerConfig> {
        self.cfg.read().await.clone()
    }

    pub async fn count(&self) -> usize {
        self.inner.lock().await.len()
    }

    async fn get(&self, id: &str) -> Result<Arc<Mutex<Session>>, String> {
        self.inner.lock().await.get(id).cloned().ok_or_else(|| {
            "no dictation session with this session_id; start one with voice::dictation::start"
                .to_string()
        })
    }

    /// Open a session and prime its stream.
    pub async fn start(&self, output_function_id: String) -> Result<Arc<Mutex<Session>>, String> {
        validate_output_function_id(&output_function_id)?;
        let cfg = self.config().await;
        if self.count().await >= cfg.max_sessions {
            return Err(format!(
                "{} dictation sessions are already open (max_sessions); stop one first",
                cfg.max_sessions
            ));
        }
        let progress = self.progress.lock().await.clone();
        let loaded = self.engine.ensure_loaded(&cfg, progress.clone()).await?;
        let refiner = match cfg.stt.backend {
            SttBackend::Local => match self.engine.ensure_final_loaded(&cfg, progress).await {
                Ok(refiner) => refiner.map(Refiner::Local),
                Err(e) => {
                    tracing::warn!(error = %e, "second-pass model unavailable; streaming text stands");
                    None
                }
            },
            SttBackend::WhisperCpp => Some(Refiner::WhisperCpp {
                engine: self.engine.clone(),
                cfg: cfg.clone(),
            }),
            SttBackend::Router | SttBackend::Openai => Some(Refiner::Remote {
                iii: self.iii.clone(),
                cfg: cfg.clone(),
            }),
        };
        let refiner = refiner.map(Arc::new);
        let id = format!("d_{}", uuid::Uuid::new_v4().simple());
        let model = match &refiner {
            Some(r) => format!("{}+{}", loaded.key.model, r.label()),
            None => loaded.key.model.clone(),
        };
        tracing::info!(session_id = %id, model = %model, output = %output_function_id, "dictation session started");
        let session = Session {
            id: id.clone(),
            output_function_id,
            model: model.clone(),
            final_models: Vec::new(),
            stream: loaded.open_stream(),
            refiner,
            seq: 0,
            last_push_seq: None,
            segments: Vec::new(),
            partial: String::new(),
            utterance: Vec::new(),
            queue: RefineQueue::default(),
            passes: Vec::new(),
            started_at: Instant::now(),
            last_audio: Instant::now(),
        };
        let handle = Arc::new(Mutex::new(session));
        {
            let mut inner = self.inner.lock().await;
            if inner.len() >= cfg.max_sessions {
                return Err(format!(
                    "{} dictation sessions are already open (max_sessions); stop one first",
                    cfg.max_sessions
                ));
            }
            inner.insert(id.clone(), handle.clone());
        }
        self.emitter
            .emit(
                EventKind::SessionStarted,
                &SessionStartedEvent {
                    session_id: id.clone(),
                    model,
                    timestamp_ms: now_ms(),
                },
            )
            .await;
        Ok(handle)
    }

    /// Feed one base64 PCM chunk. Returns the milliseconds of audio it held.
    pub async fn push(&self, id: &str, seq: u64, pcm16_base64: &str) -> Result<u32, String> {
        let handle = self.get(id).await?;
        let samples = audio::decode_pcm16_base64(pcm16_base64, MAX_PUSH_BYTES)?;
        let mut session = handle.lock().await;
        if let Some(last) = session.last_push_seq
            && seq <= last
        {
            return Err(format!(
                "chunk seq {seq} is not after the last accepted seq {last}"
            ));
        }
        session.last_push_seq = Some(seq);
        session.last_audio = Instant::now();
        session.buffer(&samples);
        let step = session.stream.feed(&samples);
        let mut events = Vec::new();
        for seg in step.finals {
            let job = session.stage(seg);
            let pass = self.spawn_pass(handle.clone(), job);
            session.passes.push(pass);
        }
        session.passes.retain(|pass| !pass.is_finished());
        if let Some(partial) = step.partial {
            session.partial = partial.clone();
            events.push(session.event(TranscriptKind::Partial, partial, None));
        }
        let output = session.output_function_id.clone();
        drop(session);
        for event in events {
            self.deliver(&output, &event).await;
        }
        Ok(((samples.len() as f32 / TARGET_SAMPLE_RATE as f32) * 1000.0) as u32)
    }

    /// Close a session, flushing the recognizer unless `discard`. Returns the
    /// transcript and the models the router reported for its second passes.
    pub async fn stop(
        &self,
        id: &str,
        discard: bool,
        reason: &str,
    ) -> Result<(Transcript, Vec<String>), String> {
        let handle = self
            .inner
            .lock()
            .await
            .remove(id)
            .ok_or("no dictation session with this session_id")?;
        let mut session = handle.lock().await;
        let mut events = Vec::new();
        if discard {
            for pass in session.passes.drain(..) {
                pass.abort();
            }
            session.queue.clear();
            session.segments.clear();
            session.partial.clear();
            session.final_models.clear();
        } else {
            let mut passes: Vec<tokio::task::JoinHandle<()>> = session.passes.drain(..).collect();
            for seg in session.stream.finish() {
                let job = session.stage(seg);
                passes.push(self.spawn_pass(handle.clone(), job));
            }
            drop(session);
            for pass in passes {
                let _ = pass.await;
            }
            session = handle.lock().await;
        }
        let transcript = session.transcript();
        let final_models = session.final_models.clone();
        tracing::info!(
            session_id = %id,
            reason,
            audio_secs = transcript.duration_secs,
            chunks = session.last_push_seq.unwrap_or(0),
            segments = transcript.segments.len(),
            chars = transcript.text.len(),
            "dictation session closed"
        );
        events.push(session.event(
            TranscriptKind::Closed,
            transcript.text.clone(),
            Some(reason.to_string()),
        ));
        let output = session.output_function_id.clone();
        drop(session);
        for event in events {
            self.deliver(&output, &event).await;
        }
        self.emitter
            .emit(
                EventKind::SessionStopped,
                &SessionStoppedEvent {
                    session_id: id.to_string(),
                    reason: reason.to_string(),
                    timestamp_ms: now_ms(),
                },
            )
            .await;
        Ok((transcript, final_models))
    }

    pub async fn list(&self) -> Vec<SessionSummary> {
        let handles: Vec<Arc<Mutex<Session>>> = self.inner.lock().await.values().cloned().collect();
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            let s = handle.lock().await;
            out.push(SessionSummary {
                session_id: s.id.clone(),
                model: s.model.clone(),
                final_models: s.final_models.clone(),
                started_at_ms: now_ms() - s.started_at.elapsed().as_millis() as i64,
                duration_secs: s.duration_secs(),
                segments: s.stream.segment(),
                idle_secs: s.idle_secs(),
            });
        }
        out.sort_by_key(|s| s.started_at_ms);
        out
    }

    /// Close every session idle past the configured limit.
    pub async fn sweep_idle(&self) {
        let idle_limit = self.config().await.session_idle_secs;
        let handles: Vec<(String, Arc<Mutex<Session>>)> = self
            .inner
            .lock()
            .await
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (id, handle) in handles {
            let idle = handle.lock().await.idle_secs();
            if idle >= idle_limit {
                tracing::info!(session_id = %id, idle, "closing idle dictation session");
                let _ = self.stop(&id, false, "idle").await;
            }
        }
    }

    /// Close everything on worker shutdown so subscribers see the end.
    pub async fn stop_all(&self) {
        let ids: Vec<String> = self.inner.lock().await.keys().cloned().collect();
        for id in ids {
            let _ = self.stop(&id, false, "shutdown").await;
        }
    }

    async fn deliver(&self, output_function_id: &str, event: &TranscriptEvent) {
        deliver(&self.emitter, output_function_id, event).await;
    }

    /// Run one second pass off the session lock, then settle it and deliver
    /// the Final events that are ready, holding the lock through delivery so
    /// finals leave in segment order.
    fn spawn_pass(
        &self,
        handle: Arc<Mutex<Session>>,
        job: RefineJob,
    ) -> tokio::task::JoinHandle<()> {
        let emitter = self.emitter.clone();
        tokio::spawn(async move {
            let index = job.index;
            let refined = job.run().await;
            let mut session = handle.lock().await;
            if let Some(refined) = &refined {
                note_model(&mut session.final_models, refined);
            }
            let output = session.output_function_id.clone();
            for event in session.settle(index, refined.map(|r| r.text)) {
                deliver(&emitter, &output, &event).await;
            }
        })
    }

    /// Spawn the idle sweep.
    pub fn spawn_sweep(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let sessions = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            loop {
                tick.tick().await;
                sessions.sweep_idle().await;
            }
        })
    }
}

/// A caller-supplied delivery target must look like a function id: no
/// whitespace, no empty parts, and not one of this worker's own functions
/// (which would loop transcript events back into the worker).
pub fn validate_output_function_id(id: &str) -> Result<(), String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err(
            "output_function_id is required: the function that receives transcript events"
                .to_string(),
        );
    }
    if trimmed.len() > 512 || trimmed.chars().any(char::is_whitespace) {
        return Err(
            "output_function_id must be a single function id without whitespace".to_string(),
        );
    }
    if trimmed.starts_with("voice::") {
        return Err(
            "output_function_id must not be one of the voice worker's own functions".to_string(),
        );
    }
    Ok(())
}

async fn deliver(emitter: &Emitter, output_function_id: &str, event: &TranscriptEvent) {
    emitter.deliver_direct(output_function_id, event).await;
    emitter.emit(EventKind::Transcript, event).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finals_leave_in_segment_order() {
        let mut queue = RefineQueue::default();
        queue.stage(0);
        queue.stage(1);
        assert!(queue.settle(1, Some("second".into())).is_empty());
        assert_eq!(
            queue.settle(0, None),
            vec![(0, None), (1, Some("second".to_string()))]
        );
        queue.stage(2);
        assert_eq!(queue.settle(2, Some("  ".into())), vec![(2, None)]);
    }

    #[test]
    fn the_router_label_names_the_model_dictation_asks_for() {
        let mut cfg = WorkerConfig::default();
        cfg.stt.backend = SttBackend::Router;
        assert_eq!(remote_label(&cfg), "router");
        cfg.stt.router.model = " openai::whisper-1 ".into();
        cfg.speech = serde_json::from_value(serde_json::json!({
            "languages": { "de": { "transcribe": { "final": "elevenlabs::scribe_v2" } } }
        }))
        .unwrap();
        assert_eq!(remote_label(&cfg), "openai::whisper-1");
        cfg.stt.router.language = "de-CH".into();
        assert_eq!(remote_label(&cfg), "elevenlabs::scribe_v2");
        cfg.stt.router.language = "en".into();
        assert_eq!(remote_label(&cfg), "openai::whisper-1");
        // The override belongs to the router engine alone.
        cfg.stt.router.language = "de".into();
        cfg.stt.backend = SttBackend::Openai;
        assert_eq!(remote_label(&cfg), cfg.stt.openai.model);
    }

    #[test]
    fn returned_models_are_kept_once_and_only_with_text() {
        let answer = |text: &str, model: &str| Refined {
            text: text.into(),
            model: Some(model.into()),
        };
        let mut models = Vec::new();
        note_model(&mut models, &answer("  ", "openai::whisper-1"));
        note_model(&mut models, &Refined::from("local text".to_string()));
        assert!(models.is_empty());
        note_model(&mut models, &answer("Hallo.", "elevenlabs::scribe_v2"));
        note_model(&mut models, &answer("Welt.", "elevenlabs::scribe_v2"));
        note_model(&mut models, &answer("Ja.", "openai::whisper-1"));
        assert_eq!(models, ["elevenlabs::scribe_v2", "openai::whisper-1"]);
    }

    #[test]
    fn output_function_ids_are_checked() {
        assert!(validate_output_function_id("iii::voice-ui::transcript::console-1").is_ok());
        assert!(validate_output_function_id("").is_err());
        assert!(validate_output_function_id("has space").is_err());
        assert!(validate_output_function_id("voice::dictation::push").is_err());
    }

    #[tokio::test]
    async fn refinement_timeout_bounds_a_pending_second_pass() {
        let error = refine_within(std::future::pending::<Result<(), String>>(), 1)
            .await
            .expect_err("pending refinement must time out");
        assert_eq!(error, "second pass timed out");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn whisper_final_pass_uses_external_output_and_keeps_streaming_text_on_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let model = tmp.path().join("model.bin");
        std::fs::write(&model, b"custom weights").unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.backend = SttBackend::WhisperCpp;
        cfg.stt.whisper_cpp.model = model.to_string_lossy().into_owned();
        cfg.stt.whisper_cpp.command =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/whisper-cli.sh").into();
        cfg.stt.whisper_cpp.timeout_secs = 1;
        let engine = Arc::new(Engine::new());
        let job = |cfg| RefineJob {
            index: 0,
            audio: vec![0.0; 1600],
            refiner: Some(Arc::new(Refiner::WhisperCpp {
                engine: engine.clone(),
                cfg: Arc::new(cfg),
            })),
        };
        assert_eq!(
            job(cfg.clone()).run().await,
            Some(Refined::from("Bom dia.".to_string()))
        );

        let slow_model = tmp.path().join("slow.bin");
        std::fs::write(&slow_model, b"custom weights").unwrap();
        cfg.stt.whisper_cpp.model = slow_model.to_string_lossy().into_owned();
        assert_eq!(job(cfg).run().await, None);
    }
}
