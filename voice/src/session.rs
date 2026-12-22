//! Dictation sessions: one open recognizer stream per caller, fed by
//! `voice::dictation::push`, delivering transcript events straight to the
//! caller's function and as calls of `voice::on-transcript` to its observers.
//!
//! Each session keeps the audio of the utterance in progress. When the
//! streaming recognizer ends an utterance, that audio goes through the
//! second-pass model (when it is loaded) and the `final` event carries the
//! refined text; the streaming text stands otherwise. A session in a language
//! the streaming model does not write has no live words: the volume ends its
//! utterances and only the second pass writes them. Events carry a per-session sequence number so a receiver can drop anything it already
//! saw. A session that goes quiet for `session_idle_secs` is closed by the
//! sweep with reason `idle`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iii_sdk::IIIClient;
use tokio::sync::{Mutex, mpsc};

use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::config::{SttBackend, WorkerConfig};
use crate::configuration::ConfigCell;
use crate::engine::{self, Engine, FinalLoaded, Segment, Step, Stream, Transcript};
use crate::events::{
    Emitter, EventKind, SessionStartedEvent, SessionStoppedEvent, TranscriptEvent, TranscriptKind,
};
use crate::language_choice;
use crate::models::ProgressSink;
use crate::utterance::{Detector, Span};

