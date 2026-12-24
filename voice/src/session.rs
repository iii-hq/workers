//! Dictation sessions: one open recognizer stream per caller, fed by
//! `voice::dictation::push`, delivering transcript events straight to the
//! caller's function and as calls of `voice::on-transcript` to its observers.
//!
//! Each session keeps the audio of the utterance in progress. When the
//! streaming recognizer ends an utterance, that audio goes through the
//! second-pass model (when it is loaded) and the `final` event carries the
//! refined text; the streaming text stands otherwise. A session in a language
//! the streaming model does not write, or without that model, has no live
//! words: the volume ends its utterances and only the second pass writes them,
//! unless the service that listens writes them while they are said
//! ([`crate::live`]). A second pass that hears nothing has the last word too:
//! the utterance was a noise. Events carry a
//! per-session sequence number so a receiver can drop anything it already
//! saw. A session that goes quiet for `session_idle_secs` is closed by the
//! sweep with reason `idle`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iii_sdk::IIIClient;
use tokio::sync::{Mutex, mpsc, watch};

use crate::agreed::{self, Agreed};
use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::cleanup::{ByAStep, Leave};
use crate::config::{SttBackend, WorkerConfig};
use crate::configuration::ConfigCell;
use crate::engine::{self, Engine, FAINT_SPEECH, FinalLoaded, Segment, Step, Stream, Transcript};
use crate::events::{
    Emitter, EventKind, SessionStartedEvent, SessionStoppedEvent, TranscriptEvent, TranscriptKind,
};
use crate::language_choice;
use crate::line::Line;
use crate::live::{self, Live};
use crate::problem::{Problem, Service, Side};
use crate::utterance::{self, Detector, Span};

/// Bytes accepted per push, decoded. 64 KiB is two seconds of 16 kHz PCM.
pub const MAX_PUSH_BYTES: usize = 64 * 1024;
/// Audio kept for the utterance in progress, in samples: past this the
/// oldest audio is dropped, so a runaway utterance cannot grow memory.
const MAX_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 60;
/// Audio kept from before the streaming recognizer's utterance start, so the
/// second pass hears the onset of the first word.
const ONSET_PAD_SAMPLES: usize = 8_000;
/// Audio before the sound a sentence begins with, for the same reason. The
/// sentence before ends there, well inside the pause between the two.
const ONSET_LEAD_SAMPLES: usize = 3_200;
/// Audio a call keeps while the live model has heard no word: it needs up to
/// a second to write the first one.
const LIVE_ONSET_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 2;
/// How much later than the live model the volume closes a sentence that the
/// model wrote nothing of.
const MISSED_GRACE_SECS: f64 = 0.4;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Where a finished utterance goes for its final text. Live words come from
/// the local streaming model, when it is here and left on; the second pass
/// follows the configured engine, so the model or the service a person picked
/// is the one that writes the transcript.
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

/// What one second pass answered.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Keep the model a second pass reported, once each. The model of a blank
/// answer wrote nothing.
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
        SttBackend::Local | SttBackend::WhisperCpp | SttBackend::Off => String::new(),
    }
}

/// Choose the actual listener before asking whether the caller agreed to it.
/// The same choice must reach the router even if the language has a regional
/// override or the router resolves a bare id during the check.
pub(crate) fn listening_route(
    cfg: Arc<WorkerConfig>,
    language: Option<&str>,
    agreed: &Agreed,
) -> Arc<WorkerConfig> {
    if !agreed.is_told() || cfg.stt.backend != SttBackend::Router {
        return cfg;
    }
    let language = language_choice::normalized(language);
    Arc::new(with_router_model((*cfg).clone(), language.as_deref()))
}

/// `cfg` with the router's model settled for a session in `language`, else in
/// `stt.router.language`. The whole tag picks among the speech settings, before
/// the service gets its first subtag: `de-CH` may have another model than `de`.
pub(crate) fn with_router_model(mut cfg: WorkerConfig, language: Option<&str>) -> WorkerConfig {
    if cfg.stt.backend != SttBackend::Router {
        return cfg;
    }
    if let Some(tag) = language {
        cfg.stt.router.language = tag.to_string();
    }
    let model = crate::router::dictation_model(&cfg).map(str::to_string);
    let model = model.unwrap_or_default();
    // A language override chooses a final model. It cannot opt that model
    // into live audio, even if a stale service choice names its provider.
    if model != cfg.stt.router.model.trim() && !cfg.stt.live_words_from.trim().is_empty() {
        cfg.stt.live_words = false;
        cfg.stt.live_words_from.clear();
    }
    cfg.stt.router.model = model;
    // Settled: the first subtag must not pick again.
    cfg.speech.languages.clear();
    cfg
}

