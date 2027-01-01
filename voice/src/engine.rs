//! The speech-to-text engines behind every function: the local recognizers
//! (loaded once per model and endpointing configuration, shared by every
//! session) and the OpenAI-compatible transcription endpoint.
//!
//! Local recognition is two passes. A small streaming transducer decodes as
//! audio arrives and produces the live partial text plus the utterance
//! boundaries; it runs in ~1/60th of real time, so a 100 ms dictation chunk
//! costs a couple of milliseconds and is decoded inline. A large offline
//! transducer then re-decodes each finished utterance for the final text,
//! with punctuation and casing, in about a tenth of real time. The second
//! pass is optional: while its model is not here, the streaming text stands.
//!
//! No model is downloaded by being used: a missing one is refused by name and
//! size. A loaded one leaves memory after a while without use.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use sherpa_onnx::{
    OfflineModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig,
    OnlineModelConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream,
    OnlineTransducerModelConfig,
};
use tokio::sync::Mutex;

use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::config::{SttBackend, WorkerConfig};
use crate::language_choice;
use crate::memory::{self, Kept};
use crate::models::{self, ModelKind, ModelSpec, ProgressSink};
use crate::problem::{Problem, Side};
use crate::utterance::{Detector, Span, stands_out};

/// Samples fed ahead of the first real audio of every stream. A streaming
/// zipformer needs a second or so of context before its first words come out
/// right; digital silence does not count, so this is faint noise.
pub const PREROLL_SAMPLES: usize = 24_000;
const PREROLL_AMPLITUDE: f32 = 0.002;
/// The same after the last audio: a word said just before the stop is written
/// only with what follows it.
const END_SAMPLES: usize = 10_560;
/// Samples fed per decode step for whole-buffer transcription.
const FILE_CHUNK: usize = 1_600;
/// Audio kept around an utterance for the second pass, in samples: a little
/// before the first token and after the last so clipped consonants survive.
const REFINE_PAD_SAMPLES: usize = 4_000;
/// Loudest 20 ms a stretch needs for its audio to be written when the volume
/// never opened an utterance in it: a quiet microphone, not an open one.
pub(crate) const FAINT_SPEECH: f32 = 0.0015;
/// What the second pass reads at once of such a stretch, and the shortest one.
const FAINT_CHUNK: usize = TARGET_SAMPLE_RATE as usize * 30;
const FAINT_SHORTEST: usize = TARGET_SAMPLE_RATE as usize / 2;

/// One committed stretch of speech.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Segment {
    pub segment: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_secs: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_secs: Option<f32>,
}

/// A whole-buffer transcription.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct Transcript {
    pub text: String,
    pub segments: Vec<Segment>,
    pub duration_secs: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
}

/// The streaming recognizer settings that require a reload when they change.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadKey {
    pub model: String,
    pub num_threads: usize,
    pub rule1: f32,
    pub rule2: f32,
    /// Longest a sentence may be, in seconds from its first word.
    pub max_utterance: f32,
}

impl LoadKey {
    pub fn from_config(cfg: &WorkerConfig) -> Self {
        Self {
            model: cfg.stt.model.clone(),
            num_threads: cfg.stt.num_threads,
            rule1: cfg.stt.silence_without_speech_secs as f32,
            rule2: cfg.stt.silence_after_speech_secs as f32,
            max_utterance: cfg.stt.max_utterance_secs as f32,
        }
    }
}

/// The second-pass recognizer settings that require a reload when they change.
#[derive(Debug, Clone, PartialEq)]
pub struct FinalKey {
    pub model: String,
    pub num_threads: usize,
}

impl FinalKey {
    pub fn from_config(cfg: &WorkerConfig) -> Self {
        Self {
            model: cfg.stt.final_model.clone(),
            num_threads: cfg.stt.num_threads.max(4),
        }
    }
}

/// A loaded streaming recognizer plus what it was loaded with.
pub struct Loaded {
    recognizer: OnlineRecognizer,
    pub key: LoadKey,
    pub model_dir: PathBuf,
    pub load_ms: u128,
}

impl Loaded {
    /// A fresh stream, already primed with the preroll.
    pub fn open_stream(self: &Arc<Self>) -> Stream {
        Stream {
            loaded: self.clone(),
            inner: self.primed(),
            segment: 0,
            last_partial: String::new(),
            fed: 0,
            began: 0,
            quiet_since: 0,
            tail: VecDeque::with_capacity(TAIL_KEPT),
            length: Length::new(self.key.max_utterance),
        }
    }

    fn primed(&self) -> OnlineStream {
        let inner = self.recognizer.create_stream();
        inner.accept_waveform(TARGET_SAMPLE_RATE as i32, &preroll());
        inner
    }

    /// Transcribe a whole 16 kHz mono buffer with the streaming model only.
    pub fn transcribe(self: &Arc<Self>, samples: &[f32]) -> Transcript {
        let mut stream = self.open_stream();
        let mut segments = Vec::new();
        for chunk in samples.chunks(FILE_CHUNK) {
            segments.extend(stream.feed(chunk).finals);
        }
        segments.extend(stream.finish());
        Transcript {
            text: join_segments(&segments),
            segments,
            duration_secs: samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
            detected_language: None,
        }
    }
}

/// Silence after the sound the second pass reads. Without it a recording that
/// stops with the last word, as one made by holding a button does, comes back
/// with one word more or a wrong last one.
const TAIL_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 2 / 5;

fn with_tail(samples: &[f32]) -> Vec<f32> {
    let mut sound = Vec::with_capacity(samples.len() + TAIL_SAMPLES);
    sound.extend_from_slice(samples);
    sound.resize(samples.len() + TAIL_SAMPLES, 0.0);
    sound
}

/// A loaded second-pass recognizer.
pub struct FinalLoaded {
    cpu: OnceLock<Result<OfflineRecognizer, String>>,
    config: OfflineRecognizerConfig,
    #[cfg(voice_accelerator)]
    accelerator: Mutex<Option<crate::sherpa_accel::Recognizer>>,
    #[cfg(voice_accelerator)]
    accelerator_device: OnceLock<&'static str>,
    pub key: FinalKey,
    pub load_ms: u128,
}