/// Bytes accepted per push, decoded. 64 KiB is two seconds of 16 kHz PCM.
pub const MAX_PUSH_BYTES: usize = 64 * 1024;
/// Audio kept for the utterance in progress, in samples: past this the
/// oldest audio is dropped, so a runaway utterance cannot grow memory.
const MAX_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 60;
/// Audio kept from before the streaming recognizer's utterance start, so the
/// second pass hears the onset of the first word.
const ONSET_PAD_SAMPLES: usize = 8_000;
/// Audio a call keeps while the live model has heard no word: it needs up to
/// a second to write the first one.
const LIVE_ONSET_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 2;
/// How much later than the live model the volume closes a sentence that the
/// model wrote nothing of.
const MISSED_GRACE_SECS: f64 = 0.4;
/// Loudest 20 ms a session needs for its audio to be written when the volume
/// never opened an utterance: a quiet microphone, not an open one.
const FAINT_SPEECH: f32 = 0.0015;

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
        /// The language of the session, `None` for the configured one.
        language: Option<String>,
    },
    Remote {
        iii: Arc<IIIClient>,
        cfg: Arc<WorkerConfig>,
        language: Option<String>,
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

impl Refiner {
    async fn refine(&self, audio: Vec<f32>) -> Result<String, String> {
        match self {
            Refiner::Local(loaded) => refine_within(loaded.refine(&audio), REFINE_TIMEOUT_MS).await,
            Refiner::WhisperCpp {
                engine,
                cfg,
                language,
            } => refine_within(
                engine.whisper.transcribe(cfg, audio, language.as_deref()),
                REFINE_TIMEOUT_MS,
            )
            .await
            .map(|transcript| transcript.text),
            Refiner::Remote { iii, cfg, language } => match cfg.stt.backend {
                SttBackend::Router => crate::router::transcribe_within(
                    iii,
                    cfg,
                    &audio,
                    language.as_deref(),
                    REFINE_TIMEOUT_MS,
                )
                .await
                .map(|(transcript, _)| transcript.text),
                SttBackend::Openai => refine_within(
                    engine::remote_transcribe(cfg, &audio, language.as_deref()),
                    REFINE_TIMEOUT_MS,
                )
                .await
                .map(|transcript| transcript.text),
                SttBackend::Local | SttBackend::WhisperCpp => Ok(String::new()),
            },
        }
    }

    fn label(&self) -> String {
        match self {
            Refiner::Local(loaded) => loaded.key.model.clone(),
            Refiner::WhisperCpp { cfg, .. } => cfg.stt.whisper_cpp.model.clone(),
            Refiner::Remote { cfg, .. } => match cfg.stt.backend {
                SttBackend::Router if cfg.stt.router.model.trim().is_empty() => "router".into(),
                SttBackend::Router => cfg.stt.router.model.trim().to_string(),
                SttBackend::Openai => cfg.stt.openai.model.clone(),
                SttBackend::Local | SttBackend::WhisperCpp => String::new(),
            },
        }
    }
}

/// What cuts a session's audio into utterances.
enum Ears {
    /// The streaming model: words as they are said, and where they end.
    Live(Stream, Option<Box<Missed>>),
    /// The volume alone, for a language the streaming model does not write.
    Volume(Box<Detector>),
}

/// Speech the live model writes nothing of. It misses a whole short sentence
/// now and then, and nobody would know; the second pass writes it.
struct Missed {
    /// Hears only what was said since the model last had words.
    detector: Detector,
    /// Sentences committed here: they take their number among the model's.
    found: u32,
}

impl Missed {
    fn new(cfg: &WorkerConfig) -> Self {
        let mut cfg = cfg.clone();
        cfg.stt.silence_after_speech_secs += MISSED_GRACE_SECS;
        Self {
            detector: Detector::new(&cfg),
            found: 0,
        }
    }

    /// One push of audio, and whether the model has words now.
    fn feed(&mut self, samples: &[f32], written: bool) -> Option<Span> {
        let span = self.detector.feed(samples).pop();
        if written {
            self.detector.forget();
            return None;
        }
        self.found += u32::from(span.is_some());
        span
    }

    fn finish(&mut self) -> Option<Span> {
        self.detector.speaking_since()?;
        self.found += 1;
        self.detector.finish()
    }
}

impl Ears {
    fn fed_secs(&self) -> f32 {
        match self {
            Ears::Live(stream, _) => stream.fed_secs(),
            Ears::Volume(detector) => detector.fed() as f32 / TARGET_SAMPLE_RATE as f32,
        }
    }

    fn segment(&self) -> u32 {
        match self {
            Ears::Live(stream, missed) => {
                stream.segment() + missed.as_ref().map_or(0, |missed| missed.found)
            }
            Ears::Volume(detector) => detector.closed(),
        }
    }

    fn feed(&mut self, samples: &[f32]) -> Step {
        match self {
            Ears::Live(stream, None) => stream.feed(samples),
            Ears::Live(stream, Some(missed)) => {
                let mut step = stream.feed(samples);
                for segment in &mut step.finals {
                    segment.segment += missed.found;
                }
                let written = !step.finals.is_empty() || stream.has_words();
                let index = stream.segment() + missed.found;
                if let Some(span) = missed.feed(samples, written) {
                    // A word it still finds would be said twice.
                    stream.forget();
                    step.finals.push(unwritten((index, span)));
                }
                step
            }
            Ears::Volume(detector) => {
                let first = detector.closed();
                let spans = detector.feed(samples);
                Step {
                    partial: None,
                    finals: (first..).zip(spans).map(unwritten).collect(),
                }
            }
        }
    }

    /// No more audio: commit what is still open. `faint` commits audio the
    /// volume never took for speech.
    fn finish(&mut self, faint: bool) -> Vec<Segment> {
        match self {
            Ears::Live(stream, None) => stream.finish(),
            Ears::Live(stream, Some(missed)) => {
                let mut segments = stream.finish();
                for segment in &mut segments {
                    segment.segment += missed.found;
                }
                if segments.is_empty() {
                    let index = stream.segment() + missed.found;
                    segments.extend(missed.finish().map(|span| unwritten((index, span))));
                }
                segments
            }
            Ears::Volume(detector) => {
                let index = detector.closed();
                let whole = Span {
                    start: 0,
                    end: detector.fed(),
                };
                let unheard = faint && index == 0 && detector.loudest() >= FAINT_SPEECH;
                detector
                    .finish()
                    .or(unheard.then_some(whole))
                    .map(|span| unwritten((index, span)))
                    .into_iter()
                    .collect()
            }
        }
    }
}

/// A segment only the second pass can write.
fn unwritten((segment, span): (u32, Span)) -> Segment {
    let (start, end) = span.secs();
    Segment {
        segment,
        text: String::new(),
        start_secs: Some(start),
        end_secs: Some(end),
    }
}

/// Where a session's events go.
#[derive(Clone)]
pub enum Output {
    /// The caller's function, and `voice::on-transcript` for its observers.
    Function(String),
    /// This worker's own reader. The words of a call are not a dictation, so
    /// nobody observes them as one.
    Reader(mpsc::UnboundedSender<TranscriptEvent>),
}

impl std::fmt::Display for Output {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Output::Function(id) => id,
            Output::Reader(_) => "call",
        })
    }
}

/// What one push of audio told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    /// Milliseconds of audio the chunk held.
    pub queued_ms: u32,
    /// Somebody is saying something: words with live words, else volume.
    pub speaking: bool,
}