impl Refiner {
    async fn refine(&self, audio: Vec<f32>) -> Result<Refined, String> {
        match self {
            Refiner::Local(loaded) => refine_within(loaded.refine(&audio), REFINE_TIMEOUT_MS)
                .await
                .map(Refined::from),
            Refiner::WhisperCpp {
                engine,
                cfg,
                language,
            } => refine_within(
                engine.whisper.transcribe(cfg, audio, language.as_deref()),
                REFINE_TIMEOUT_MS,
            )
            .await
            .map(|transcript| crate::whisper_cpp::words_said(transcript).into()),
            Refiner::Remote { iii, cfg, language } => match cfg.stt.backend {
                SttBackend::Router => crate::router::transcribe_within(
                    iii,
                    cfg,
                    &audio,
                    language.as_deref(),
                    REFINE_TIMEOUT_MS,
                )
                .await
                .map(|(transcript, model)| Refined {
                    text: transcript.text,
                    model: Some(model),
                }),
                SttBackend::Openai => refine_within(
                    async {
                        let cfg = crate::address::with_key(iii, cfg, Side::Listening).await?;
                        engine::remote_transcribe(&cfg, &audio, language.as_deref()).await
                    },
                    REFINE_TIMEOUT_MS,
                )
                .await
                .map(|transcript| transcript.text.into()),
                SttBackend::Local | SttBackend::WhisperCpp | SttBackend::Off => {
                    Ok(String::new().into())
                }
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

    /// Somebody is saying what the model has no words for.
    fn speaking(&self) -> bool {
        self.detector.speaking_since().is_some()
    }

    fn finish(&mut self) -> Option<Span> {
        if !self.speaking() {
            return None;
        }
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
    /// Something was said that is not written yet, by its words or by its
    /// volume.
    pub unwritten: bool,
}

/// One committed segment on its way to the second pass.
struct RefineJob {
    index: usize,
    audio: Vec<f32>,
    refiner: Option<Arc<Refiner>>,
    /// It was sent while it was said, and its text is on the way.
    live: Option<live::Sentence>,
}

/// What the second pass made of one utterance.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pass {
    /// Its words, or none: it was a noise, whatever the live model wrote.
    Heard(Refined),
    /// It could not listen, and the streaming text stands.
    Failed(String),
    /// There is no second pass.
    Absent,
}

impl RefineJob {
    async fn run(self) -> Pass {
        if let Some(live) = self.live
            && let Some(text) = live.text().await
        {
            return Pass::Heard(text.into());
        }
        let Some(refiner) = &self.refiner else {
            return Pass::Absent;
        };
        match refiner.refine(self.audio).await {
            Ok(Refined { text, model }) => Pass::Heard(Refined {
                text: text.trim().to_string(),
                model,
            }),
            Err(error) => {
                tracing::warn!(%error, "second pass failed; the streaming text stands, if any");
                Pass::Failed(error)
            }
        }
    }
}

/// Second passes finish in any order; Final events must leave in segment
/// order. Each staged segment waits here until every earlier one has its
/// text.
#[derive(Default)]
struct RefineQueue {
    pending: VecDeque<(usize, Option<Pass>)>,
}

impl RefineQueue {
    fn stage(&mut self, index: usize) {
        self.pending.push_back((index, None));
    }

    /// One before `index` has no text yet.
    fn waits_before(&self, index: usize) -> bool {
        self.pending
            .front()
            .is_some_and(|(first, _)| *first < index)
    }

    fn settle(&mut self, index: usize, pass: Pass) -> Vec<(usize, Pass)> {
        if let Some(slot) = self.pending.iter_mut().find(|(i, _)| *i == index) {
            slot.1 = Some(pass);
        }
        let mut ready = Vec::new();
        while let Some((index, Some(_))) = self.pending.front() {
            let index = *index;
            let (_, pass) = self.pending.pop_front().expect("front was checked");
            ready.extend(pass.map(|pass| (index, pass)));
        }
        ready
    }

    fn clear(&mut self) {
        self.pending.clear();
    }
}

/// Said once and for good: the person takes back what nobody wrote yet, in a
/// session and in those that go on from it. No sound of theirs leaves after it.
#[derive(Clone)]
pub struct TakenBack(Arc<watch::Sender<bool>>);

impl Default for TakenBack {
    fn default() -> Self {
        Self(Arc::new(watch::channel(false).0))
    }
}

impl TakenBack {
    pub fn say(&self) {
        self.0.send_replace(true);
    }

    async fn said(&self) {
        let _ = self.0.subscribe().wait_for(|said| *said).await;
    }
}

pub struct Session {
    pub id: String,
    pub output_function_id: Output,
    /// The live model and, after `+`, the second-pass model asked for.
    pub model: String,
    /// Models the router reported for the second passes that answered.
    final_models: Vec<String>,
    /// The language the caller named.
    pub language: Option<String>,
    /// Who the person said yes to.
    agreed: Agreed,
    /// Of the call that opened it.
    by_a_step: Option<ByAStep>,
    /// The settings it was opened with.
    had: Arc<WorkerConfig>,
    pub(crate) taken_back: TakenBack,
    stream: Ears,
    /// Why an utterance has no text, once one could not be written.
    failure: Option<String>,
    /// Why the live words had to stand for the chosen service's, or stopped.
    stood_in: Option<Problem>,
    /// The service writes each sentence while it is said.
    live: Option<Live>,
    /// The sentence being said, on its way to it.
    sentence: Option<live::Sentence>,
    /// Up to where it was sent before, in samples since the first one.
    sent_to: usize,
    refiner: Option<Arc<Refiner>>,
    seq: u64,
    last_push_seq: Option<u64>,
    line: Arc<Line>,
    segments: Vec<Segment>,
    /// When each of them began to be said.
    begins: Vec<Instant>,
    partial: String,
    /// Audio since the last committed segment, for the second pass.
    utterance: Vec<f32>,
    /// The silence that closes a sentence, in samples.
    silence: usize,
    /// Committed segments whose second pass has not settled yet.
    queue: RefineQueue,
    /// Second passes still running; drained on stop.
    passes: Vec<tokio::task::JoinHandle<()>>,
    pub started_at: Instant,
    last_audio: Instant,
}

impl Session {
    /// A replacement call can bring the first consent list. Check the actual
    /// listener of the unfinished sentence and pin it before the final pass.
    pub(crate) async fn hold_last_listener(
        session: &Mutex<Self>,
        agreed: &Agreed,
    ) -> Result<(), Problem> {
        let refiner = session.lock().await.refiner.clone();
        if let Some(Refiner::Remote { iii, cfg, language }) = refiner.as_deref() {
            let held = agreed::held(iii, cfg.clone(), Side::Listening, agreed).await?;
            session.lock().await.refiner = Some(Arc::new(Refiner::Remote {
                iii: iii.clone(),
                cfg: held,
                language: language.clone(),
            }));
        }
        Ok(())
    }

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
            problem: None,
            began: None,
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
        matches!(self.stream, Ears::Live(..)) || self.live.as_ref().is_some_and(Live::works)
    }

    /// Send what was just said to who writes it while it is said; `follow`
    /// is told where a sentence that begins here begins.
    fn say_live(&mut self, follow: impl FnOnce(&Live, live::Turn, usize) -> live::Sentence) {
        let (Some(live), Ears::Volume(detector)) = (&self.live, &self.stream) else {
            return;
        };
        // More than a knock: that costs nothing.
        let Some(since) = detector.speaking_since() else {
            return;
        };
        if self.sentence.is_none() {
            if !live.works() {
                return;
            }
            let Some(turn) = live.turn() else {
                return;
            };
            let from = since
                .saturating_sub(ONSET_LEAD_SAMPLES)
                .max(self.sent_to)
                .max(detector.fed() - self.utterance.len());
            self.sentence = Some(follow(live, turn, from));
        }
        self.send_live();
    }

    fn send_live(&mut self) {
        if let (Some(sentence), Ears::Volume(detector)) = (&mut self.sentence, &self.stream) {
            let until = detector.voiced_to() + live::TAIL_SAMPLES;
            sentence.send(&self.utterance, detector.fed(), until);
        }
    }

    fn speaking(&self) -> bool {
        match &self.stream {
            Ears::Live(..) => !self.partial.trim().is_empty(),
            Ears::Volume(detector) => detector.speaking_since().is_some(),
        }
    }

    /// The live model may still write nothing of what the volume heard.
    fn unwritten(&self) -> bool {
        let missed = match &self.stream {
            Ears::Live(_, missed) => missed.as_ref(),
            Ears::Volume(_) => None,
        };
        nobody_wrote(self.speaking(), missed.map(|missed| &**missed))
    }

    /// Something was said that is not written yet.
    pub fn owes_words(&self) -> bool {
        self.unwritten() || self.passes.iter().any(|pass| !pass.is_finished())
    }

    /// Without live words, keep the utterance in progress and its onset, not
    /// the silence before it. Before anything was heard it all stays: the
    /// microphone may be fainter than the volume that opens an utterance.
    fn trim(&mut self) {
        let detector = match &self.stream {
            Ears::Volume(detector) => detector,
            // The second pass gets the words of the person alone: a long
            // silence before them makes it mishear, and a call hears the
            // agent meanwhile.
            Ears::Live(_, missed)
                if (missed.is_some() || matches!(self.output_function_id, Output::Reader(_)))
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
    /// live words keep flowing meanwhile. A sentence closes a while after its
    /// silence began, and the next one may be under way by then: the audio is
    /// parted before its first sound. Otherwise the utterance buffer keeps a
    /// short tail, for an onset too faint to tell.
    fn stage(&mut self, seg: Segment) -> RefineJob {
        self.send_live();
        let mut live = self.sentence.take();
        if let Some(sentence) = &mut live {
            self.sent_to = sentence.ends();
        }
        let mut seg = seg;
        if matches!(self.stream, Ears::Volume(_)) {
            // What was on the screen stands, should nobody write the rest.
            let shown = std::mem::take(&mut self.partial);
            if seg.text.is_empty() {
                seg.text = shown;
            }
        }
        let heard = self.utterance.len();
        let audio = match utterance::began_again(&self.utterance, self.silence) {
            Some(onset) => {
                let next = onset.saturating_sub(ONSET_LEAD_SAMPLES);
                self.utterance.drain(..next).collect()
            }
            None => {
                let audio = self.utterance.clone();
                let keep = self.utterance.len().min(ONSET_PAD_SAMPLES);
                self.utterance.drain(..audio.len() - keep);
                audio
            }
        };
        let begins = utterance::begins(&audio, self.silence).unwrap_or(0);
        let ago = (heard - begins) as f32 / TARGET_SAMPLE_RATE as f32;
        let began = self.last_audio.checked_sub(Duration::from_secs_f32(ago));
        self.begins.push(began.unwrap_or(self.last_audio));
        self.partial.clear();
        let index = self.segments.len();
        self.segments.push(seg);
        self.queue.stage(index);
        RefineJob {
            index,
            audio,
            refiner: self.refiner.clone(),
            live,
        }
    }

    /// The text so far of the sentence `index`, for the screen; `None` while
    /// one before it has no text.
    fn so_far(&mut self, index: usize, text: String) -> Option<TranscriptEvent> {
        match self.segments.get_mut(index) {
            Some(segment) => segment.text = text.clone(),
            None => self.partial = text.clone(),
        }
        if self.queue.waits_before(index) {
            return None;
        }
        let mut event = self.event(TranscriptKind::Partial, text, None);
        event.segment = index as u32;
        Some(event)
    }

    /// The service stopped to write while words are said: the rest goes whole.
    fn live_stopped(&mut self, index: usize, service: Service) -> TranscriptEvent {
        let problem = Problem::live_words_stopped(service);
        self.stood_in.get_or_insert_with(|| problem.clone());
        let mut event = self.event(TranscriptKind::Partial, String::new(), None);
        event.segment = index as u32;
        event.problem = Some(problem);
        event
    }

    /// Take one finished second pass and turn every segment that is now
    /// complete, front of the queue first, into its Final event.
    fn settle(&mut self, index: usize, pass: Pass) -> Vec<TranscriptEvent> {
        let mut events = Vec::new();
        for (index, pass) in self.queue.settle(index, pass) {
            let mut lost = None;
            let mut problem = None;
            match pass {
                Pass::Heard(refined) => {
                    note_model(&mut self.final_models, &refined);
                    self.segments[index].text = refined.text;
                }
                Pass::Failed(error) => {
                    let (words, known) = crate::problem::told(&error);
                    problem = known;
                    if self.segments[index].text.trim().is_empty() {
                        self.failure = Some(error);
                        lost = Some(words);
                    } else {
                        self.stood_in = problem.clone().or(self.stood_in.take());
                    }
                }
                Pass::Absent => {}
            }
            let text = self.segments[index].text.clone();
            let segment = self.segments[index].segment;
            let kind = match lost {
                Some(_) => TranscriptKind::Error,
                None => TranscriptKind::Final,
            };
            let mut event = self.event(kind, text, lost);
            event.segment = segment;
            event.problem = problem;
            event.began = Some(self.begins[index]);
            events.push(event);
        }
        events
    }

    fn transcript(&self) -> Transcript {
        let mut segments = self.segments.clone();
        segments.retain(|segment| !segment.text.trim().is_empty());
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

/// A dictation this long is no slip of the finger: without a word in it, the
/// person is told, also when nothing in it was as loud as speech.
const NO_QUICK_TAP_SECS: f32 = 3.0;

/// What a dictation came to.
pub struct Written {
    pub transcript: Transcript,
    /// Models the router reported for the second passes that wrote text.
    pub final_models: Vec<String>,
    /// Why part of the speech has no text.
    pub error: Option<String>,
    /// What a person can do about it, about a service that failed while the
    /// live words stood in, or about sound without a word in it.
    pub problem: Option<Problem>,
    /// Who may tidy it.
    pub leave: Leave,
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
        }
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

    /// Open a session, in `language` when the caller names one, and prime
    /// its stream.
    pub async fn start(
        &self,
        output_function_id: String,
        language: Option<String>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        let cfg = self.config().await;
        self.start_with(cfg, output_function_id, language, Agreed::default(), None)
            .await
    }

    /// The same with the settings in `cfg`, which the session keeps to its
    /// end: whoever is chosen meanwhile gets nothing of it. `by_a_step` says
    /// whether a step opens it.
    pub async fn start_with(
        &self,
        cfg: Arc<WorkerConfig>,
        output_function_id: String,
        language: Option<String>,
        agreed: Agreed,
        by_a_step: Option<ByAStep>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        validate_output_function_id(&output_function_id)?;
        let max_sessions = cfg.max_sessions;
        let full = || {
            format!(
                "{max_sessions} dictation sessions are already open (max_sessions); stop one first"
            )
        };
        if self.count().await >= max_sessions {
            return Err(full());
        }
        let handle = self
            .open_with(
                cfg,
                Output::Function(output_function_id),
                language,
                agreed,
                None,
            )
            .await?;
        let (id, model) = {
            let mut session = handle.lock().await;
            // Before the event: from there on anybody can end it.
            session.by_a_step = by_a_step;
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
        self.open_with(cfg, output_function_id, language, Agreed::default(), None)
            .await
    }

    /// The same with the settings in `cfg`. `before`: the live words of the
    /// session that this one goes on from.
    pub(crate) async fn open_with(
        &self,
        cfg: Arc<WorkerConfig>,
        output_function_id: Output,
        language: Option<String>,
        agreed: Agreed,
        before: Option<Option<Live>>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        if cfg.stt.backend == SttBackend::Off {
            return Err(Problem::off(Side::Listening).into());
        }
        let had = cfg.clone();
        let language_choice::Plan { live, cfg } =
            self.engine.plan(&cfg, language.as_deref()).await?;
        let cfg = Arc::new(with_router_model(cfg, language.as_deref()));
        let by_service = match &before {
            // Asked once a call: nobody waits for the router between sentences.
            Some(before) => before.is_some() && cfg.live_service().is_some(),
            None => crate::router::writes_live(&self.iii, &cfg).await,
        };
        let loaded = if live {
            Some(self.engine.ensure_loaded(&cfg).await?)
        } else {
            None
        };
        // The recognizers know a language by its first subtag.
        let hint = language.as_deref().map(language_choice::primary);
        let refiner = match cfg.stt.backend {
            SttBackend::Off => None,
            SttBackend::Local => match self.engine.ensure_final_loaded(&cfg).await {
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
                language: hint.clone(),
            }),
            SttBackend::Router | SttBackend::Openai => Some(Refiner::Remote {
                iii: self.iii.clone(),
                cfg: cfg.clone(),
                language: hint.clone(),
            }),
        };
        let by_service = by_service.then(|| {
            let (iii, cfg) = (self.iii.clone(), cfg.clone());
            let mut live = Live::new(Arc::new(crate::router::LiveSpeech::new(iii, &cfg, hint)));
            if let Some(Some(before)) = &before {
                live.goes_on_from(before);
            }
            live
        });
        let refiner = refiner.map(Arc::new);
        let model = [
            loaded.as_ref().map(|l| l.key.model.clone()),
            refiner.as_ref().map(|r| r.label()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("+");
        // Whoever can write what the live model missed gets it, whether the
        // caller named a language or not.
        let missed = refiner.is_some().then(|| Box::new(Missed::new(&cfg)));
        let id = format!("d_{}", uuid::Uuid::new_v4().simple());
        tracing::info!(session_id = %id, model = %model, output = %output_function_id, live_words = live || by_service.is_some(), "dictation session started");
        let session = Session {
            id,
            output_function_id,
            model,
            final_models: Vec::new(),
            language,
            agreed,
            by_a_step: None,
            had,
            taken_back: TakenBack::default(),
            stream: match &loaded {
                Some(loaded) => Ears::Live(loaded.open_stream(), missed),
                None => Ears::Volume(Box::new(Detector::new(&cfg))),
            },
            failure: None,
            stood_in: None,
            live: by_service,
            sentence: None,
            sent_to: 0,
            refiner,
            seq: 0,
            last_push_seq: None,
            line: Arc::default(),
            segments: Vec::new(),
            begins: Vec::new(),
            partial: String::new(),
            utterance: Vec::new(),
            silence: utterance::samples(cfg.stt.silence_after_speech_secs),
            queue: RefineQueue::default(),
            passes: Vec::new(),
            started_at: Instant::now(),
            last_audio: Instant::now(),
        };
        Ok(Arc::new(Mutex::new(session)))
    }

    /// The session that goes on where `before` ends, for the same reader, with
    /// who listens now if its person was asked about them. A service that
    /// stopped its live words is not asked for them again.
    pub async fn open_next(
        &self,
        before: &Arc<Mutex<Session>>,
    ) -> Result<Arc<Mutex<Session>>, String> {
        let (output, language, live, agreed, had, taken_back) = {
            let before = before.lock().await;
            (
                before.output_function_id.clone(),
                before.language.clone(),
                before.live.clone(),
                before.agreed.clone(),
                before.had.clone(),
                before.taken_back.clone(),
            )
        };
        let now = self.config().await;
        let now = listening_route(now, language.as_deref(), &agreed);
        let cfg = agreed::held_or(&self.iii, now, Side::Listening, &agreed, &had).await;
        let next = self
            .open_with(cfg, output, language, agreed, Some(live))
            .await?;
        next.lock().await.taken_back = taken_back;
        Ok(next)
    }

    /// Feed one base64 PCM chunk. Returns the milliseconds of audio it held.
    pub async fn push(&self, id: &str, seq: u64, pcm16_base64: &str) -> Result<u32, String> {
        let handle = self.get(id).await?;
        let samples = decode(pcm16_base64)?;
        let line = handle.lock().await.line.clone();
        let _turn = line.turn(seq).await?;
        self.feed(&handle, seq, samples)
            .await
            .map(|heard| heard.queued_ms)
    }

    /// Feed a session the caller holds, with chunks that come in order.
    pub async fn feed(
        &self,
        handle: &Arc<Mutex<Session>>,
        seq: u64,
        samples: Vec<f32>,
    ) -> Result<Heard, String> {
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
        let mut events = Vec::new();
        let step = match &session.live {
            Some(_) => live::STEP_SAMPLES,
            None => samples.len().max(1),
        };
        // A muted microphone brings an empty chunk.
        let nothing = samples.is_empty().then_some(&samples[..]);
        for samples in samples.chunks(step).chain(nothing) {
            session.buffer(samples);
            let step = session.stream.feed(samples);
            for seg in step.finals {
                let job = session.stage(seg);
                let taken_back = session.taken_back.clone();
                let pass = self.spawn_pass(handle.clone(), taken_back, job);
                session.passes.push(pass);
            }
            if let Some(partial) = step.partial {
                session.partial = partial.clone();
                events.push(session.event(TranscriptKind::Partial, partial, None));
            }
            let index = session.segments.len();
            let taken_back = session.taken_back.clone();
            session.say_live(|live, turn, from| {
                self.follow(handle, taken_back, live, turn, index, from)
            });
            session.trim();
        }
        session.passes.retain(|pass| !pass.is_finished());
        let (speaking, unwritten) = (session.speaking(), session.unwritten());
        let output = session.output_function_id.clone();
        drop(session);
        for event in events {
            self.deliver(&output, &event).await;
        }
        Ok(Heard {
            queued_ms: ((samples.len() as f32 / TARGET_SAMPLE_RATE as f32) * 1000.0) as u32,
            speaking,
            unwritten,
        })
    }

    /// Close a session, flushing the recognizer unless `discard`.
    pub async fn stop(&self, id: &str, discard: bool, reason: &str) -> Result<Written, String> {
        if !discard {
            // The last words may still be on their way in.
            let line = self.get(id).await?.lock().await.line.clone();
            line.quiet().await;
        }
        let handle = self
            .inner
            .lock()
            .await
            .remove(id)
            .ok_or("no dictation session with this session_id")?;
        if discard {
            // A chunk that waits for its turn may still come in and close it.
            handle.lock().await.taken_back.say();
        }
        let transcript = self.close(&handle, discard, reason).await;
        let (final_models, failure, stood_in, leave, heard) = {
            let session = handle.lock().await;
            (
                session.final_models.clone(),
                session.failure.clone(),
                session.stood_in.clone(),
                Leave {
                    agreed: session.agreed.clone(),
                    by_a_step: session.by_a_step.iter().cloned().collect(),
                },
                !session.segments.is_empty() || session.duration_secs() >= NO_QUICK_TAP_SECS,
            )
        };
        let no_words = heard && transcript.text.is_empty();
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
        let (error, problem) = match failure.filter(|_| !discard) {
            Some(failure) => {
                let (words, problem) = crate::problem::told(&failure);
                (Some(words), problem)
            }
            None => (
                None,
                stood_in
                    .or_else(|| no_words.then(Problem::no_words))
                    .filter(|_| !discard),
            ),
        };
        Ok(Written {
            transcript,
            final_models,
            error,
            problem,
            leave,
        })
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
            session.sentence = None;
            session.queue.clear();
            session.segments.clear();
            session.partial.clear();
            session.final_models.clear();
        } else {
            let mut passes: Vec<tokio::task::JoinHandle<()>> = session.passes.drain(..).collect();
            // Whisper and the services invent words over plain noise.
            let faint = matches!(session.refiner.as_deref(), Some(Refiner::Local(_)));
            for seg in session.stream.finish(faint) {
                let job = session.stage(seg);
                let taken_back = session.taken_back.clone();
                passes.push(self.spawn_pass(handle.clone(), taken_back, job));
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

    async fn deliver(&self, output_function_id: &Output, event: &TranscriptEvent) {
        deliver(&self.emitter, output_function_id, event).await;
    }

    /// Run one second pass off the session lock, then settle it and deliver
    /// the Final events that are ready, holding the lock through delivery so
    /// finals leave in segment order. What the person takes back is not sent
    /// to anybody, and nobody waits for the text of what was.
    fn spawn_pass(
        &self,
        handle: Arc<Mutex<Session>>,
        taken_back: TakenBack,
        job: RefineJob,
    ) -> tokio::task::JoinHandle<()> {
        let emitter = self.emitter.clone();
        tokio::spawn(async move {
            let index = job.index;
            let pass = tokio::select! {
                biased;
                () = taken_back.said() => return,
                pass = job.run() => pass,
            };
            let mut session = handle.lock().await;
            let output = session.output_function_id.clone();
            for event in session.settle(index, pass) {
                deliver(&emitter, &output, &event).await;
            }
        })
    }

    /// Send the sentence `index`, which begins at the sample `from`, to who
    /// writes it while it is said, and show its words as they come.
    fn follow(
        &self,
        handle: &Arc<Mutex<Session>>,
        taken_back: TakenBack,
        live: &Live,
        turn: live::Turn,
        index: usize,
        from: usize,
    ) -> live::Sentence {
        let (sound, heard) = mpsc::unbounded_channel();
        let (emitter, handle, live) = (self.emitter.clone(), handle.clone(), live.clone());
        let text = tokio::spawn(async move {
            let _turn = turn;
            // Under the lock, so that nothing of a sentence leaves after its
            // final text.
            let show = |text| {
                let (emitter, handle) = (emitter.clone(), handle.clone());
                async move {
                    let mut session = handle.lock().await;
                    if let Some(event) = session.so_far(index, text) {
                        deliver(&emitter, &session.output_function_id, &event).await;
                    }
                }
            };
            let end = tokio::select! {
                biased;
                () = taken_back.said() => return None,
                end = live::follow(&*live.writer, heard, show) => end,
            };
            match end {
                live::End::Text(text) => return Some(text),
                live::End::Broke if live.stop() => {
                    let mut session = handle.lock().await;
                    let event = session.live_stopped(index, live.writer.service());
                    deliver(&emitter, &session.output_function_id, &event).await;
                }
                live::End::Broke | live::End::GivenUp => {}
            }
            None
        });
        live::Sentence::new(from, sound, text)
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

/// Whether something was said that nobody wrote yet, so that a microphone that
/// is muted now closes it.
fn nobody_wrote(speaking: bool, missed: Option<&Missed>) -> bool {
    speaking || missed.is_some_and(Missed::speaking)
}

/// One push of audio.
pub fn decode(pcm16_base64: &str) -> Result<Vec<f32>, String> {
    audio::decode_pcm16_base64(pcm16_base64, MAX_PUSH_BYTES)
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
pub(crate) mod tests {
    use super::*;
    use crate::live::tests::Counts;

    /// A second pass that heard `text`, from an engine that names no model.
    fn heard(text: &str) -> Pass {
        Pass::Heard(text.to_string().into())
    }

    #[test]
    fn finals_leave_in_segment_order() {
        let mut queue = RefineQueue::default();
        queue.stage(0);
        queue.stage(1);
        let second = || heard("second");
        assert!(queue.settle(1, second()).is_empty());
        assert_eq!(
            queue.settle(0, Pass::Absent),
            vec![(0, Pass::Absent), (1, second())]
        );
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
    fn a_session_asks_for_the_final_model_of_its_whole_language_tag() {
        let mut cfg = WorkerConfig::default();
        cfg.stt.router.model = "openai::whisper-1".into();
        cfg.stt.router.language = "de".into();
        cfg.speech = serde_json::from_value(serde_json::json!({
            "languages": {
                "de": { "transcribe": { "final": "elevenlabs::scribe_v2" } },
                "de-CH": { "transcribe": { "final": "acme::swiss" } }
            }
        }))
        .unwrap();
        // Another engine keeps its settings as they are.
        assert_eq!(with_router_model(cfg.clone(), Some("de-CH")), cfg);
        cfg.stt.backend = SttBackend::Router;
        for (language, model) in [
            (Some("de-CH"), "acme::swiss"),
            (Some("de-AT"), "elevenlabs::scribe_v2"),
            (Some("en"), "openai::whisper-1"),
            (None, "elevenlabs::scribe_v2"),
        ] {
            let settled = with_router_model(cfg.clone(), language);
            assert_eq!(remote_label(&settled), model, "{language:?}");
            // The hint the service gets is the first subtag: it picks nothing.
            let hint = language.map(language_choice::primary);
            let again = with_router_model(settled, hint.as_deref());
            assert_eq!(again.stt.router.model, model, "{language:?}");
        }
        cfg.stt.live_words = true;
        cfg.stt.live_words_from = "service:openai".into();
        let service = |tag| with_router_model(cfg.clone(), Some(tag));
        assert_eq!(service("en").live_service(), Some("openai"));
        assert_eq!(service("de").live_service(), None);
        // The language cannot revive a service that no longer listens.
        cfg.stt.live_words_from = "service:elevenlabs".into();
        assert_eq!(
            with_router_model(cfg.clone(), Some("de")).live_service(),
            None
        );
        cfg.stt.router.model.clear();
        let settled = with_router_model(cfg, Some("en"));
        assert_eq!(remote_label(&settled), "router");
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
                language: None,
            })),
            live: None,
        };
        assert_eq!(job(cfg.clone()).run().await, heard("Bom dia."));

        let slow_model = tmp.path().join("slow.bin");
        std::fs::write(&slow_model, b"custom weights").unwrap();
        cfg.stt.whisper_cpp.model = slow_model.to_string_lossy().into_owned();
        assert!(matches!(job(cfg).run().await, Pass::Failed(_)));
    }

    /// Syllables at speaking level with short gaps, then `silence` seconds.
    pub(crate) fn spoken(secs: f32, silence: f32) -> Vec<f32> {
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
    pub(crate) fn portuguese(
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
        // A microphone muted now closes it too.
        assert!(nobody_wrote(false, Some(&missed)));
        assert!(missed.finish().is_some());
        assert_eq!(missed.found, 2);
        assert!(missed.finish().is_none());
        assert!(!nobody_wrote(false, Some(&missed)));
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
        let Written {
            transcript, error, ..
        } = sessions.stop(&id, false, "stopped").await.unwrap();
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
    async fn a_dictation_has_the_words_and_not_the_names_of_sounds() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, _) = portuguese(dir.path(), "sounds.bin");
        let handle = sessions.start("app::words".into(), None).await.unwrap();
        let id = handle.lock().await.id.clone();
        let sound = spoken(1.0, 0.0);
        sessions.push(&id, 0, &pcm(&sound)).await.unwrap();
        let written = sessions.stop(&id, false, "stopped").await.unwrap();
        assert_eq!(written.transcript.text, "Go ahead.");
        assert_eq!(written.problem, None);
        // A steady noise is not even asked about.
        let handle = sessions.start("app::words".into(), None).await.unwrap();
        let id = handle.lock().await.id.clone();
        let noise: Vec<f32> = (0..32_000).map(|at| [0.1, -0.05, -0.05][at % 3]).collect();
        for seq in 0..2 {
            sessions.push(&id, seq, &pcm(&noise)).await.unwrap();
        }
        let written = sessions.stop(&id, false, "stopped").await.unwrap();
        assert_eq!(written.transcript.text, "");
        assert_eq!(written.error, None);
        assert_eq!(written.problem.unwrap().code, "no_words");
        // Whoever threw it away or only touched the button is told nothing;
        // whoever spoke too low for the detector is.
        for (secs, level, discard, told) in [
            (4.0, 0.1, true, false),
            (0.2, 0.0, false, false),
            (4.0, 0.0, false, true),
        ] {
            let handle = sessions.start("app::words".into(), None).await.unwrap();
            let id = handle.lock().await.id.clone();
            let noise: Vec<f32> = (0..(secs * 16_000.0) as usize)
                .map(|at| [level, -level / 2.0, -level / 2.0][at % 3])
                .collect();
            for (seq, chunk) in noise.chunks(16_000).enumerate() {
                sessions.push(&id, seq as u64, &pcm(chunk)).await.unwrap();
            }
            let written = sessions.stop(&id, discard, "stopped").await.unwrap();
            assert_eq!(written.transcript.text, "");
            assert_eq!(written.problem.is_some(), told, "{secs} s at {level}");
        }
        // A file is written with all that Whisper heard in it.
        let cfg = sessions.config().await;
        let (whole, ..) = Engine::new().transcribe(&cfg, sound, None).await.unwrap();
        assert_eq!(whole.text, "[Music] Go ahead. (door closes)");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_sentence_after_a_long_silence_is_one_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, recorder) = portuguese(dir.path(), "model.bin");
        let handle = sessions
            .start("app::words".into(), Some("pt-BR".into()))
            .await
            .unwrap();
        let id = handle.lock().await.id.clone();
        // Longer than a sentence may be: the agent was speaking.
        let mut audio = spoken(1.0, 25.0);
        audio.extend(spoken(3.0, 25.0));
        for (seq, chunk) in audio.chunks(16_000).enumerate() {
            sessions.push(&id, seq as u64, &pcm(chunk)).await.unwrap();
        }
        sessions.stop(&id, false, "stopped").await.unwrap();
        let finals = transcripts(&recorder);
        let finals = finals.iter().filter(|(kind, ..)| kind == "final");
        assert_eq!(finals.count(), 2);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pushes_that_overtake_each_other_are_all_heard() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, recorder) = portuguese(dir.path(), "model.bin");
        let sessions = Arc::new(sessions);
        let handle = sessions
            .start("app::words".into(), Some("pt-BR".into()))
            .await
            .unwrap();
        let id = handle.lock().await.id.clone();
        let audio = spoken(3.0, 1.0);
        let mut pushes = tokio::task::JoinSet::new();
        let chunks: Vec<_> = (1..).zip(audio.chunks(1_600)).collect();
        // Bursts of ten, each the wrong way round.
        for burst in chunks.chunks(10) {
            for (seq, chunk) in burst.iter().rev() {
                let (sessions, id, seq, sound) = (sessions.clone(), id.clone(), *seq, pcm(chunk));
                pushes.spawn(async move { sessions.push(&id, seq, &sound).await });
            }
        }
        // The stop comes with the last ones still on their way.
        let transcript = sessions
            .stop(&id, false, "stopped")
            .await
            .unwrap()
            .transcript;
        while let Some(pushed) = pushes.join_next().await {
            assert_eq!(pushed.unwrap(), Ok(100));
        }
        assert_eq!(transcript.duration_secs, 4.0);
        assert_eq!(transcript.text, "Bom dia.");
        assert_eq!(transcripts(&recorder).len(), 2);
    }

    /// The live words `text`, committed, and what the second pass made of them.
    #[cfg(unix)]
    fn passes(session: &mut Session, text: &str, pass: Pass) -> (TranscriptKind, String) {
        let job = session.stage(Segment {
            segment: 0,
            text: text.into(),
            start_secs: None,
            end_secs: None,
        });
        let event = session.settle(job.index, pass).remove(0);
        (event.kind, event.reason.unwrap_or(event.text))
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_second_pass_that_hears_nothing_has_the_last_word() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, _) = portuguese(dir.path(), "model.bin");
        let output = Output::Function("app::words".into());
        let handle = sessions.open(output, Some("pt-BR".into())).await.unwrap();
        let mut session = handle.lock().await;
        let mut pass = |text: &str, pass| passes(&mut session, text, pass);
        let said = |kind, text: &str| (kind, text.to_string());
        assert_eq!(pass("The", heard("")), said(TranscriptKind::Final, ""));
        // One that could not listen says nothing about the words.
        let failed = || Pass::Failed("timed out".into());
        assert_eq!(
            pass("Run it", failed()),
            said(TranscriptKind::Final, "Run it")
        );
        assert_eq!(pass("", failed()), said(TranscriptKind::Error, "timed out"));
        // And its failure is not the next one's.
        assert_eq!(pass("", heard("")), said(TranscriptKind::Final, ""));
        assert_eq!(session.transcript().text, "Run it");
        assert_eq!(session.transcript().segments.len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_stopped_dictation_names_the_models_that_wrote_it() {
        let dir = tempfile::tempdir().unwrap();
        for discard in [false, true] {
            let (sessions, _) = portuguese(dir.path(), "model.bin");
            let start = sessions.start("app::words".into(), Some("pt-BR".into()));
            let handle = start.await.unwrap();
            let id = {
                let mut session = handle.lock().await;
                let by = |text: &str, model: &str| {
                    Pass::Heard(Refined {
                        text: text.into(),
                        model: Some(model.into()),
                    })
                };
                passes(&mut session, "", by("Bom dia.", "elevenlabs::scribe_v2"));
                passes(&mut session, "The", by("", "openai::whisper-1"));
                passes(&mut session, "Run it", Pass::Failed("timed out".into()));
                session.id.clone()
            };
            let listed = sessions.list().await.remove(0);
            assert_eq!(listed.final_models, ["elevenlabs::scribe_v2"]);
            let written = sessions.stop(&id, discard, "stopped").await.unwrap();
            if discard {
                assert_eq!(written.transcript.text, "");
                assert!(written.final_models.is_empty());
            } else {
                assert_eq!(written.transcript.text, "Bom dia. Run it");
                assert_eq!(written.final_models, ["elevenlabs::scribe_v2"]);
            }
        }
    }

    /// A session with nobody's words yet, cut by its volume.
    #[cfg(unix)]
    async fn heard_by_volume(dir: &std::path::Path) -> Arc<Mutex<Session>> {
        let (sessions, _) = portuguese(dir, "model.bin");
        let output = Output::Function("app::words".into());
        sessions.open(output, Some("pt-BR".into())).await.unwrap()
    }

    /// A final is written long after its words: a tap may come in between.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_final_says_when_its_words_began() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, _) = portuguese(dir.path(), "model.bin");
        let (words, mut heard) = mpsc::unbounded_channel();
        let language = Some("pt-BR".into());
        let session = sessions.open(Output::Reader(words), language).await;
        let session = session.unwrap();
        let mut said = spoken(0.0, 1.0);
        said.extend(spoken(1.0, 1.2));
        sessions.feed(&session, 1, said).await.unwrap();
        let fed = Instant::now();
        let event = heard.recv().await.unwrap();
        assert_eq!(event.kind, TranscriptKind::Final);
        let ago = fed.duration_since(event.began.unwrap()).as_secs_f32();
        assert!((2.0..2.8).contains(&ago), "{ago} s ago");
    }

    /// Whoever goes on after a short pause is already speaking when the live
    /// model closes the sentence before, since it hears late.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_next_sentence_keeps_its_first_sound_and_the_last_one_ends_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let handle = heard_by_volume(dir.path()).await;
        let mut session = handle.lock().await;
        let samples = |secs: f32| (secs * TARGET_SAMPLE_RATE as f32) as usize;
        // From words barely begun to as much as the model can be behind.
        for ahead in [0.1, 0.3, 0.5, 0.6, 0.7] {
            let mut said = spoken(1.0, 0.9);
            let first_sound = said.len();
            said.extend(spoken(ahead, 0.0));
            session.utterance = said.clone();
            let job = session.stage(Segment {
                segment: 0,
                text: "Why five tries".into(),
                start_secs: None,
                end_secs: None,
            });
            let kept = said.len() - session.utterance.len();
            assert!(kept <= first_sound, "{ahead} s ahead: starts {kept}");
            assert!(kept >= samples(1.0), "nothing of the sentence before");
            let more = job.audio.len().saturating_sub(first_sound);
            assert!(more <= samples(0.1), "{ahead} s ahead: {more} too many");
            assert_eq!(job.audio, said[..job.audio.len()]);
            assert!(job.audio.len() >= kept, "no sound falls between the two");
        }
    }

    /// The same for every size of push: a long one brings the end of the
    /// silence and the first words after it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_long_push_does_not_take_the_first_sound_of_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let handle = heard_by_volume(dir.path()).await;
        let mut session = handle.lock().await;
        let samples = |secs: f32| (secs * TARGET_SAMPLE_RATE as f32) as usize;
        let cfg = WorkerConfig::default();
        for push in [0.1, 0.3, 0.375, 0.45, 0.6] {
            for pause in (0..20).map(|step| 0.84 + step as f32 * 0.03) {
                session.stream = Ears::Volume(Box::new(Detector::new(&cfg)));
                session.utterance.clear();
                let mut said = spoken(1.0, pause);
                let first_sound = said.len();
                said.extend(spoken(1.0, 1.5));
                let mut fed = 0;
                let mut starts = 0;
                let mut heard = Vec::new();
                for chunk in said.chunks(samples(push)) {
                    fed += chunk.len();
                    session.buffer(chunk);
                    for seg in session.stream.feed(chunk).finals {
                        let audio = session.stage(seg).audio;
                        heard.push((starts, starts + audio.len()));
                    }
                    session.trim();
                    starts = fed - session.utterance.len();
                }
                let which = format!("pushes of {push} s, a pause of {pause} s: {heard:?}");
                let [(_, first_ends), (second_starts, _)] = heard[..] else {
                    panic!("two sentences: {which}");
                };
                assert!(first_ends <= first_sound + samples(0.1), "{which}");
                assert!(second_starts <= first_sound, "{which}");
                assert!(second_starts >= samples(1.0), "{which}");
            }
        }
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
        let Written {
            transcript, error, ..
        } = sessions.stop(&id, false, "stopped").await.unwrap();
        assert_eq!(transcript.text, "");
        assert!(error.unwrap().contains("timed out"));
        let events = transcripts(&recorder);
        assert_eq!(events[0].0, "error");
        assert!(events[0].2.as_deref().unwrap().contains("timed out"));
        assert_eq!(events[1].0, "closed");
    }

    /// A dictation whose sentences go live to `writer`, and whole to the
    /// Whisper fixture.
    #[cfg(unix)]
    async fn live_with(
        dir: &std::path::Path,
        weights: &str,
        writer: Counts,
    ) -> (
        Sessions,
        Arc<Mutex<Session>>,
        mpsc::UnboundedReceiver<TranscriptEvent>,
    ) {
        let (sessions, _) = portuguese(dir, weights);
        let (words, heard) = mpsc::unbounded_channel();
        let session = sessions
            .open(Output::Reader(words), Some("pt-BR".into()))
            .await
            .unwrap();
        session.lock().await.live = Some(Live::new(Arc::new(writer)));
        (sessions, session, heard)
    }

    #[cfg(unix)]
    async fn say(sessions: &Sessions, session: &Arc<Mutex<Session>>, sound: &[f32], push: usize) {
        for chunk in sound.chunks(push) {
            let seq = session.lock().await.last_push_seq.unwrap_or(0) + 1;
            sessions.feed(session, seq, chunk.to_vec()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    #[cfg(unix)]
    async fn finals(heard: &mut mpsc::UnboundedReceiver<TranscriptEvent>) -> Vec<String> {
        let mut finals = Vec::new();
        while let Some(event) = heard.recv().await {
            match event.kind {
                TranscriptKind::Final => finals.push(event.text),
                TranscriptKind::Closed => break,
                kind => assert_eq!((kind, event.problem), (TranscriptKind::Partial, None)),
            }
        }
        finals
    }

    const SECOND: usize = TARGET_SAMPLE_RATE as usize;

    /// The service gets the speech, with a short lead and tail, whatever the
    /// size of a push; the silence around it is not sent, or paid.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_speech_goes_live_and_its_text_is_the_final_one() {
        let dir = tempfile::tempdir().unwrap();
        for push in [1600, 5000, 2 * SECOND] {
            let writer = Counts::default();
            let sent = writer.heard.clone();
            let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
            assert!(session.lock().await.live_words());
            // A knock, two sentences with a pause within the first, silence.
            let mut sound = spoken(0.1, 1.9);
            sound.extend(spoken(1.0, 0.5));
            sound.extend(spoken(1.0, 3.0));
            sound.extend(spoken(1.0, 3.0));
            say(&sessions, &session, &sound, push).await;
            sessions.close(&session, false, "stopped").await;
            let sent: Vec<usize> = sent.lock().unwrap().iter().map(|(n, _)| *n).collect();
            let written: Vec<String> = sent.iter().map(|n| format!("{n} in all")).collect();
            assert_eq!(finals(&mut heard).await, written, "pushes of {push}");
            let secs: Vec<f32> = sent.iter().map(|n| *n as f32 / SECOND as f32).collect();
            let [first, second] = secs[..] else {
                panic!("two sentences: {secs:?}");
            };
            assert!((2.9..3.1).contains(&first), "{first}");
            assert!((1.4..1.6).contains(&second), "{second}");
            assert_eq!(session.lock().await.stood_in, None);
        }
    }

    /// One that never pauses is cut in parts, and nothing goes twice.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_long_sentence_goes_in_parts_that_do_not_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Counts::default();
        let sent = writer.heard.clone();
        let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
        let mut cfg = WorkerConfig::default();
        cfg.stt.max_utterance_secs = 2.0;
        session.lock().await.stream = Ears::Volume(Box::new(Detector::new(&cfg)));
        let sound = spoken(7.0, 1.5);
        say(&sessions, &session, &sound, 1600).await;
        sessions.close(&session, false, "stopped").await;
        assert_eq!(finals(&mut heard).await.len(), 4);
        let whole: usize = sent.lock().unwrap().iter().map(|(n, _)| n).sum();
        // The whole of it, with one tail.
        let most = 7 * SECOND + live::TAIL_SAMPLES;
        assert!(
            (7 * SECOND - SECOND / 10..=most).contains(&whole),
            "{whole}"
        );
    }

    /// It takes the sound of a sentence and never says what it heard: what is
    /// said while it is waited for goes whole, paid once.
    #[cfg(unix)]
    #[tokio::test]
    async fn one_sentence_at_most_waits_for_a_service_that_never_answers() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Counts {
            hangs: true,
            ..Counts::default()
        };
        let sent = writer.heard.clone();
        let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
        for _ in 0..4 {
            say(&sessions, &session, &spoken(1.0, 1.5), 1600).await;
        }
        assert!(session.lock().await.live_words(), "it is still waited for");
        assert_eq!(sent.lock().unwrap().len(), 1);
        sessions.close(&session, false, "stopped").await;
        assert_eq!(sent.lock().unwrap().len(), 1);
        let mut written = Vec::new();
        while let Some(event) = heard.recv().await {
            match event.kind {
                TranscriptKind::Final => written.push(event.text),
                TranscriptKind::Closed => break,
                _ => {}
            }
        }
        assert_eq!(written, ["Bom dia."; 4]);
    }

    /// The next sentence, begun while the one before waits, goes live from its
    /// first word once that has its text.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_sentence_that_waited_for_its_turn_loses_none_of_its_sound() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Counts::default();
        let sent = writer.heard.clone();
        let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
        let turn = session.lock().await.live.as_ref().unwrap().turn();
        say(&sessions, &session, &spoken(1.0, 0.0), 1600).await;
        assert_eq!(sent.lock().unwrap().len(), 0);
        drop(turn);
        say(&sessions, &session, &spoken(1.0, 1.5), 1600).await;
        sessions.close(&session, false, "stopped").await;
        let sent: Vec<usize> = sent.lock().unwrap().iter().map(|(n, _)| *n).collect();
        let [whole] = sent[..] else {
            panic!("one sentence: {sent:?}");
        };
        assert!((2 * SECOND..5 * SECOND / 2).contains(&whole), "{whole}");
        assert_eq!(finals(&mut heard).await, [format!("{whole} in all")]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn live_words_that_stop_lose_nothing_and_say_so_once() {
        let dir = tempfile::tempdir().unwrap();
        // The whole sentence is written, or nobody can and the words that
        // were on the screen stand.
        for (weights, first) in [("model.bin", "Bom dia."), ("slow.bin", "")] {
            let writer = Counts {
                breaks_at: Some(SECOND),
                ..Counts::default()
            };
            let sent = writer.heard.clone();
            let (sessions, session, mut heard) = live_with(dir.path(), weights, writer).await;
            say(&sessions, &session, &spoken(2.0, 1.5), 1600).await;
            say(&sessions, &session, &spoken(1.0, 1.5), 1600).await;
            assert!(!session.lock().await.live_words());
            sessions.close(&session, false, "stopped").await;
            assert_eq!(sent.lock().unwrap().len(), 1, "asked once");

            let mut shown = String::new();
            let mut notices = Vec::new();
            let mut written = Vec::new();
            while let Some(event) = heard.recv().await {
                match (event.kind, event.problem) {
                    (TranscriptKind::Closed, _) => break,
                    (TranscriptKind::Partial, Some(problem)) => {
                        notices.push((event.text, event.segment, problem.code));
                    }
                    (TranscriptKind::Partial, None) => shown = event.text,
                    (kind, _) => written.push((kind, event.text)),
                }
            }
            let notice = (String::new(), 0, "live_words_stopped".to_string());
            assert_eq!(notices, [notice]);
            let first = if first.is_empty() { &shown } else { first };
            assert!(!shown.is_empty());
            assert_eq!(written[0], (TranscriptKind::Final, first.to_string()));
            let problem = session.lock().await.stood_in.clone().unwrap();
            assert_eq!(problem.code, "live_words_stopped");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_empty_live_text_is_a_noise_unless_the_sentence_was_short() {
        let dir = tempfile::tempdir().unwrap();
        for (secs, text) in [(1.0, "Bom dia."), (4.0, "")] {
            let writer = Counts {
                answers: Some(" "),
                ..Counts::default()
            };
            let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
            say(&sessions, &session, &spoken(secs, 1.5), 1600).await;
            sessions.close(&session, false, "stopped").await;
            assert_eq!(finals(&mut heard).await, [text], "{secs} s");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_dictation_thrown_away_gives_its_sentence_up() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Counts::default();
        let sent = writer.heard.clone();
        let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
        say(&sessions, &session, &spoken(1.0, 0.0), 1600).await;
        sessions.close(&session, true, "discarded").await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(sent.lock().unwrap()[0].1, "the service is told");
        let mut last = None;
        while let Ok(event) = heard.try_recv() {
            last = Some((event.kind, event.text));
        }
        assert_eq!(last, Some((TranscriptKind::Closed, String::new())));
    }

    /// A chunk that waits for the one before it comes in after the end, and
    /// has the silence that closes the sentence.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_dictation_thrown_away_sends_nothing_when_a_late_chunk_comes() {
        let dir = tempfile::tempdir().unwrap();
        for discard in [false, true] {
            let (sessions, recorder) = portuguese(dir.path(), "model.bin");
            let handle = sessions
                .start("app::words".into(), Some("pt-BR".into()))
                .await
                .unwrap();
            let id = handle.lock().await.id.clone();
            let (sentence, silence) = (spoken(1.0, 0.0), spoken(0.0, 1.5));
            sessions.push(&id, 1, &pcm(&sentence)).await.unwrap();
            // Number 2 never comes.
            let late = pcm(&silence);
            let late = sessions.push(&id, 3, &late);
            let stop = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                sessions.stop(&id, discard, "stopped").await.unwrap()
            };
            let (_, _) = tokio::join!(late, stop);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let events = transcripts(&recorder);
            let finals = events.iter().filter(|(kind, ..)| kind == "final").count();
            assert_eq!(finals, usize::from(!discard), "{discard}: {events:?}");
        }
    }

    /// Neither goes whole, which is how a sentence goes when its live text
    /// does not come, nor does what is said in the session that goes on.
    #[cfg(unix)]
    #[tokio::test]
    async fn what_is_taken_back_goes_neither_live_nor_whole() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Counts::default();
        let sent = writer.heard.clone();
        let (sessions, session, mut heard) = live_with(dir.path(), "model.bin", writer).await;
        let next = sessions.open_next(&session).await.unwrap();
        say(&sessions, &session, &spoken(1.0, 0.0), 1600).await;
        session.lock().await.taken_back.say();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let until_then = sent.lock().unwrap().clone();
        assert!(until_then[0].1, "the service is told");
        for session in [session, next] {
            say(&sessions, &session, &spoken(1.0, 1.5), 1600).await;
            say(&sessions, &session, &spoken(1.0, 0.0), 1600).await;
            sessions.close(&session, false, "call ended").await;
        }
        assert_eq!(*sent.lock().unwrap(), until_then);
        let mut written = Vec::new();
        while let Some(event) = heard.recv().await {
            if event.kind == TranscriptKind::Final {
                written.push(event.text);
            }
        }
        assert!(written.is_empty(), "{written:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_words_of_a_sentence_wait_for_the_text_of_the_one_before() {
        let dir = tempfile::tempdir().unwrap();
        let handle = heard_by_volume(dir.path()).await;
        let mut session = handle.lock().await;
        let first = session.stage(Segment {
            segment: 0,
            text: String::new(),
            start_secs: None,
            end_secs: None,
        });
        let late = session.so_far(0, "Why five".into()).unwrap();
        assert_eq!((late.segment, late.text.as_str()), (0, "Why five"));
        assert!(session.so_far(1, "And".into()).is_none());
        let events = session.settle(first.index, heard("Why five tries?"));
        assert_eq!(events[0].text, "Why five tries?");
        let next = session.so_far(1, "And not".into()).unwrap();
        assert_eq!((next.segment, next.seq), (1, events[0].seq + 1));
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