impl FinalLoaded {
    /// Execution provider used for the final pass.
    pub fn device(&self) -> &'static str {
        #[cfg(voice_accelerator)]
        if self
            .accelerator
            .try_lock()
            .map_or(true, |accelerator| accelerator.is_some())
        {
            return self.accelerator_device.get().copied().unwrap_or("cpu");
        }
        "cpu"
    }

    fn cpu(&self) -> Result<&OfflineRecognizer, String> {
        self.cpu
            .get_or_init(|| {
                OfflineRecognizer::create(&self.config)
                    .ok_or_else(|| format!("the CPU recognizer refused model `{}`", self.key.model))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Decode one utterance, with [`TAIL_SAMPLES`] of silence after it. Empty
    /// when the model heard nothing.
    pub async fn refine(self: &Arc<Self>, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let samples = &with_tail(samples)[..];
        #[cfg(voice_accelerator)]
        {
            let mut slot = self.accelerator.lock().await;
            // If the request is cancelled, drop the child with its partial request.
            if let Some(mut accelerator) = slot.take() {
                let budget = std::time::Duration::from_secs(15)
                    + std::time::Duration::from_secs_f64(
                        samples.len() as f64 / TARGET_SAMPLE_RATE as f64,
                    );
                let result = tokio::time::timeout(budget, accelerator.decode(samples)).await;
                match result {
                    Ok(Ok(text)) => {
                        *slot = Some(accelerator);
                        return Ok(text);
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(model = %self.key.model, %error, "accelerated speech decode failed; using CPU")
                    }
                    Err(_) => {
                        tracing::warn!(model = %self.key.model, "accelerated speech decode timed out; using CPU")
                    }
                }
            }
        }
        let loaded = self.clone();
        let samples = samples.to_vec();
        tokio::task::spawn_blocking(move || Ok(decode_final(loaded.cpu()?, &samples)))
            .await
            .map_err(|e| format!("second pass task failed: {e}"))?
    }

    /// Transcribe a whole buffer without the live model: the volume cuts it
    /// into sentences, as in a dictation without live words.
    async fn transcribe(
        self: &Arc<Self>,
        cfg: &WorkerConfig,
        samples: &[f32],
    ) -> Result<Transcript, String> {
        let spans = sentences(cfg, samples);
        let mut segments = Vec::with_capacity(spans.len());
        for span in spans {
            let start = span.start.saturating_sub(REFINE_PAD_SAMPLES);
            let end = span.end.min(samples.len());
            let text = self.refine(&samples[start..end]).await?;
            if text.is_empty() {
                continue;
            }
            let (start, end) = span.secs();
            segments.push(Segment {
                segment: segments.len() as u32,
                text,
                start_secs: Some(start),
                end_secs: Some(end),
            });
        }
        Ok(Transcript {
            text: join_segments(&segments),
            segments,
            duration_secs: samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
            detected_language: None,
        })
    }
}

/// What of a whole buffer is heard: near voices, and far ones.
fn sentences(cfg: &WorkerConfig, samples: &[f32]) -> Vec<Span> {
    let mut detector = Detector::new(cfg);
    let mut spans = detector.feed(samples);
    spans.extend(detector.finish());
    if spans.is_empty() && detector.loudest() >= FAINT_SPEECH {
        in_chunks(0, samples.len()).collect()
    } else {
        with_faint(spans, samples)
    }
}

/// Too faint to tell its sentences apart, so all of it is heard.
fn in_chunks(from: usize, to: usize) -> impl Iterator<Item = Span> {
    let chunk = move |start| Span {
        start,
        end: (start + FAINT_CHUNK).min(to),
    };
    (from..to).step_by(FAINT_CHUNK).map(chunk)
}

/// The sentences the volume found, and between them what somebody far from the
/// microphone may have said.
fn with_faint(found: Vec<Span>, samples: &[f32]) -> Vec<Span> {
    let mut spans = Vec::with_capacity(found.len());
    let mut from = 0;
    let gap = |from: usize, to: usize| {
        let heard = to >= from + FAINT_SHORTEST && stands_out(&samples[from..to], FAINT_SPEECH);
        in_chunks(from, if heard { to } else { from })
    };
    for span in found {
        // What is heard with the next sentence is not heard twice.
        spans.extend(gap(from, span.start.saturating_sub(REFINE_PAD_SAMPLES)));
        from = span.end.min(samples.len());
        spans.push(span);
    }
    spans.extend(gap(from, samples.len()));
    spans
}

fn online_config(spec: &ModelSpec, dir: &Path, key: &LoadKey) -> OnlineRecognizerConfig {
    OnlineRecognizerConfig {
        model_config: OnlineModelConfig {
            transducer: OnlineTransducerModelConfig {
                encoder: Some(dir.join(spec.encoder).to_string_lossy().into_owned()),
                decoder: Some(dir.join(spec.decoder).to_string_lossy().into_owned()),
                joiner: Some(dir.join(spec.joiner).to_string_lossy().into_owned()),
            },
            tokens: Some(dir.join(spec.tokens).to_string_lossy().into_owned()),
            num_threads: key.num_threads as i32,
            provider: Some("cpu".to_string()),
            ..Default::default()
        },
        decoding_method: Some("greedy_search".to_string()),
        enable_endpoint: true,
        rule1_min_trailing_silence: key.rule1,
        rule2_min_trailing_silence: key.rule2,
        rule3_min_utterance_length: NO_LIMIT_SECS,
        ..Default::default()
    }
}

pub(crate) fn final_config(
    spec: &ModelSpec,
    dir: &Path,
    threads: usize,
    provider: &str,
) -> OfflineRecognizerConfig {
    OfflineRecognizerConfig {
        model_config: OfflineModelConfig {
            transducer: OfflineTransducerModelConfig {
                encoder: Some(dir.join(spec.encoder).to_string_lossy().into_owned()),
                decoder: Some(dir.join(spec.decoder).to_string_lossy().into_owned()),
                joiner: Some(dir.join(spec.joiner).to_string_lossy().into_owned()),
            },
            tokens: Some(dir.join(spec.tokens).to_string_lossy().into_owned()),
            num_threads: threads as i32,
            provider: Some(provider.to_string()),
            model_type: Some("nemo_transducer".to_string()),
            ..Default::default()
        },
        decoding_method: Some("greedy_search".to_string()),
        ..Default::default()
    }
}

pub(crate) fn decode_final(recognizer: &OfflineRecognizer, samples: &[f32]) -> String {
    let stream = recognizer.create_stream();
    stream.accept_waveform(TARGET_SAMPLE_RATE as i32, samples);
    recognizer.decode(&stream);
    stream
        .get_result()
        .map(|r| r.text.trim().to_string())
        .unwrap_or_default()
}

/// What one feed step produced.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Step {
    /// The in-progress text after this step, when it changed.
    pub partial: Option<String>,
    /// Segments committed by an endpoint during this step.
    pub finals: Vec<Segment>,
}

/// The recognizer's own limit on a sentence, out of reach: it counts the
/// silence before the first word too, so a sentence that came after a long
/// one was cut at that word. [`Length`] counts from the word.
const NO_LIMIT_SECS: f32 = 1.0e9;

/// How long the sentence in progress is, from its first word on.
struct Length {
    limit: usize,
    /// Samples fed when the first word was written.
    since: Option<usize>,
}

impl Length {
    fn new(limit_secs: f32) -> Self {
        Self {
            limit: (limit_secs * TARGET_SAMPLE_RATE as f32) as usize,
            since: None,
        }
    }

    /// Whether the sentence must close now, `fed` samples into the stream.
    fn reached(&mut self, fed: usize, has_words: bool) -> bool {
        if !has_words {
            self.since = None;
            return false;
        }
        fed - *self.since.get_or_insert(fed) >= self.limit
    }
}

/// The live model carries an average of all it heard, and after a minute of
/// quiet a sentence is not enough to move it: it writes a wrong one, or none.
/// So it starts afresh after this much without a word.
const STALE: usize = TARGET_SAMPLE_RATE as usize * 10;
/// What it hears again when it does: somebody may have just begun.
const TAIL_KEPT: usize = TARGET_SAMPLE_RATE as usize * 2;

/// One decoding stream over a loaded streaming recognizer.
pub struct Stream {
    loaded: Arc<Loaded>,
    inner: OnlineStream,
    segment: u32,
    last_partial: String,
    /// Samples of the person's, the preroll excluded.
    fed: usize,
    /// Where in them `inner` began.
    began: usize,
    /// Where in them the last word was.
    quiet_since: usize,
    /// The last of them, for a fresh `inner`.
    tail: VecDeque<f32>,
    length: Length,
}

impl Stream {
    /// Seconds of audio fed so far, preroll excluded.
    pub fn fed_secs(&self) -> f32 {
        self.fed as f32 / TARGET_SAMPLE_RATE as f32
    }

    pub fn segment(&self) -> u32 {
        self.segment
    }

    /// Feed 16 kHz mono samples and decode everything that became ready.
    pub fn feed(&mut self, samples: &[f32]) -> Step {
        self.inner
            .accept_waveform(TARGET_SAMPLE_RATE as i32, samples);
        self.fed += samples.len();
        let kept = &samples[samples.len().saturating_sub(TAIL_KEPT)..];
        let excess = (self.tail.len() + kept.len()).saturating_sub(TAIL_KEPT);
        self.tail.drain(..excess);
        self.tail.extend(kept);
        let step = self.decode_ready();
        if !step.finals.is_empty() || self.has_words() {
            self.quiet_since = self.fed;
        }
        if self.fed - self.quiet_since < STALE {
            return step;
        }
        self.start_afresh();
        let again = self.decode_ready();
        Step {
            partial: again.partial.or(step.partial),
            finals: again.finals,
        }
    }

    /// A model that heard nothing but the tail.
    fn start_afresh(&mut self) {
        self.inner = self.loaded.primed();
        let tail = self.tail.make_contiguous();
        self.inner.accept_waveform(TARGET_SAMPLE_RATE as i32, tail);
        self.began = self.fed - tail.len();
        self.quiet_since = self.fed;
    }

    /// Words of the sentence in progress were written.
    pub fn has_words(&self) -> bool {
        !self.last_partial.trim().is_empty()
    }

    /// Drop the sentence in progress: somebody else writes it.
    pub fn forget(&mut self) {
        self.tail.clear();
        self.start_afresh();
        self.last_partial.clear();
        self.length.since = None;
    }

    /// Flush the stream: decode the tail and commit whatever is pending.
    pub fn finish(&mut self) -> Vec<Segment> {
        self.inner
            .accept_waveform(TARGET_SAMPLE_RATE as i32, &preroll()[..END_SAMPLES]);
        self.inner.input_finished();
        let mut step = self.decode_ready();
        let (text, start, end) = self.current();
        if !text.trim().is_empty() {
            step.finals.push(self.commit(text, start, end));
        }
        step.finals
    }

    /// Decode everything that is ready and commit on an endpoint. An endpoint
    /// on an empty result is the recognizer hearing silence before any
    /// speech; resetting there would drop the model's lookahead and with it
    /// the first words of the utterance that follows, so only a non-empty
    /// result commits.
    fn decode_ready(&mut self) -> Step {
        let loaded = self.loaded.clone();
        let recognizer = &loaded.recognizer;
        while recognizer.is_ready(&self.inner) {
            recognizer.decode(&self.inner);
        }
        let mut step = Step::default();
        let (text, start, end) = self.current();
        let has_words = !text.trim().is_empty();
        let too_long = self.length.reached(self.fed, has_words);
        if has_words && (too_long || recognizer.is_endpoint(&self.inner)) {
            let seg = self.commit(text, start, end);
            recognizer.reset(&self.inner);
            step.finals.push(seg);
            step.partial = Some(String::new());
            self.last_partial.clear();
            return step;
        }
        if text != self.last_partial {
            self.last_partial = text.clone();
            step.partial = Some(text);
        }
        step
    }

    /// The current in-progress text and its token time bounds, in seconds
    /// since the first sample.
    fn current(&self) -> (String, Option<f32>, Option<f32>) {
        let Some(result) = self.loaded.recognizer.get_result(&self.inner) else {
            return (String::new(), None, None);
        };
        let text = normalize(&result.text);
        let bounds = result.timestamps.as_ref().and_then(|ts| {
            let first = *ts.first()?;
            let last = *ts.last()?;
            // Tokens count from the last sentence, that from the stream.
            let secs = |samples: usize| samples as f32 / TARGET_SAMPLE_RATE as f32;
            let sentence = result.start_time.unwrap_or_default();
            let offset = secs(self.began) + sentence - secs(PREROLL_SAMPLES);
            Some(((first + offset).max(0.0), (last + offset + 0.2).max(0.0)))
        });
        match bounds {
            Some((s, e)) => (text, Some(s), Some(e)),
            None => (text, None, None),
        }
    }

    fn commit(&mut self, text: String, start: Option<f32>, end: Option<f32>) -> Segment {
        let seg = Segment {
            segment: self.segment,
            text,
            start_secs: start,
            end_secs: end,
        };
        self.segment += 1;
        self.last_partial.clear();
        self.length.since = None;
        seg
    }
}

/// Faint deterministic noise the recognizer accepts as room tone.
pub fn preroll() -> Vec<f32> {
    let mut seed: u32 = 0x9E37_79B9;
    (0..PREROLL_SAMPLES)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            ((seed % 2001) as f32 - 1000.0) / 1000.0 * PREROLL_AMPLITUDE
        })
        .collect()
}