/// One committed segment on its way to the second pass.
struct RefineJob {
    index: usize,
    audio: Vec<f32>,
    refiner: Option<Arc<Refiner>>,
    /// Told when the pass fails and no streaming text stands in for it.
    failure: Option<Failure>,
}

/// Why an utterance of a session without live words could not be written.
type Failure = Arc<std::sync::Mutex<Option<String>>>;

impl RefineJob {
    async fn refined_text(self) -> Option<String> {
        let refiner = self.refiner.clone()?;
        match refiner.refine(self.audio).await {
            Ok(text) => Some(text),
            Err(e) => {
                if let Some(failure) = &self.failure {
                    tracing::warn!(error = %e, "second pass failed; the utterance has no text");
                    *failure.lock().expect("no panics under this lock") = Some(e);
                } else {
                    tracing::warn!(error = %e, "second pass failed; streaming text stands");
                }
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
    pub output_function_id: Output,
    pub model: String,
    /// The language the caller named.
    pub language: Option<String>,
    stream: Ears,
    /// Set in a session without live words.
    failure: Option<Failure>,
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
        let (kind, reason) = match self.failure() {
            Some(failure) if kind == TranscriptKind::Final && text.trim().is_empty() => {
                (TranscriptKind::Error, Some(failure))
            }
            _ => (kind, reason),
        };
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

    /// Whether words arrive while they are said.
    pub fn live_words(&self) -> bool {
        matches!(self.stream, Ears::Live(..))
    }

    /// Why an utterance has no text, in a session without live words.
    pub fn failure(&self) -> Option<String> {
        self.failure
            .as_ref()?
            .lock()
            .expect("no panics under this lock")
            .clone()
    }

    fn speaking(&self) -> bool {
        match &self.stream {
            Ears::Live(..) => !self.partial.trim().is_empty(),
            Ears::Volume(detector) => detector.speaking_since().is_some(),
        }
    }

    /// Without live words, keep the utterance in progress and its onset, not
    /// the silence before it. Before anything was heard it all stays: the
    /// microphone may be fainter than the volume that opens an utterance.
    fn trim(&mut self) {
        let detector = match &self.stream {
            Ears::Volume(detector) => detector,
            // A call listens for minutes, and hears the agent meanwhile:
            // the second pass gets the words of the person alone.
            Ears::Live(_, missed)
                if matches!(self.output_function_id, Output::Reader(_))
                    && self.partial.is_empty() =>
            {
                let unwritten = missed.as_ref().map_or(0, |missed| {
                    let detector = &missed.detector;
                    let since = detector.open_since().unwrap_or(detector.fed());
                    detector.fed() - since + ONSET_PAD_SAMPLES
                });
                let keep = unwritten.max(LIVE_ONSET_SAMPLES);
                let excess = self.utterance.len().saturating_sub(keep);
                self.utterance.drain(..excess);
                return;
            }
            Ears::Live(..) => return,
        };
        let keep = match detector.open_since() {
            Some(start) => detector.fed() - start + ONSET_PAD_SAMPLES,
            None if detector.closed() > 0 => ONSET_PAD_SAMPLES,
            None => return,
        };
        let excess = self.utterance.len().saturating_sub(keep);
        self.utterance.drain(..excess);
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
            failure: self.failure.clone(),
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
    pub model: String,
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
            format!("no dictation session `{id}`; start one with voice::dictation::start")
        })
    }

    /// Open a session, in `language` when the caller names one, and prime
    /// its stream.
    pub async fn start(
        &self,
        output_function_id: String,
        language: Option<String>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        validate_output_function_id(&output_function_id)?;
        let max_sessions = self.config().await.max_sessions;
        let full = || {
            format!(
                "{max_sessions} dictation sessions are already open (max_sessions); stop one first"
            )
        };
        if self.count().await >= max_sessions {
            return Err(full());
        }
        let handle = self
            .open(Output::Function(output_function_id), language)
            .await?;
        let (id, model) = {
            let session = handle.lock().await;
            (session.id.clone(), session.model.clone())
        };
        {
            let mut inner = self.inner.lock().await;
            if inner.len() >= max_sessions {
                return Err(full());
            }
            inner.insert(id.clone(), handle.clone());
        }
        self.emitter
            .emit(
                EventKind::SessionStarted,
                &SessionStartedEvent {
                    session_id: id,
                    model,
                    timestamp_ms: now_ms(),
                },
            )
            .await;
        Ok(handle)
    }

    /// A session nobody finds by its id: the caller holds it, feeds it with
    /// [`Self::feed`] and ends it with [`Self::close`].
    pub async fn open(
        &self,
        output_function_id: Output,
        language: Option<String>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        let cfg = self.config().await;
        // Without a language, or in one the live model writes, nothing
        // changes: words arrive as they are said.
        let live = language
            .as_deref()
            .is_none_or(|tag| language_choice::has_live_words(&cfg, tag));
        let cfg = match language.as_deref() {
            Some(tag) if !live => Arc::new(language_choice::writer(&cfg, tag)?),
            _ => cfg,
        };
        let progress = self.progress.lock().await.clone();
        let loaded = if live {
            Some(self.engine.ensure_loaded(&cfg, progress.clone()).await?)
        } else {
            None
        };
        // The recognizers know a language by its first subtag.
        let hint = language.as_deref().map(language_choice::primary);
        let refiner = match cfg.stt.backend {
            SttBackend::Local => match self.engine.ensure_final_loaded(&cfg, progress).await {
                Ok(refiner) => refiner.map(Refiner::Local),
                Err(e) if !live => return Err(e),
                Err(e) => {
                    tracing::warn!(error = %e, "second-pass model unavailable; streaming text stands");
                    None
                }
            },
            SttBackend::WhisperCpp => Some(Refiner::WhisperCpp {
                engine: self.engine.clone(),
                cfg: cfg.clone(),
                language: hint,
            }),
            SttBackend::Router | SttBackend::Openai => Some(Refiner::Remote {
                iii: self.iii.clone(),
                cfg: cfg.clone(),
                language: hint,
            }),
        };
        let refiner = refiner.map(Arc::new);
        let model = [
            loaded.as_ref().map(|l| l.key.model.clone()),
            refiner.as_ref().map(|r| r.label()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("+");
        // A caller that names no language gets the live model alone, as ever.
        let missed = (refiner.is_some()
            && (language.is_some() || matches!(output_function_id, Output::Reader(_))))
        .then(|| Box::new(Missed::new(&cfg)));
        let id = format!("d_{}", uuid::Uuid::new_v4().simple());
        tracing::info!(session_id = %id, model = %model, output = %output_function_id, live_words = live, "dictation session started");
        let session = Session {
            id,
            output_function_id,
            model,
            language,
            stream: match &loaded {
                Some(loaded) => Ears::Live(loaded.open_stream(), missed),
                None => Ears::Volume(Box::new(Detector::new(&cfg))),
            },
            failure: (!live).then(Failure::default),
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
        Ok(Arc::new(Mutex::new(session)))
    }

    /// Feed one base64 PCM chunk. Returns the milliseconds of audio it held.
    pub async fn push(&self, id: &str, seq: u64, pcm16_base64: &str) -> Result<u32, String> {
        let handle = self.get(id).await?;
        self.feed(&handle, seq, pcm16_base64)
            .await
            .map(|heard| heard.queued_ms)
    }

    /// [`Self::push`] into a session the caller holds.
    pub async fn feed(
        &self,
        handle: &Arc<Mutex<Session>>,
        seq: u64,
        pcm16_base64: &str,
    ) -> Result<Heard, String> {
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
        session.trim();
        let speaking = session.speaking();
        let output = session.output_function_id.clone();
        drop(session);
        for event in events {
            self.deliver(&output, &event).await;
        }
        Ok(Heard {
            queued_ms: ((samples.len() as f32 / TARGET_SAMPLE_RATE as f32) * 1000.0) as u32,
            speaking,
        })
    }

    /// Close a session, flushing the recognizer unless `discard`. Answers
    /// the transcript and why part of the speech has no text, if so.
    pub async fn stop(
        &self,
        id: &str,
        discard: bool,
        reason: &str,
    ) -> Result<(Transcript, Option<String>), String> {
        let handle = self
            .inner
            .lock()
            .await
            .remove(id)
            .ok_or_else(|| format!("no dictation session `{id}`"))?;
        let transcript = self.close(&handle, discard, reason).await;
        let failure = handle.lock().await.failure().filter(|_| !discard);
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
        Ok((transcript, failure))
    }

    /// Flush a session, or drop its text with `discard`, and say it closed.
    pub async fn close(
        &self,
        handle: &Arc<Mutex<Session>>,
        discard: bool,
        reason: &str,
    ) -> Transcript {
        let mut session = handle.lock().await;
        let mut events = Vec::new();
        if discard {
            for pass in session.passes.drain(..) {
                pass.abort();
            }
            session.queue.clear();
            session.segments.clear();
            session.partial.clear();
        } else {
            let mut passes: Vec<tokio::task::JoinHandle<()>> = session.passes.drain(..).collect();
            // Whisper and the services invent words over plain noise.
            let faint = matches!(session.refiner.as_deref(), Some(Refiner::Local(_)));
            for seg in session.stream.finish(faint) {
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
        tracing::info!(
            session_id = %session.id,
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
        transcript
    }

    pub async fn list(&self) -> Vec<SessionSummary> {
        let handles: Vec<Arc<Mutex<Session>>> = self.inner.lock().await.values().cloned().collect();
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            let s = handle.lock().await;
            out.push(SessionSummary {
                session_id: s.id.clone(),
                model: s.model.clone(),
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

    async fn deliver(&self, output_function_id: &Output, event: &TranscriptEvent) {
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
            let refined = job.refined_text().await;
            let mut session = handle.lock().await;
            let output = session.output_function_id.clone();
            for event in session.settle(index, refined) {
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

async fn deliver(emitter: &Emitter, output_function_id: &Output, event: &TranscriptEvent) {
    // An utterance without words: a noise the volume took for speech. A call
    // is told, since it had stopped to listen.
    let noise = event.kind == TranscriptKind::Final && event.text.trim().is_empty();
    match output_function_id {
        Output::Function(_) if noise => {}
        Output::Function(id) => {
            emitter.deliver_direct(id, event).await;
            emitter.emit(EventKind::Transcript, event).await;
        }
        Output::Reader(reader) => {
            let _ = reader.send(event.clone());
        }
    }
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
                language: None,
            })),
            failure: None,
        };
        assert_eq!(
            job(cfg.clone()).refined_text().await.as_deref(),
            Some("Bom dia.")
        );

        let slow_model = tmp.path().join("slow.bin");
        std::fs::write(&slow_model, b"custom weights").unwrap();
        cfg.stt.whisper_cpp.model = slow_model.to_string_lossy().into_owned();
        assert_eq!(job(cfg).refined_text().await, None);
    }

    /// Syllables at speaking level with short gaps, then `silence` seconds.
    fn spoken(secs: f32, silence: f32) -> Vec<f32> {
        let rate = TARGET_SAMPLE_RATE as f32;
        (0..((secs + silence) * rate) as usize)
            .map(|i| {
                let t = i as f32 / rate;
                let loud = t < secs && (t % 0.22) < 0.16;
                if loud {
                    0.1 * (t * 220.0 * std::f32::consts::TAU).sin()
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn pcm(samples: &[f32]) -> String {
        use base64::Engine as _;
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s * 32767.0) as i16).to_le_bytes())
            .collect();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// Sessions over the external Whisper fixture, which hears "Bom dia." in
    /// everything.
    #[cfg(unix)]
    fn portuguese(
        dir: &std::path::Path,
        weights: &str,
    ) -> (
        Sessions,
        Arc<crate::events::test_support::RecordingDeliverer>,
    ) {
        let model = dir.join(weights);
        std::fs::write(&model, b"custom weights").unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.backend = SttBackend::WhisperCpp;
        cfg.stt.whisper_cpp.model = model.to_string_lossy().into_owned();
        cfg.stt.whisper_cpp.command =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/whisper-cli.sh").into();
        cfg.stt.whisper_cpp.timeout_secs = 1;
        let recorder = Arc::new(crate::events::test_support::RecordingDeliverer::default());
        let sessions = Sessions::new(
            // Never connected: this engine asks nothing of iii.
            Arc::new(IIIClient::new("ws://127.0.0.1:1")),
            Arc::new(Engine::new()),
            Arc::new(Emitter::new(recorder.clone())),
            Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
        );
        (sessions, recorder)
    }

    #[cfg(unix)]
    fn transcripts(
        recorder: &crate::events::test_support::RecordingDeliverer,
    ) -> Vec<(String, String, Option<String>)> {
        let calls = recorder.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(id, _)| id == "app::words")
            .map(|(_, event)| {
                let field = |name: &str| event[name].as_str().map(str::to_string);
                (
                    field("kind").unwrap(),
                    field("text").unwrap(),
                    field("reason"),
                )
            })
            .collect()
    }

    #[test]
    fn a_sentence_the_live_model_missed_is_closed_by_its_volume() {
        let mut missed = Missed::new(&WorkerConfig::default());
        let mut feed = |audio: Vec<f32>, written: bool| {
            let spans = audio.chunks(1_600).filter_map(|c| missed.feed(c, written));
            spans.collect::<Vec<_>>()
        };
        assert!(feed(spoken(0.0, 1.0), false).is_empty());
        // The model writes this one: nothing to do, then or later.
        assert!(feed(spoken(1.0, 1.0), true).is_empty());
        assert!(feed(spoken(0.0, 1.0), false).is_empty());
        // Not this one, and the silence is a little longer than its own.
        assert!(feed(spoken(1.0, 1.1), false).is_empty());
        let spans = feed(spoken(0.0, 0.3), false);
        assert_eq!(spans.len(), 1);
        assert!((3.9..=4.1).contains(&spans[0].secs().0));
        // A knock is not a sentence, and one that stop ends is.
        assert!(feed(spoken(0.1, 1.5), false).is_empty());
        assert!(feed(spoken(0.8, 0.0), false).is_empty());
        assert!(missed.finish().is_some());
        assert_eq!(missed.found, 2);
        assert!(missed.finish().is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_language_without_live_words_gets_whole_sentences() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, recorder) = portuguese(dir.path(), "model.bin");
        let handle = sessions
            .start("app::words".into(), Some("pt-BR".into()))
            .await
            .unwrap();
        let id = {
            let session = handle.lock().await;
            assert!(!session.live_words());
            session.id.clone()
        };
        // Silence, a sentence that its silence closes, and one that stop ends.
        let mut audio = vec![0.0; TARGET_SAMPLE_RATE as usize];
        audio.extend(spoken(1.0, 1.2));
        audio.extend(spoken(0.7, 0.0));
        for (seq, chunk) in audio.chunks(1_600).enumerate() {
            sessions.push(&id, seq as u64, &pcm(chunk)).await.unwrap();
        }
        let (transcript, error) = sessions.stop(&id, false, "stopped").await.unwrap();
        assert_eq!(transcript.text, "Bom dia. Bom dia.");
        assert_eq!(error, None);
        let first = &transcript.segments[0];
        assert!((0.8..=1.1).contains(&first.start_secs.unwrap()));

        let said = |kind: &str, text: &str, reason: Option<&str>| {
            (kind.to_string(), text.to_string(), reason.map(String::from))
        };
        assert_eq!(
            transcripts(&recorder),
            vec![
                said("final", "Bom dia.", None),
                said("final", "Bom dia.", None),
                said("closed", "Bom dia. Bom dia.", Some("stopped")),
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn speech_nobody_could_write_is_said_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, recorder) = portuguese(dir.path(), "slow.bin");
        let handle = sessions
            .start("app::words".into(), Some("pt-BR".into()))
            .await
            .unwrap();
        let id = handle.lock().await.id.clone();
        let audio = spoken(1.0, 0.0);
        sessions.push(&id, 1, &pcm(&audio)).await.unwrap();
        let (transcript, error) = sessions.stop(&id, false, "stopped").await.unwrap();
        assert_eq!(transcript.text, "");
        assert!(error.unwrap().contains("timed out"));
        let events = transcripts(&recorder);
        assert_eq!(events[0].0, "error");
        assert!(events[0].2.as_deref().unwrap().contains("timed out"));
        assert_eq!(events[1].0, "closed");
    }

    #[tokio::test]
    async fn a_language_nobody_writes_is_refused_with_the_model_to_download() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = WorkerConfig {
            models_dir: dir.path().to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let sessions = Sessions::new(
            Arc::new(IIIClient::new("ws://127.0.0.1:1")),
            Arc::new(Engine::new()),
            Arc::new(Emitter::new(Arc::new(crate::events::NoopDeliverer))),
            Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
        );
        let refusal = sessions
            .start("app::words".into(), Some("pt-BR".into()))
            .await
            .err()
            .expect("no model is installed");
        let refusal: serde_json::Value = serde_json::from_str(&refusal).unwrap();
        assert_eq!(refusal["code"], "model_missing");
        assert_eq!(refusal["model"]["id"], "parakeet-tdt-0.6b-v3");
        assert_eq!(sessions.count().await, 0);
    }
}