/// The streaming recognizer emits upper-case tokens for English models;
/// readers dictate prose, so hand back sentence case with the leading space
/// trimmed.
pub fn normalize(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let all_upper = trimmed
        .chars()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_uppercase());
    if !all_upper {
        return trimmed.to_string();
    }
    let lower = trimmed.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut first = true;
    for ch in lower.chars() {
        if first && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            first = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Join committed segments into one readable string.
pub fn join_segments(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|s| s.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where the second-pass model stands, for `voice::doctor`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FinalState {
    /// No second-pass model configured.
    Off,
    /// Named in the configuration but not on disk yet, and no download running.
    Missing,
    /// Somebody asked for it and it is on its way; streaming text stands
    /// meanwhile.
    Downloading,
    /// On disk, loads on next use.
    Installed,
    /// Loaded and refining utterances.
    Loaded,
    /// The configured id is not in the catalog.
    Unknown,
}

/// Owns the loaded recognizers and reloads them when the configuration
/// changes.
pub struct Engine {
    pub(crate) whisper: crate::whisper_cpp::Runtime,
    kept: Kept<Loaded, FinalLoaded>,
    #[cfg(voice_accelerator)]
    accelerator: Option<Arc<crate::sherpa_accel::Backend>>,
    load_lock: Mutex<()>,
    /// Models on their way, by id.
    downloading: std::sync::Mutex<HashSet<&'static str>>,
}

/// Takes a model off the list of those on their way, however that ends.
struct OnItsWay<'a>(&'a Engine, &'static str);

impl Drop for OnItsWay<'_> {
    fn drop(&mut self) {
        locked(&self.0.downloading).remove(self.1);
    }
}

/// What it guards is whole after any panic.
fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Gives the pages of a freed model back to the system: glibc keeps them for
/// the next allocation, and the point is that the computer has them.
fn give_memory_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: glibc's own function, safe from any thread.
        unsafe { malloc_trim(0) };
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            whisper: crate::whisper_cpp::Runtime::new(),
            kept: Kept::default(),
            #[cfg(voice_accelerator)]
            accelerator: None,
            load_lock: Mutex::new(()),
            downloading: std::sync::Mutex::default(),
        }
    }

    /// Use the Voice executable to isolate the optional speech accelerator.
    #[cfg(voice_accelerator)]
    pub fn with_accelerator_helper(mut self, executable: PathBuf) -> Self {
        self.accelerator = Some(Arc::new(crate::sherpa_accel::Backend::new(executable)));
        self
    }

    /// Bytes the graphics card of this computer still needs to run `spec`:
    /// a program, and weights of its own for some cards.
    pub(crate) async fn accelerator_bytes(&self, spec: &ModelSpec, dir: &Path) -> Option<u64> {
        #[cfg(voice_accelerator)]
        if spec.kind == ModelKind::OfflineNemoTransducer
            && let Some(accelerator) = &self.accelerator
        {
            return accelerator.missing_bytes(spec, dir).await;
        }
        #[cfg(not(voice_accelerator))]
        let _ = (spec, dir);
        None
    }

    /// Install `spec` and what makes it fast here, all in the size a person
    /// said yes to. Without the second part it works on the processor.
    pub(crate) async fn install(
        &self,
        spec: &'static ModelSpec,
        models_dir: &Path,
        progress: &ProgressSink,
    ) -> Result<u64, String> {
        locked(&self.downloading).insert(spec.id);
        let _on_its_way = OnItsWay(self, spec.id);
        let bytes = models::download(spec, models_dir, Some(progress.clone())).await?;
        #[cfg(voice_accelerator)]
        if spec.kind == ModelKind::OfflineNemoTransducer
            && let Some(accelerator) = &self.accelerator
        {
            let dir = spec.dir(models_dir);
            let missing = accelerator.missing_bytes(spec, &dir).await.is_some();
            match accelerator.prepare(spec, &dir, progress).await {
                // The next use loads it again, on the graphics card.
                Ok(()) if missing => self.kept.drop_last().await,
                Ok(()) => {}
                Err(error) => {
                    tracing::warn!(model = spec.id, %error, "the speech accelerator did not come; the model runs on the processor");
                }
            }
        }
        Ok(bytes)
    }

    /// The refusal of a missing model, with the whole size of its download.
    pub(crate) async fn with_whole_size(&self, mut problem: Problem, models_dir: &Path) -> Problem {
        let spec = problem.model.as_ref().and_then(|m| models::find(&m.id));
        if let Some(spec) = spec
            && let Some(extra) = self.accelerator_bytes(spec, &spec.dir(models_dir)).await
        {
            let whole = spec.size_bytes() + extra;
            problem.size_bytes = Some(whole);
            let alone = memory::said(spec.size_bytes());
            problem.message = problem.message.replace(&alone, &memory::said(whole));
        }
        problem
    }

    /// Who listens and who writes now, or what is missing for it.
    pub async fn plan(
        &self,
        cfg: &WorkerConfig,
        language: Option<&str>,
    ) -> Result<language_choice::Plan, String> {
        match language_choice::plan(cfg, language) {
            Ok(plan) => Ok(plan),
            Err(problem) => Err(self
                .with_whole_size(problem, &cfg.models_path())
                .await
                .into()),
        }
    }

    /// Ids of the models in memory; a Whisper file of the person's own by its
    /// file name.
    pub async fn in_memory(&self) -> Vec<String> {
        let live = self.kept.look_live(|live| live.key.model.clone()).await;
        let last = self.kept.look_last(|last| last.key.model.clone()).await;
        [live, last, self.whisper.in_memory()]
            .into_iter()
            .flatten()
            .collect()
    }

    /// Let the models nobody used for `after` leave memory, the accelerator's
    /// helper too. A dictation that is open holds its own.
    pub async fn unload_idle(&self, after: Duration) -> Vec<String> {
        let (live, last) = self.kept.take_idle(after).await;
        let names = [
            live.as_ref().map(|live| live.key.model.clone()),
            last.as_ref().map(|last| last.key.model.clone()),
        ];
        let mut left: Vec<String> = names.into_iter().flatten().collect();
        if !left.is_empty() {
            // Freeing hundreds of megabytes takes a moment.
            let _ = tokio::task::spawn_blocking(move || drop((live, last))).await;
        }
        left.extend(self.whisper.unload_idle(after).await);
        if !left.is_empty() {
            let _ = tokio::task::spawn_blocking(give_memory_back).await;
            tracing::info!(models = ?left, "speech models left memory after a while without use");
        }
        left
    }

    /// Free the models as their time comes, whatever the setting is by then.
    pub fn spawn_unload(
        self: &Arc<Self>,
        cfg: crate::configuration::ConfigCell,
    ) -> tokio::task::JoinHandle<()> {
        let engine = self.clone();
        tokio::spawn(memory::watch(cfg, move |after| {
            let engine = engine.clone();
            async move {
                engine.unload_idle(after).await;
            }
        }))
    }

    /// The streaming recognizer to work with, if it is loaded for exactly this
    /// configuration.
    async fn loaded_for(&self, cfg: &WorkerConfig) -> Option<Arc<Loaded>> {
        let key = LoadKey::from_config(cfg);
        self.kept.use_live(|live| live.key == key).await
    }

    /// The second-pass recognizer to work with, if it is loaded for exactly
    /// this configuration.
    async fn final_loaded_for(&self, cfg: &WorkerConfig) -> Option<Arc<FinalLoaded>> {
        if cfg.stt.final_model.trim().is_empty() {
            return None;
        }
        let key = FinalKey::from_config(cfg);
        self.kept.use_last(|last| last.key == key).await
    }

    /// Milliseconds the live model of this configuration took to load, when it
    /// is in memory. A look: it does not keep the model there.
    pub async fn look(&self, cfg: &WorkerConfig) -> Option<u64> {
        let key = LoadKey::from_config(cfg);
        let look = |live: &Loaded| (live.key == key).then_some(live.load_ms as u64);
        self.kept.look_live(look).await.flatten()
    }

    /// The same for the second pass, with where it runs.
    pub async fn look_final(&self, cfg: &WorkerConfig) -> Option<(u64, &'static str)> {
        let key = FinalKey::from_config(cfg);
        let look =
            |last: &FinalLoaded| (last.key == key).then(|| (last.load_ms as u64, last.device()));
        self.kept.look_last(look).await.flatten()
    }

    /// The settings of the live model in memory, whatever they are now.
    pub async fn live_key(&self) -> Option<LoadKey> {
        self.kept.look_live(|live| live.key.clone()).await
    }

    /// Drop the loaded recognizers so the next call reloads them.
    pub async fn invalidate(&self) {
        self.kept.drop_both().await;
    }

    /// Remove, now and every half hour, what a worker that was stopped in the
    /// middle of a download left in the folders of the models.
    pub fn spawn_sweep(
        self: &Arc<Self>,
        cfg: crate::configuration::ConfigCell,
    ) -> tokio::task::JoinHandle<()> {
        const AGAIN: Duration = Duration::from_secs(30 * 60);
        let engine = self.clone();
        tokio::spawn(async move {
            loop {
                let models_dir = cfg.read().await.models_path();
                #[cfg_attr(not(voice_accelerator), allow(unused_mut))]
                let mut dirs: Vec<PathBuf> = models::catalog()
                    .iter()
                    .map(|spec| spec.dir(&models_dir))
                    .collect();
                #[cfg(voice_accelerator)]
                dirs.extend(engine.accelerator.as_ref().map(|it| it.cache().to_owned()));
                let sweep = move || {
                    dirs.iter()
                        .map(|dir| models::sweep(dir, models::OVER))
                        .sum()
                };
                let bytes: u64 = tokio::task::spawn_blocking(sweep).await.unwrap_or_default();
                if bytes > 0 {
                    tracing::info!(bytes, "removed what a stopped download had left");
                }
                tokio::time::sleep(AGAIN).await;
            }
        })
    }

    /// Where the second-pass model stands right now.
    pub async fn final_state(&self, cfg: &WorkerConfig) -> FinalState {
        if cfg.stt.final_model.trim().is_empty() {
            return FinalState::Off;
        }
        let Some(spec) = models::find(&cfg.stt.final_model) else {
            return FinalState::Unknown;
        };
        if self.look_final(cfg).await.is_some() {
            return FinalState::Loaded;
        }
        if spec.is_installed(&cfg.models_path()) {
            return FinalState::Installed;
        }
        if locked(&self.downloading).contains(spec.id) {
            FinalState::Downloading
        } else {
            FinalState::Missing
        }
    }

    /// Load the configured streaming model; a missing one is refused, never
    /// downloaded. Concurrent callers wait for one load rather than each
    /// starting their own.
    pub async fn ensure_loaded(&self, cfg: &WorkerConfig) -> Result<Arc<Loaded>, String> {
        if let Some(loaded) = self.loaded_for(cfg).await {
            return Ok(loaded);
        }
        let _guard = self.load_lock.lock().await;
        if let Some(loaded) = self.loaded_for(cfg).await {
            return Ok(loaded);
        }
        let spec = models::find(&cfg.stt.model).ok_or_else(|| {
            format!(
                "unknown local model `{}`; voice::models::list names the choices",
                cfg.stt.model
            )
        })?;
        if spec.kind != ModelKind::StreamingTransducer {
            return Err(format!(
                "`{}` is a second-pass model; stt.model needs a streaming one",
                spec.id
            ));
        }
        let models_dir = cfg.models_path();
        if !spec.is_installed(&models_dir) {
            return Err(language_choice::missing("en", spec).into());
        }
        let key = LoadKey::from_config(cfg);
        let model_dir = spec.dir(&models_dir);
        let load_key = key.clone();
        let load_dir = model_dir.clone();
        let (recognizer, load_ms) = tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let config = online_config(spec, &load_dir, &load_key);
            let recognizer = OnlineRecognizer::create(&config).ok_or_else(|| {
                format!("the recognizer refused the model in {}", load_dir.display())
            })?;
            Ok::<_, String>((recognizer, started.elapsed().as_millis()))
        })
        .await
        .map_err(|e| format!("model load task failed: {e}"))??;
        tracing::info!(model = spec.id, load_ms, "speech model loaded");
        let loaded = Arc::new(Loaded {
            recognizer,
            key,
            model_dir,
            load_ms,
        });
        self.kept.put_live(loaded.clone()).await;
        Ok(loaded)
    }

    /// The second-pass recognizer: loaded already, or on disk and loaded now.
    /// `None` without one, configured or on disk.
    pub async fn ensure_final_loaded(
        &self,
        cfg: &WorkerConfig,
    ) -> Result<Option<Arc<FinalLoaded>>, String> {
        if cfg.stt.final_model.trim().is_empty() {
            return Ok(None);
        }
        if let Some(loaded) = self.final_loaded_for(cfg).await {
            return Ok(Some(loaded));
        }
        let spec = models::find(&cfg.stt.final_model).ok_or_else(|| {
            format!(
                "unknown second-pass model `{}`; voice::models::list names the choices",
                cfg.stt.final_model
            )
        })?;
        if spec.kind != ModelKind::OfflineNemoTransducer {
            return Err(format!(
                "`{}` is a streaming model; stt.final_model needs a second-pass one",
                spec.id
            ));
        }
        let models_dir = cfg.models_path();
        if !spec.is_installed(&models_dir) {
            return Ok(None);
        }
        let _guard = self.load_lock.lock().await;
        if let Some(loaded) = self.final_loaded_for(cfg).await {
            return Ok(Some(loaded));
        }
        let key = FinalKey::from_config(cfg);
        let load_dir = spec.dir(&models_dir);
        let started = Instant::now();
        #[cfg(voice_accelerator)]
        let accelerator = if let Some(accelerator) = &self.accelerator {
            match accelerator.start(spec, &load_dir, key.num_threads).await {
                Ok(accelerator) => accelerator,
                Err(error) => {
                    tracing::warn!(model = spec.id, %error, "accelerated speech model could not load; using CPU");
                    None
                }
            }
        } else {
            None
        };
        let mut loaded = FinalLoaded {
            config: final_config(spec, &load_dir, key.num_threads, "cpu"),
            cpu: OnceLock::new(),
            #[cfg(voice_accelerator)]
            accelerator_device: accelerator
                .as_ref()
                .map(|worker| OnceLock::from(worker.device))
                .unwrap_or_default(),
            #[cfg(voice_accelerator)]
            accelerator: Mutex::new(accelerator),
            key,
            load_ms: 0,
        };
        if loaded.device() == "cpu" {
            loaded = tokio::task::spawn_blocking(move || {
                loaded.cpu()?;
                Ok::<_, String>(loaded)
            })
            .await
            .map_err(|e| format!("model load task failed: {e}"))??;
        }
        loaded.load_ms = started.elapsed().as_millis();
        tracing::info!(
            model = spec.id,
            device = loaded.device(),
            load_ms = loaded.load_ms,
            "second-pass speech model loaded"
        );
        let loaded = Arc::new(loaded);
        self.kept.put_last(loaded.clone()).await;
        Ok(Some(loaded))
    }

    /// Load what a dictation in `language` works with, ahead of it: with a
    /// service that is at most the model for the live words. Like a dictation it
    /// downloads nothing.
    pub async fn prepare(&self, cfg: &WorkerConfig, language: Option<&str>) -> Result<(), String> {
        if cfg.stt.backend == SttBackend::Off {
            return Err(Problem::off(Side::Listening).into());
        }
        let language_choice::Plan { live, cfg } = self.plan(cfg, language).await?;
        if live {
            self.ensure_loaded(&cfg).await?;
        }
        match cfg.stt.backend {
            SttBackend::Local => self.ensure_final_loaded(&cfg).await.map(drop),
            SttBackend::WhisperCpp => self.whisper.prepare(&cfg).await,
            SttBackend::Off | SttBackend::Router | SttBackend::Openai => Ok(()),
        }
    }

    /// Transcribe a whole buffer on the configured backend: with the second
    /// pass when its model is present, else with the live one.
    /// `language` as the caller sent it: with a local model it is a tag, and
    /// picks the model as a dictation does.
    pub async fn transcribe(
        &self,
        cfg: &WorkerConfig,
        samples: Vec<f32>,
        language: Option<&str>,
    ) -> Result<(Transcript, &'static str, String), String> {
        let plan;
        let (cfg, live) = if cfg.stt.backend == SttBackend::Local {
            let tag = language_choice::tag(language)?;
            plan = self.plan(cfg, tag.as_deref()).await?;
            (&plan.cfg, plan.live)
        } else {
            (cfg, false)
        };
        match cfg.stt.backend {
            SttBackend::Off => Err(Problem::off(Side::Listening).into()),
            SttBackend::Router => Err(
                "the router engine is served by voice::transcribe, not the local engine"
                    .to_string(),
            ),
            SttBackend::WhisperCpp => {
                let transcript = self.whisper.transcribe(cfg, samples, language).await?;
                Ok((transcript, "whisper_cpp", cfg.stt.whisper_cpp.model.clone()))
            }
            SttBackend::Local => {
                // The volume cuts it, as in a dictation without live words: a
                // stretch around the live model's own cuts holds words of the
                // sentence before.
                if let Some(refiner) = self.ensure_final_loaded(cfg).await? {
                    let transcript = refiner.transcribe(cfg, &samples).await?;
                    return Ok((transcript, "local", refiner.key.model.clone()));
                }
                if !live {
                    return Err("the speech model is no longer on disk".into());
                }
                let loaded = self.ensure_loaded(cfg).await?;
                let model = loaded.key.model.clone();
                let transcript = tokio::task::spawn_blocking(move || loaded.transcribe(&samples))
                    .await
                    .map_err(|e| format!("transcription task failed: {e}"))?;
                Ok((transcript, "local", model))
            }
            SttBackend::Openai => {
                let transcript = remote_transcribe(cfg, &samples, language).await?;
                Ok((transcript, "openai", cfg.stt.openai.model.clone()))
            }
        }
    }
}

/// `POST {base_url}/audio/transcriptions`, multipart, `verbose_json` when the
/// server offers it and plain `json` otherwise.
pub async fn remote_transcribe(
    cfg: &WorkerConfig,
    samples: &[f32],
    language: Option<&str>,
) -> Result<Transcript, String> {
    let wav = audio::encode_wav(samples, TARGET_SAMPLE_RATE)?;
    let duration_secs = samples.len() as f32 / TARGET_SAMPLE_RATE as f32;
    let remote = &cfg.stt.openai;
    let url = format!(
        "{}/audio/transcriptions",
        remote.base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .user_agent(concat!("iii-voice/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let mut form = reqwest::multipart::Form::new()
        .part(
            "file",
            reqwest::multipart::Part::bytes(wav)
                .file_name("audio.wav")
                .mime_str("audio/wav")
                .map_err(|e| format!("multipart: {e}"))?,
        )
        .text("model", remote.model.clone())
        .text("response_format", "verbose_json");
    let language = language
        .map(str::to_string)
        .filter(|l| !l.trim().is_empty())
        .or_else(|| (!remote.language.trim().is_empty()).then(|| remote.language.clone()));
    if let Some(language) = language {
        form = form.text("language", language);
    }
    let mut request = client.post(&url).multipart(form);
    let api_key = remote.api_key.trim();
    if !api_key.is_empty() {
        crate::config::check_bearer_transport(&remote.base_url, api_key)?;
        request = request.bearer_auth(api_key);
    }
    let server = crate::address::Server::of(cfg, Side::Listening);
    let offline = |e: reqwest::Error| crate::address::unreachable(&server, &e);
    let response = request.send().await.map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if !status.is_success() {
        let settings = format!(
            "stt.openai.base_url and stt.openai.model (`{}`)",
            remote.model
        );
        let detail = crate::refusal::service_error(&url, status, body.as_bytes(), "", &settings);
        return Err(crate::address::refused(&server, status, body.as_bytes(), &detail).into());
    }
    parse_remote_transcript(&body, duration_secs)
}

fn parse_remote_transcript(body: &str, duration_secs: f32) -> Result<Transcript, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("transcription endpoint returned non-JSON: {e}"))?;
    let text = value
        .get("text")
        .and_then(|t| t.as_str())
        .map(|t| t.trim().to_string())
        .ok_or_else(|| "transcription endpoint returned no `text`".to_string())?;
    let mut segments = Vec::new();
    if let Some(items) = value.get("segments").and_then(|s| s.as_array()) {
        for (i, item) in items.iter().enumerate() {
            let seg_text = item
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or_default()
                .trim()
                .to_string();
            if seg_text.is_empty() {
                continue;
            }
            segments.push(Segment {
                segment: i as u32,
                text: seg_text,
                start_secs: item.get("start").and_then(|v| v.as_f64()).map(|v| v as f32),
                end_secs: item.get("end").and_then(|v| v.as_f64()).map(|v| v as f32),
            });
        }
    }
    if segments.is_empty() && !text.is_empty() {
        segments.push(Segment {
            segment: 0,
            text: text.clone(),
            start_secs: Some(0.0),
            end_secs: Some(duration_secs),
        });
    }
    Ok(Transcript {
        text,
        segments,
        duration_secs,
        detected_language: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_voice_between_two_near_ones_is_heard_and_nothing_twice() {
        use crate::session::tests::spoken;
        let far = |secs: f32| spoken(secs, 1.3).into_iter().map(|s| s * 0.03);
        let secs = |found: &[Span]| {
            let secs = found.iter().map(|span| span.secs());
            secs.map(|(from, to)| (from.round(), to.round()))
                .collect::<Vec<_>>()
        };
        let heard = |samples: &[f32]| {
            let mut detector = Detector::new(&WorkerConfig::default());
            let mut found = detector.feed(samples);
            found.extend(detector.finish());
            let all = sentences(&WorkerConfig::default(), samples);
            (secs(&found), secs(&all), all)
        };

        let quiet = spoken(0.0, 1.0);
        let mut samples = [quiet, spoken(2.0, 1.3)].concat();
        samples.extend(far(3.0));
        samples.extend(spoken(2.0, 1.3));
        samples.extend(far(3.0));
        let (found, all, spans) = heard(&samples);
        assert_eq!(found, [(1.0, 4.0), (9.0, 11.0)]);
        assert_eq!(all, [(1.0, 4.0), (4.0, 8.0), (9.0, 11.0), (11.0, 16.0)]);
        // The second near one is heard from a little before it on.
        assert!(spans[1].end <= spans[2].start - REFINE_PAD_SAMPLES);

        // Nobody far away: only the sentences, also with a fan on.
        let mut near = [spoken(2.0, 3.0), spoken(2.0, 3.0)].concat();
        for _ in 0..2 {
            let (found, all, _) = heard(&near);
            assert_eq!((found.len(), &all), (2, &found));
            for (at, sample) in near.iter_mut().enumerate() {
                *sample += if at % 2 == 0 { 0.004 } else { -0.004 };
            }
        }
        // Nobody near: all of it, in pieces.
        let all = sentences(&WorkerConfig::default(), &far(68.7).collect::<Vec<_>>());
        assert_eq!(secs(&all), [(0.0, 30.0), (30.0, 60.0), (60.0, 70.0)]);
    }

    #[tokio::test]
    async fn getting_ready_downloads_nothing_and_needs_nothing_for_a_service() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = WorkerConfig {
            models_dir: dir.path().to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let engine = Engine::new();
        let missing = engine.prepare(&cfg, None).await.unwrap_err();
        assert!(missing.contains("model"), "{missing}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        for service in [SttBackend::Router, SttBackend::Openai] {
            cfg.stt.backend = service;
            assert_eq!(engine.prepare(&cfg, None).await, Ok(()));
        }
        cfg.stt.backend = SttBackend::Off;
        let off = engine.prepare(&cfg, None).await.unwrap_err();
        assert!(off.contains("listening_off"), "{off}");
        assert!(engine.in_memory().await.is_empty());
    }

    /// The page asks every few seconds, and a model may leave all the same.
    #[tokio::test(start_paused = true)]
    async fn asking_what_is_in_memory_is_no_use_of_it() {
        let engine = Engine::new();
        let cfg = WorkerConfig::default();
        let minute = Duration::from_secs(60);
        tokio::time::sleep(minute).await;
        engine.look(&cfg).await;
        engine.look_final(&cfg).await;
        engine.final_state(&cfg).await;
        engine.live_key().await;
        assert!(engine.kept.is_idle(minute));
        engine.loaded_for(&cfg).await;
        assert!(!engine.kept.is_idle(minute));
    }

    #[test]
    fn normalize_gives_sentence_case_to_shouting_models() {
        assert_eq!(normalize(" THE QUICK BROWN FOX"), "The quick brown fox");
        assert_eq!(normalize("Already fine"), "Already fine");
        assert_eq!(normalize("   "), "");
    }

    /// A service that says the words it heard as it refuses them.
    #[tokio::test]
    async fn the_words_a_service_heard_are_not_in_its_error() {
        use serde_json::json;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const WORDS: &str = "Zanzibar marmalade";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.openai.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        cfg.stt.openai.model = "whisper-1".into();
        let bodies = [
            json!({ "error": { "message": format!("not allowed: {WORDS}"), "code": "Zanzibar",
                    "type": "content_policy", "param": "file" } }),
            json!({ "detail": WORDS }),
        ];
        let answers = bodies.map(|body| body.to_string());
        tokio::spawn(async move {
            for body in answers {
                let (mut tcp, _) = listener.accept().await.unwrap();
                let mut asked = Vec::new();
                // The last field of the form is the shape of the answer.
                while !String::from_utf8_lossy(&asked).contains("verbose_json") {
                    let mut part = [0; 4096];
                    let read = tcp.read(&mut part).await.unwrap();
                    asked.extend_from_slice(&part[..read]);
                }
                let head = "HTTP/1.1 400 Bad Request\r\nconnection: close\r\ncontent-length:";
                let answer = format!("{head} {}\r\n\r\n{body}", body.len());
                tcp.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        for says in [
            "400 Bad Request (content_policy, file);",
            "; check stt.openai.base_url and stt.openai.model (`whisper-1`)",
        ] {
            let error = remote_transcribe(&cfg, &[0.1; 1_600], None).await;
            let error = error.expect_err("it was refused");
            assert!(error.contains(says), "{error}");
            assert!(!error.contains("Zanzibar"), "{error}");
        }
    }

    #[test]
    fn join_skips_empty_segments() {
        let segs = vec![
            Segment {
                segment: 0,
                text: "Hello".into(),
                start_secs: None,
                end_secs: None,
            },
            Segment {
                segment: 1,
                text: "  ".into(),
                start_secs: None,
                end_secs: None,
            },
            Segment {
                segment: 2,
                text: "world".into(),
                start_secs: None,
                end_secs: None,
            },
        ];
        assert_eq!(join_segments(&segs), "Hello world");
    }

    #[test]
    fn the_second_pass_reads_a_silence_after_the_last_word() {
        let sound = with_tail(&[0.5, -0.5]);
        assert_eq!(sound.len(), 2 + TAIL_SAMPLES);
        assert_eq!(sound[..2], [0.5, -0.5]);
        assert!(sound[2..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn the_limit_of_a_sentence_counts_from_its_first_word() {
        let at = |secs: f32| (secs * TARGET_SAMPLE_RATE as f32) as usize;
        let mut length = Length::new(20.0);
        // The agent spoke for half a minute.
        assert!(!length.reached(at(30.0), false));
        assert!(!length.reached(at(30.1), true), "cut at its first word");
        assert!(!length.reached(at(50.0), true));
        assert!(length.reached(at(50.2), true), "somebody never pauses");
        // The next one, after another silence.
        assert!(!length.reached(at(80.0), false));
        assert!(!length.reached(at(80.1), true));
    }

    #[test]
    fn the_recognizer_leaves_the_limit_to_length() {
        let cfg = WorkerConfig::default();
        let spec = models::find(&cfg.stt.model).unwrap();
        let config = online_config(spec, Path::new("/models"), &LoadKey::from_config(&cfg));
        // Its own rule counts the silence before a sentence too, and would cut
        // the first word after a silence this long. Days are no such silence.
        assert!(config.rule3_min_utterance_length >= 100.0 * 3_600.0);
        assert!(config.enable_endpoint);
        assert_eq!(
            config.rule2_min_trailing_silence,
            cfg.stt.silence_after_speech_secs as f32
        );
    }

    #[test]
    fn preroll_is_quiet_deterministic_noise() {
        let a = preroll();
        let b = preroll();
        assert_eq!(a, b);
        assert_eq!(a.len(), PREROLL_SAMPLES);
        assert!(a.iter().all(|s| s.abs() <= PREROLL_AMPLITUDE));
        assert!(a.iter().any(|s| *s != 0.0));
    }

    #[test]
    fn remote_verbose_json_keeps_segments() {
        let body = r#"{"text":" Hello there.","segments":[{"start":0.0,"end":1.2,"text":" Hello"},{"start":1.2,"end":2.0,"text":" there."}]}"#;
        let t = parse_remote_transcript(body, 2.0).unwrap();
        assert_eq!(t.text, "Hello there.");
        assert_eq!(t.segments.len(), 2);
        assert_eq!(t.segments[1].start_secs, Some(1.2));
    }

    #[test]
    fn remote_plain_json_becomes_one_segment() {
        let t = parse_remote_transcript(r#"{"text":"Just text"}"#, 3.5).unwrap();
        assert_eq!(t.segments.len(), 1);
        assert_eq!(t.segments[0].end_secs, Some(3.5));
        assert!(parse_remote_transcript(r#"{"nope":1}"#, 1.0).is_err());
    }

    #[test]
    fn load_keys_track_the_reloadable_fields() {
        let mut cfg = WorkerConfig::default();
        let a = LoadKey::from_config(&cfg);
        let f = FinalKey::from_config(&cfg);
        cfg.stt.silence_after_speech_secs = 1.5;
        assert_ne!(a, LoadKey::from_config(&cfg));
        assert_eq!(f, FinalKey::from_config(&cfg));
        cfg.stt.final_model = String::new();
        assert_ne!(f, FinalKey::from_config(&cfg));
    }

    #[tokio::test]
    async fn final_state_reports_off_and_unknown() {
        let engine = Engine::new();
        let mut cfg = WorkerConfig::default();
        cfg.stt.final_model = String::new();
        assert_eq!(engine.final_state(&cfg).await, FinalState::Off);
        cfg.stt.final_model = "nope".into();
        assert_eq!(engine.final_state(&cfg).await, FinalState::Unknown);
        assert!(engine.ensure_final_loaded(&cfg).await.is_err());
    }

    #[cfg(voice_accelerator)]
    #[tokio::test]
    async fn failed_accelerated_decode_switches_the_cached_recognizer_to_cpu() {
        let loaded = Arc::new(FinalLoaded {
            config: OfflineRecognizerConfig::default(),
            cpu: OnceLock::from(Err("CPU used for retry".into())),
            accelerator: Mutex::new(Some(crate::sherpa_accel::Recognizer::failed_child())),
            accelerator_device: OnceLock::from("accelerated"),
            key: FinalKey::from_config(&WorkerConfig::default()),
            load_ms: 0,
        });
        assert_eq!(loaded.device(), "accelerated");
        assert_eq!(
            loaded.refine(&[0.1]).await.unwrap_err(),
            "CPU used for retry"
        );
        assert_eq!(loaded.device(), "cpu");
    }
}
