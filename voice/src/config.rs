//! Operator-facing runtime configuration.
//!
//! The authoritative value comes from the `configuration` worker at boot
//! (see [`crate::configuration`]); a `--config` YAML file, when passed, only
//! SEEDS the initial registration. Every field has a serde default so an empty
//! object yields a fully-populated config.
//!
//! Speech-to-text runs locally by default, with models a person downloaded
//! into `models_dir`: nothing here downloads one by itself, and nothing leaves
//! the machine. `stt.backend` can also run embedded whisper.cpp, use an
//! OpenAI-compatible audio endpoint, or route through llm-router.
//! Read-aloud generates audio through the host command, local neural Piper,
//! an OpenAI-compatible endpoint, or llm-router, and returns it to the caller.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::problem::Side;

/// The longest a model may wait unused, in minutes.
pub const MAX_UNLOAD_MINUTES: u64 = 1_440;

/// Root config shape. Unknown keys are rejected so a typo'd field fails loudly
/// instead of silently running the default.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Where downloaded speech models live. Relative paths resolve against the
    /// Compose project directory (or the process directory when standalone).
    #[serde(default = "default_models_dir")]
    pub models_dir: String,

    /// Whether the Voice setup has applied the selected models.
    #[serde(default)]
    pub setup_completed: bool,

    /// Speech-to-text settings: the local model and its endpointing, or an
    /// OpenAI-compatible transcription endpoint.
    #[serde(default)]
    pub stt: SttConfig,

    /// Read-aloud settings.
    #[serde(default)]
    pub tts: TtsConfig,

    /// Playback guards are local to this process. Never store this counter.
    #[serde(skip)]
    #[schemars(skip)]
    pub tts_revision: u64,

    /// Largest inline audio payload accepted by `voice::transcribe`, in bytes
    /// (decoded). Larger files must be passed by path.
    #[serde(default = "default_max_audio_bytes")]
    pub max_audio_bytes: usize,

    /// Most dictation sessions kept open at once across every caller.
    #[serde(default = "default_max_sessions")]
    pub max_sessions: usize,

    /// Seconds a dictation session may sit without audio before the worker
    /// closes it and emits its final transcript.
    #[serde(default = "default_session_idle_secs")]
    pub session_idle_secs: u64,

    /// Only a seed for the separate speech entry. Once that entry exists,
    /// this field is ignored.
    // The schema accepts anything here, or the engine would refuse the whole
    // deployment entry over a leftover record nobody reads. The running worker
    // keeps its live speech snapshot in this field.
    #[serde(default)]
    #[schemars(with = "Value")]
    pub speech: crate::speech_settings::SpeechSettings,
    /// Minutes without use after which the speech models leave memory; they
    /// load again on the next use. 0 keeps them.
    #[serde(default = "default_unload_after_minutes")]
    pub unload_after_minutes: u64,

    /// What Voice's own screens put on this engine, and so may take out again.
    #[serde(default, skip_serializing_if = "Added::is_empty")]
    pub added: Added,

    /// Real-time talks in a side chat that consults another program's
    /// conversation (`voice::talk::*`).
    // A worker of before refuses the key: it is only there once changed.
    #[serde(default, skip_serializing_if = "TalkConfig::is_default")]
    pub talk: TalkConfig,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct TalkConfig {
    /// Who talks: a provider of `router::talk::options`. Nobody takes its
    /// place when it cannot.
    pub provider: String,
    /// One of its models. Empty: its own choice.
    pub model: String,
    /// One of its voices. Empty: one of the person's language.
    pub voice: String,
    /// Seconds with nobody speaking and nothing looked up after which a talk
    /// closes: the service charges for silence too.
    pub pause_after_secs: u64,
    /// Minutes after which a talk closes, unless the person asks for more.
    pub limit_minutes: u64,
}

impl Default for TalkConfig {
    fn default() -> Self {
        Self {
            provider: crate::talk::trouble::PROVIDER.into(),
            model: String::new(),
            voice: String::new(),
            pause_after_secs: 60,
            limit_minutes: 30,
        }
    }
}

impl TalkConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn validate(&self) -> Result<(), String> {
        if self.provider.trim().is_empty() {
            return Err("talk.provider must not be empty".into());
        }
        if !(10..=600).contains(&self.pause_after_secs) {
            return Err("talk.pause_after_secs must be from 10 to 600".into());
        }
        if !(1..=55).contains(&self.limit_minutes) {
            return Err("talk.limit_minutes must be from 1 to 55".into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Added {
    /// Worker names.
    #[serde(default)]
    pub workers: Vec<String>,
    /// Names of secrets, never a key.
    #[serde(default)]
    pub keys: Vec<String>,
}

impl Added {
    fn is_empty(&self) -> bool {
        self.workers.is_empty() && self.keys.is_empty()
    }
}

/// Which speech-to-text engine answers.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SttBackend {
    /// The bundled streaming recognizer with a model from `models_dir`.
    Local,
    /// Embedded whisper.cpp and a local GGML model, with an optional external command.
    WhisperCpp,
    /// An OpenAI-compatible `/v1/audio/transcriptions` endpoint.
    Openai,
    /// llm-router's `router::transcribe`: any speech provider registered
    /// with the router (ElevenLabs, OpenAI, a self-hosted server).
    Router,
    /// Nothing listens.
    Off,
}

impl SttBackend {
    /// Whether the sound goes to a service or to another server.
    pub fn is_elsewhere(self) -> bool {
        match self {
            Self::Openai | Self::Router => true,
            Self::Local | Self::WhisperCpp | Self::Off => false,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SttConfig {
    /// `local` (default), `whisper_cpp`, `openai`, `router`, or `off`.
    #[serde(default = "default_stt_backend")]
    pub backend: SttBackend,

    /// Somebody chose this engine. Without it, the default engine with none of
    /// its models is a worker nobody has set up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,

    /// Show words as they are said, in the languages of the local streaming
    /// model, whatever the engine. Only with that model installed: without it
    /// each sentence comes when it ends.
    #[serde(default = "default_live_words")]
    pub live_words: bool,

    /// Who shows them: empty for the local streaming model, or
    /// `service:<provider>` for the service of `router`, which charges for
    /// the sound it hears while you speak.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub live_words_from: String,

    /// Local streaming model id from `voice::models::list`, the one that
    /// produces live partial text.
    #[serde(default = "default_model")]
    pub model: String,

    /// Second-pass model id that re-decodes each finished utterance for the
    /// final text (punctuation, casing, far better accuracy than the
    /// streaming model). While it is not installed the streaming text stands.
    /// Empty disables the second pass.
    #[serde(default = "default_final_model")]
    pub final_model: String,

    /// Decoder threads for the local model.
    #[serde(default = "default_num_threads")]
    pub num_threads: usize,

    /// Trailing silence, in seconds, that ends an utterance once speech has
    /// been heard. Lower commits dictated text sooner; higher tolerates pauses.
    #[serde(default = "default_silence_after_speech_secs")]
    pub silence_after_speech_secs: f64,

    /// Trailing silence, in seconds, that ends a segment when nothing has been
    /// recognized yet. Keep this well above the model's lookahead so the
    /// first words of an utterance are never cut.
    #[serde(default = "default_silence_without_speech_secs")]
    pub silence_without_speech_secs: f64,

    /// Longest single utterance, in seconds, before the recognizer commits
    /// what it has and starts a new segment.
    #[serde(default = "default_max_utterance_secs")]
    pub max_utterance_secs: f64,

    /// Settings for the `openai` backend.
    #[serde(default)]
    pub openai: OpenaiSttConfig,

    /// Settings for the `router` backend.
    #[serde(default)]
    pub router: RouterSttConfig,

    /// Settings for the direct `whisper_cpp` backend.
    #[serde(default)]
    pub whisper_cpp: WhisperCppSttConfig,

    /// The clean-up pass over a finished dictation: a language model through
    /// llm-router fixes grammar, punctuation, misheard words and spoken
    /// self-corrections, and drops fillers, before the text reaches the
    /// composer.
    #[serde(default)]
    pub cleanup: CleanupConfig,
}

/// How a finished dictation is cleaned up before it is handed back.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CleanupConfig {
    /// Run the clean-up pass when a dictation stops, and on a text that
    /// voice::cleanup is given. Off hands back the text as it is.
    #[serde(default = "default_cleanup_enabled")]
    pub enabled: bool,

    /// Chat model as llm-router lists it (`provider::model`, or a bare id the
    /// router resolves). Empty uses the default model of the first configured
    /// provider.
    #[serde(default)]
    pub model: String,

    /// Milliseconds the pass may take before the raw transcript is handed
    /// back instead.
    #[serde(default = "default_cleanup_timeout_ms")]
    pub timeout_ms: u64,

    /// Extra guidance appended to the clean-up prompt: names, product terms,
    /// spellings, a preferred style.
    #[serde(default)]
    pub instructions: String,
}

fn default_cleanup_enabled() -> bool {
    true
}

fn default_cleanup_timeout_ms() -> u64 {
    12_000
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self {
            enabled: default_cleanup_enabled(),
            model: String::new(),
            timeout_ms: default_cleanup_timeout_ms(),
            instructions: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RouterSttConfig {
    /// Speech-to-text model as the router lists it (`provider::model`, or a
    /// bare id the router resolves). Empty lets the router pick.
    #[serde(default)]
    pub model: String,

    /// Language hint (BCP-47) sent with each request. Empty means detect.
    #[serde(default)]
    pub language: String,

    /// Never a setting: who alone may get what a call brings, as
    /// [`crate::agreed::held`] found it.
    #[serde(skip)]
    pub only: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenaiSttConfig {
    /// Base URL of the OpenAI-compatible API, e.g. `https://api.openai.com/v1`
    /// or a local whisper server.
    #[serde(default = "default_openai_base_url")]
    pub base_url: String,

    /// Bearer token. Use `${OPENAI_API_KEY}` to read it from the engine's
    /// environment; leave empty for servers that need none.
    #[serde(default)]
    pub api_key: String,

    /// Transcription model name the endpoint expects.
    #[serde(default = "default_openai_stt_model")]
    pub model: String,

    /// Language hint (ISO 639-1) sent with each request. Empty means detect.
    #[serde(default)]
    pub language: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhisperCppSttConfig {
    /// Empty or the stock `whisper-cli` name selects the embedded runtime.
    /// A different command name or explicit path selects an external process.
    #[serde(default = "default_whisper_cpp_command")]
    pub command: String,

    /// Device preference for embedded Whisper.
    #[serde(default)]
    pub device: WhisperDevice,

    /// Catalog GGML model id (download via voice::models::download), or a
    /// custom model path relative to the Compose project directory.
    #[serde(default = "default_whisper_cpp_model")]
    pub model: String,

    /// Saved paths to user-managed Whisper GGML files on the worker.
    #[serde(default)]
    pub custom_models: Vec<String>,

    /// ISO 639-1 language code such as `pt`; empty or `auto` detects it.
    #[serde(default = "default_whisper_cpp_language")]
    pub language: String,

    /// Maximum seconds allowed for one Whisper transcription.
    #[serde(default = "default_whisper_cpp_timeout_secs")]
    pub timeout_secs: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhisperDevice {
    /// Prefer Vulkan on Linux or Windows x64, or Metal on macOS. Use CPU when unavailable.
    #[default]
    Auto,
    /// Use CPU even when a GPU is available.
    Cpu,
}

/// Which read-aloud engine answers.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TtsBackend {
    /// The host's own speech command: `say` on macOS, `espeak-ng` (or
    /// `espeak`) on Linux. Generates WAV returned to the requesting caller;
    /// never plays on the machine running the worker.
    Host,
    /// Local neural Piper synthesis; WAV returned to the requesting browser.
    Piper,
    /// An OpenAI-compatible `/v1/audio/speech` endpoint. Audio is returned to
    /// the caller for playback in the browser.
    Openai,
    /// llm-router's `router::speak`: any speech provider registered with the
    /// router. Audio is returned to the caller for playback in the browser.
    Router,
    /// Read-aloud disabled.
    Off,
}

impl TtsBackend {
    /// Whether the text goes to a service or to another server.
    pub fn is_elsewhere(self) -> bool {
        match self {
            Self::Openai | Self::Router => true,
            Self::Host | Self::Piper | Self::Off => false,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TtsConfig {
    /// `host` (basic system voice), `piper` (local neural voice), `openai`, `router`, or `off`.
    #[serde(default = "default_tts_backend")]
    pub backend: TtsBackend,

    /// Somebody chose this engine. Without it, the system voice on a machine
    /// that has none is a worker nobody has set up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,

    /// Voice name passed to the host speech command (`say -v`, `espeak-ng -v`).
    /// Empty uses the system default.
    #[serde(default)]
    pub voice: String,

    /// Speaking rate for the host speech command, in words per minute. 0 uses
    /// the command's default.
    #[serde(default)]
    pub rate_wpm: u32,

    /// Longest text, in characters, one `voice::speak` call will read.
    #[serde(default = "default_max_speak_chars")]
    pub max_speak_chars: usize,

    /// Show the Read aloud, Read selection and Voice chat controls above the
    /// chat composer. Off keeps read-aloud on the voice page only.
    #[serde(default)]
    pub chat_controls: bool,

    /// Settings for the local neural Piper backend.
    #[serde(default)]
    pub piper: PiperTtsConfig,

    /// Settings for the `openai` backend.
    #[serde(default)]
    pub openai: OpenaiTtsConfig,

    /// Settings for the `router` backend.
    #[serde(default)]
    pub router: RouterTtsConfig,

    /// The country each language is read with, as BCP-47 tags with a region
    /// (`pt-BR`), one for each language at most. A language without one is
    /// read as the voice speaks it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accents: Vec<String>,

    /// A chat model that shortens a message before it is read aloud. Off until
    /// a person turns it on.
    #[serde(default, skip_serializing_if = "SummaryConfig::is_untouched")]
    pub summary: SummaryConfig,
}

/// The summary of a message, made by a chat model through llm-router.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SummaryConfig {
    /// Whether `voice::speech::summarize` sends anything to a model.
    #[serde(default)]
    pub enabled: bool,

    /// The chat model, as `provider::model`. Empty: nobody, and messages are
    /// read as they are; no other takes its place. A `${NAME}` is not read:
    /// this one is shown to who asks for the choices.
    #[serde(default)]
    pub model: String,

    /// What the model is asked to do, in place of the worker's own prompt.
    /// Empty: the worker's own. A `${NAME}` is not read: this goes to a model.
    #[serde(default)]
    pub instructions: String,

    /// A message shorter than this, in characters as they are read, is read as
    /// it is.
    #[serde(default = "default_summary_min_chars")]
    pub min_chars: usize,

    /// Longest wait for the summary, in milliseconds; past it the message is
    /// read as it is.
    #[serde(default = "default_summary_timeout_ms")]
    pub timeout_ms: u64,
}

impl SummaryConfig {
    /// `model` is shown to whoever asks for the choices, and `instructions` go
    /// to a model: both are what stands in `written`, the settings with
    /// `variable` where a variable is, and empty where there is one.
    pub fn as_written(&mut self, written: &serde_json::Value, variable: &str) {
        let written = &written["tts"]["summary"];
        for (field, value) in [
            ("model", &mut self.model),
            ("instructions", &mut self.instructions),
        ] {
            let it = written[field].as_str().unwrap_or_default();
            *value = match it.contains(variable) {
                true => {
                    tracing::warn!("tts.summary.{field} has a ${{NAME}} in it, and is not read");
                    String::new()
                }
                false => it.to_string(),
            };
        }
    }
}

fn default_summary_min_chars() -> usize {
    200
}

fn default_summary_timeout_ms() -> u64 {
    30_000
}

impl Default for SummaryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            instructions: String::new(),
            min_chars: default_summary_min_chars(),
            timeout_ms: default_summary_timeout_ms(),
        }
    }
}

impl SummaryConfig {
    /// Nothing of it was set, so the settings do not name it: a worker from
    /// before it still reads them.
    fn is_untouched(&self) -> bool {
        *self == Self::default()
    }
}

/// Device preference, not a claim about the provider used for a particular request.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PiperDevice {
    /// Request NVIDIA CUDA first; allow ONNX Runtime's CPU fallback and retry
    /// once without CUDA if that attempt fails. No GPU dependencies are installed.
    #[default]
    Auto,
    /// Never request GPU execution.
    Cpu,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiperTtsConfig {
    /// Executable path, not a shell command. Install piper-tts separately.
    #[serde(default = "default_piper_command")]
    pub command: String,
    /// A piper_onnx catalog id. Download explicitly in Voice → Models.
    #[serde(default = "default_piper_model")]
    pub model: String,
    /// `auto` (default): prefer CUDA, fall back to CPU. `cpu`: force CPU.
    #[serde(default)]
    pub device: PiperDevice,
}

fn default_piper_command() -> String {
    "piper".into()
}
fn default_piper_model() -> String {
    "piper-pt-br-faber-medium".into()
}

impl Default for PiperTtsConfig {
    fn default() -> Self {
        Self {
            command: default_piper_command(),
            model: default_piper_model(),
            device: PiperDevice::Auto,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RouterTtsConfig {
    /// Text-to-speech model as the router lists it (`provider::model`, or a
    /// bare id the router resolves). Empty lets the router pick.
    #[serde(default)]
    pub model: String,

    /// Voice id or name as the provider knows it. Empty uses the provider's
    /// default voice.
    #[serde(default)]
    pub voice: String,

    /// What the provider calls that voice, for the screens. Empty when it was
    /// typed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub voice_name: String,

    /// Audio container to ask for: `mp3` (default), `wav`, `pcm16`, `opus`.
    #[serde(default = "default_router_format")]
    pub format: String,

    /// As [`RouterSttConfig::only`].
    #[serde(skip)]
    pub only: Option<String>,
}

fn default_router_format() -> String {
    "mp3".to_string()
}

impl Default for RouterTtsConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            voice: String::new(),
            voice_name: String::new(),
            format: default_router_format(),
            only: None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenaiTtsConfig {
    /// Base URL of the OpenAI-compatible API.
    #[serde(default = "default_openai_base_url")]
    pub base_url: String,

    /// Bearer token. Use `${OPENAI_API_KEY}` to read it from the engine's
    /// environment; leave empty for servers that need none.
    #[serde(default)]
    pub api_key: String,

    /// Speech model name the endpoint expects.
    #[serde(default = "default_openai_tts_model")]
    pub model: String,

    /// Voice name the endpoint expects.
    #[serde(default = "default_openai_tts_voice")]
    pub voice: String,
}

fn default_models_dir() -> String {
    iii_worker_paths::default_path("data/voice/models")
}

fn default_max_audio_bytes() -> usize {
    10 * 1024 * 1024
}

fn default_max_sessions() -> usize {
    8
}

/// A bearer token may only travel over HTTPS or stay on this machine.
pub fn check_bearer_transport(base_url: &str, api_key: &str) -> Result<(), String> {
    if api_key.trim().is_empty() {
        return Ok(());
    }
    let url = reqwest::Url::parse(base_url.trim())
        .map_err(|e| format!("base_url `{base_url}` is not a valid URL: {e}"))?;
    let loopback = url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if url.scheme() == "https" || (url.scheme() == "http" && loopback) {
        return Ok(());
    }
    Err(format!(
        "api_key is set but base_url `{base_url}` is not https; use https or leave api_key empty"
    ))
}

fn default_session_idle_secs() -> u64 {
    120
}

fn default_unload_after_minutes() -> u64 {
    5
}

fn default_live_words() -> bool {
    true
}

fn default_stt_backend() -> SttBackend {
    SttBackend::Local
}

fn default_model() -> String {
    crate::models::DEFAULT_MODEL.to_string()
}

fn default_final_model() -> String {
    crate::models::DEFAULT_FINAL_MODEL.to_string()
}

fn default_num_threads() -> usize {
    2
}

fn default_silence_after_speech_secs() -> f64 {
    0.8
}

fn default_silence_without_speech_secs() -> f64 {
    2.4
}

fn default_max_utterance_secs() -> f64 {
    20.0
}

fn default_whisper_cpp_command() -> String {
    String::new()
}

fn default_whisper_cpp_model() -> String {
    "whisper-large-v3-turbo".to_string()
}

fn default_whisper_cpp_language() -> String {
    "auto".to_string()
}

fn default_whisper_cpp_timeout_secs() -> u64 {
    300
}

fn default_openai_base_url() -> String {
    "https://api.openai.com/v1".to_string()
}

fn default_openai_stt_model() -> String {
    "whisper-1".to_string()
}

fn default_tts_backend() -> TtsBackend {
    TtsBackend::Host
}

fn default_max_speak_chars() -> usize {
    4000
}

fn default_openai_tts_model() -> String {
    "tts-1".to_string()
}

fn default_openai_tts_voice() -> String {
    "alloy".to_string()
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            models_dir: default_models_dir(),
            setup_completed: false,
            stt: SttConfig::default(),
            tts: TtsConfig::default(),
            tts_revision: 0,
            max_audio_bytes: default_max_audio_bytes(),
            max_sessions: default_max_sessions(),
            session_idle_secs: default_session_idle_secs(),
            speech: crate::speech_settings::SpeechSettings::default(),
            unload_after_minutes: default_unload_after_minutes(),
            added: Added::default(),
            talk: TalkConfig::default(),
        }
    }
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            backend: default_stt_backend(),
            chosen: false,
            live_words: default_live_words(),
            live_words_from: String::new(),
            model: default_model(),
            final_model: default_final_model(),
            num_threads: default_num_threads(),
            silence_after_speech_secs: default_silence_after_speech_secs(),
            silence_without_speech_secs: default_silence_without_speech_secs(),
            max_utterance_secs: default_max_utterance_secs(),
            openai: OpenaiSttConfig::default(),
            router: RouterSttConfig::default(),
            whisper_cpp: WhisperCppSttConfig::default(),
            cleanup: CleanupConfig::default(),
        }
    }
}

impl Default for WhisperCppSttConfig {
    fn default() -> Self {
        Self {
            command: default_whisper_cpp_command(),
            device: WhisperDevice::default(),
            model: default_whisper_cpp_model(),
            custom_models: Vec::new(),
            language: default_whisper_cpp_language(),
            timeout_secs: default_whisper_cpp_timeout_secs(),
        }
    }
}

impl Default for OpenaiSttConfig {
    fn default() -> Self {
        Self {
            base_url: default_openai_base_url(),
            api_key: String::new(),
            model: default_openai_stt_model(),
            language: String::new(),
        }
    }
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            backend: default_tts_backend(),
            chosen: false,
            voice: String::new(),
            rate_wpm: 0,
            max_speak_chars: default_max_speak_chars(),
            chat_controls: false,
            piper: PiperTtsConfig::default(),
            openai: OpenaiTtsConfig::default(),
            router: RouterTtsConfig::default(),
            accents: Vec::new(),
            summary: SummaryConfig::default(),
        }
    }
}

impl Default for OpenaiTtsConfig {
    fn default() -> Self {
        Self {
            base_url: default_openai_base_url(),
            api_key: String::new(),
            model: default_openai_tts_model(),
            voice: default_openai_tts_voice(),
        }
    }
}

impl WorkerConfig {
    /// The sound, or the text, of this side goes to a service or to another
    /// server.
    pub fn goes_elsewhere(&self, side: Side) -> bool {
        match side {
            Side::Listening => self.stt.backend.is_elsewhere(),
            Side::Reading => self.tts.backend.is_elsewhere(),
        }
    }

    /// The provider that shows words as they are said: the one that listens,
    /// when it was asked to.
    pub fn live_service(&self) -> Option<&str> {
        let from = self.stt.live_words_from.trim().strip_prefix("service:")?;
        let (provider, _) = self.stt.router.model.trim().split_once("::")?;
        let asked = self.stt.live_words && self.stt.backend == SttBackend::Router;
        (asked && from == provider).then_some(from)
    }

    /// A yes to live words, which the service charges for, that is left of one
    /// that no longer listens.
    pub fn has_an_old_yes(&self) -> bool {
        !self.stt.live_words_from.trim().is_empty() && self.live_service().is_none()
    }

    /// The setup of an older version, which settled both sides at once. Once
    /// either was chosen on its own, each speaks for itself.
    pub fn set_up_as_one(&self) -> bool {
        self.setup_completed && !self.stt.chosen && !self.tts.chosen
    }

    /// Expand deployment variables before deserializing the YAML seed.
    /// Errors reach startup logs. Keep values and user-defined keys out of them.
    /// Speech settings must be independent of the process environment.
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        // A raw `${NAME}` cannot be parsed inside a YAML flow mapping.
        // Mask references before checking the speech seed, so deployment
        // fields keep their original expansion rules.
        let speech_seed = if yaml.contains("${") {
            // Deserialize speech with the same YAML types as WorkerConfig.
            // Deployment fields may still contain placeholders for non-strings.
            #[derive(Deserialize)]
            struct Seed {
                #[serde(default)]
                speech: crate::speech_settings::SpeechSettings,
            }
            let mask = format!("voice_env_{}", uuid::Uuid::new_v4().simple());
            let masked = expand(yaml, |_, _| mask.clone());
            let seed: Seed = match serde_yaml_ng::from_str(&masked) {
                Ok(seed) => seed,
                Err(error) => {
                    // A placeholder can supply the entire deployment, but
                    // never its speech record, even if it equals the defaults.
                    let whole = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&masked);
                    if whole.as_ref().ok().and_then(|v| v.as_str()) != Some(mask.as_str()) {
                        return Err(yaml_problem(error, "before environment expansion"));
                    }
                    let expanded = expand_env(yaml);
                    let document: serde_yaml_ng::Value = serde_yaml_ng::from_str(&expanded)
                        .map_err(|e| yaml_problem(e, "after environment expansion"))?;
                    if document.get("speech").is_some() {
                        return Err("speech settings cannot reference environment variables".into());
                    }
                    return Self::parse_expanded(yaml, &expanded, Some(Default::default()));
                }
            };
            let speech = serde_json::to_string(&seed.speech)
                .map_err(|_| "cannot check speech settings before environment expansion")?;
            if speech.contains(mask.as_str()) {
                return Err("speech settings cannot reference environment variables".into());
            }
            Some(seed.speech)
        } else {
            None
        };
        Self::parse_expanded(yaml, &expand_env(yaml), speech_seed)
    }

    fn parse_expanded(
        yaml: &str,
        expanded: &str,
        speech_seed: Option<crate::speech_settings::SpeechSettings>,
    ) -> Result<Self, String> {
        let mut parsed: Self = serde_yaml_ng::from_str(expanded)
            .map_err(|e| yaml_problem(e, "after environment expansion"))?;
        if speech_seed.is_some_and(|seed| seed != parsed.speech) {
            return Err("speech settings cannot reference environment variables".into());
        }
        // Neither goes into the settings with a variable in its place.
        let written = expand(yaml, |_, _| A_VARIABLE.into());
        let written = serde_yaml_ng::from_str(&written).unwrap_or_default();
        parsed.tts.summary.as_written(&written, A_VARIABLE);
        parsed.validate()
    }

    /// Reject values that parse but cannot mean anything.
    fn validate(mut self) -> Result<Self, String> {
        if self.models_dir.trim().is_empty() {
            return Err("models_dir must not be empty".to_string());
        }
        if self.max_audio_bytes == 0 {
            return Err("max_audio_bytes must be at least 1".to_string());
        }
        if self.max_sessions == 0 {
            return Err("max_sessions must be at least 1".to_string());
        }
        if self.session_idle_secs == 0 {
            return Err("session_idle_secs must be at least 1".to_string());
        }
        if self.unload_after_minutes > MAX_UNLOAD_MINUTES {
            return Err(format!(
                "unload_after_minutes must be at most {MAX_UNLOAD_MINUTES} (a day); 0 keeps the models"
            ));
        }
        self.talk.validate()?;
        if self.stt.model.trim().is_empty() {
            return Err("stt.model must not be empty".to_string());
        }
        if self.stt.num_threads == 0 {
            return Err("stt.num_threads must be at least 1".to_string());
        }
        if self.stt.backend == SttBackend::WhisperCpp {
            if self.stt.whisper_cpp.model.trim().is_empty() {
                return Err("stt.whisper_cpp.model must not be empty".to_string());
            }
            if self.stt.whisper_cpp.timeout_secs == 0 {
                return Err("stt.whisper_cpp.timeout_secs must be at least 1".to_string());
            }
        }
        for (name, value) in [
            (
                "stt.silence_after_speech_secs",
                self.stt.silence_after_speech_secs,
            ),
            (
                "stt.silence_without_speech_secs",
                self.stt.silence_without_speech_secs,
            ),
            ("stt.max_utterance_secs", self.stt.max_utterance_secs),
        ] {
            if !(value.is_finite() && value > 0.0) {
                return Err(format!("{name} must be a positive number"));
            }
        }
        if self.tts.backend == TtsBackend::Piper {
            if self.tts.piper.command.trim().is_empty() {
                return Err("tts.piper.command must not be empty".into());
            }
            if !crate::models::find(&self.tts.piper.model)
                .is_some_and(|m| m.kind == crate::models::ModelKind::PiperOnnx)
            {
                return Err("tts.piper.model must name a Piper voice from the catalog".into());
            }
        }
        if self.tts.max_speak_chars == 0 {
            return Err("tts.max_speak_chars must be at least 1".to_string());
        }
        self.tts.accents = crate::language_choice::accents(&self.tts.accents)
            .map_err(|why| format!("tts.accents: {why}"))?;
        if self.tts.summary.enabled && self.tts.summary.timeout_ms < 1_000 {
            return Err("tts.summary.timeout_ms must be at least 1000".to_string());
        }
        if self.stt.cleanup.enabled && self.stt.cleanup.timeout_ms < 1_000 {
            return Err("stt.cleanup.timeout_ms must be at least 1000".to_string());
        }
        self.speech.validate()?;
        Ok(self)
    }

    /// Read and parse a YAML seed file (env-expanded — see [`Self::from_yaml`]).
    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read file ({})", e.kind()))?;
        Self::from_yaml(&raw)
    }

    /// Parse a config from a JSON value already env-expanded by the
    /// configuration worker. Does NOT run [`expand_env`] (double expansion
    /// would be a bug) and tolerates a zero-field object (serde defaults fill
    /// in). An inline `speech` is dropped unread: the separate speech entry
    /// is authoritative, and its first import checks the inline record.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let mut value = value.clone();
        if let Some(fields) = value.as_object_mut() {
            fields.remove("speech");
        }
        let parsed: Self = serde_json::from_value(value).map_err(|e| format!("json parse: {e}"))?;
        parsed.validate()
    }

    pub fn to_json(&self) -> Value {
        let mut value = serde_json::to_value(self).expect("WorkerConfig serializes");
        // Only a seed file or legacy entry carries inline speech settings.
        // Readers predating presets reject even an empty speech field.
        if let Some(fields) = value.as_object_mut() {
            fields.remove("speech");
        }
        value
    }

    /// The JSON Schema registered with the `configuration` worker. Field
    /// doc-comments become property descriptions; the shipped defaults are
    /// attached as a top-level `example`.
    pub fn json_schema() -> Value {
        let root = schemars::schema_for!(WorkerConfig);
        let mut schema =
            serde_json::to_value(&root.schema).expect("WorkerConfig JSON Schema serializes");
        if let Some(obj) = schema.as_object_mut() {
            if !root.definitions.is_empty() {
                obj.insert(
                    "definitions".into(),
                    serde_json::to_value(&root.definitions).expect("definitions serialize"),
                );
            }
            obj.insert("example".into(), WorkerConfig::default().to_json());
        }
        schema
    }

    /// The models directory as a filesystem path.
    pub fn models_path(&self) -> std::path::PathBuf {
        iii_worker_paths::resolve_path(&self.models_dir)
    }
}

// YAML errors can quote expanded values or include arbitrary keys in their path.
fn yaml_problem(error: serde_yaml_ng::Error, stage: &str) -> String {
    let mut message = format!("invalid Voice YAML {stage}");
    if let Some(at) = error.location() {
        message.push_str(&format!(" at line {}, column {}", at.line(), at.column()));
    }
    message
}

/// What stands for a variable in a seed that is read without them.
const A_VARIABLE: &str = "\u{e000}";

/// Expand `${NAME}` and `${NAME:default}` against the process env. An unset
/// variable with no default expands to the empty string, matching the
/// configuration worker's own expansion.
fn expand_env(input: &str) -> String {
    expand(input, |name, fallback| match std::env::var(name) {
        Ok(value) => value,
        Err(_) => fallback.map(str::to_string).unwrap_or_else(|| {
            tracing::warn!(var = %name, "config references undefined env var");
            String::new()
        }),
    })
}

/// `input` with `value` of each `${NAME}` and `${NAME:default}` in its place.
fn expand(input: &str, value: impl Fn(&str, Option<&str>) -> String) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let spec = &after[..end];
                let (name, fallback) = match spec.split_once(':') {
                    Some((n, d)) => (n, Some(d)),
                    None => (spec, None),
                };
                out.push_str(&value(name, fallback));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("${");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_puts_no_variable_into_what_is_shown() {
        let read = |field: &str, value: &str| {
            let yaml = format!(
                "stt:\n  openai:\n    api_key: ${{NOBODY_HAS_IT:demo-9f3c}}\n\
                 tts:\n  summary:\n    enabled: true\n    {field}: {value}\n"
            );
            let cfg = WorkerConfig::from_yaml(&yaml).unwrap();
            assert_eq!(cfg.stt.openai.api_key, "demo-9f3c", "a key keeps its own");
            assert!(cfg.tts.summary.enabled);
            (cfg.tts.summary.model, cfg.tts.summary.instructions)
        };
        for value in [
            "${NOBODY_HAS_IT:demo-9f3c}",
            "\"a::${NOBODY_HAS_IT:demo-9f3c}\"",
        ] {
            for field in ["model", "instructions"] {
                assert_eq!(read(field, value), Default::default(), "{field}: {value}");
            }
        }
        assert_eq!(read("model", "demoai::small-1").0, "demoai::small-1");
        assert_eq!(read("instructions", "One sentence.").1, "One sentence.");
        // All of it from one variable.
        let whole = "tts: ${NOBODY_HAS_IT:{\"summary\":{\"model\":\"a::demo-9f3c\"\u{7d}}\n";
        if let Ok(cfg) = WorkerConfig::from_yaml(whole) {
            assert_eq!(cfg.tts.summary.model, "");
        }
    }

    #[test]
    fn a_country_is_kept_as_it_is_compared() {
        let read = |accents: &[&str]| {
            WorkerConfig::from_json(&serde_json::json!({ "tts": { "accents": accents } }))
        };
        let cfg = read(&["pt_br", "zh-Hant-TW"]).unwrap();
        assert_eq!(cfg.tts.accents, ["pt-BR", "zh-TW"]);
        assert!(read(&["pt"]).is_err());
    }

    #[test]
    fn an_empty_object_is_the_full_default() {
        let parsed = WorkerConfig::from_json(&serde_json::json!({})).expect("parses");
        assert_eq!(parsed, WorkerConfig::default());
        assert!(!parsed.setup_completed);
        assert_eq!(parsed.stt.backend, SttBackend::Local);
        assert_eq!(parsed.tts.backend, TtsBackend::Host);
    }

    #[test]
    fn piper_device_defaults_to_auto_and_accepts_cpu() {
        for value in [
            serde_json::json!({}),
            serde_json::json!({"tts": {"piper": {"model": "piper-pt-br-faber-medium"}}}),
        ] {
            let cfg = WorkerConfig::from_json(&value).unwrap();
            assert_eq!(cfg.tts.piper.device, PiperDevice::Auto);
            assert_eq!(cfg.to_json()["tts"]["piper"]["device"], "auto");
        }
        let cfg =
            WorkerConfig::from_json(&serde_json::json!({"tts": {"piper": {"device": "cpu"}}}))
                .unwrap();
        assert_eq!(cfg.tts.piper.device, PiperDevice::Cpu);
        assert!(
            WorkerConfig::from_json(&serde_json::json!({"tts": {"piper": {"device": "gpu"}}}))
                .is_err()
        );
    }

    #[test]
    fn cleanup_is_on_by_default_and_the_chat_footer_controls_are_off() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert!(cfg.stt.cleanup.enabled);
        assert_eq!(cfg.stt.cleanup.model, "");
        assert_eq!(cfg.stt.cleanup.timeout_ms, 12_000);
        assert!(!cfg.tts.chat_controls);
        let json = cfg.to_json();
        assert_eq!(json["stt"]["cleanup"]["enabled"], true);
        assert_eq!(json["tts"]["chat_controls"], false);
    }

    /// It refuses what it does not know, so an older one gets the settings of
    /// talks only once somebody changed them.
    #[test]
    fn an_older_worker_reads_settings_whose_talks_nobody_changed() {
        let config = WorkerConfig::default();
        assert_eq!(config.to_json().get("talk"), None);
        assert_eq!(
            (config.talk.pause_after_secs, config.talk.limit_minutes),
            (60, 30)
        );
        use serde_json::json;
        let changed = json!({ "talk": { "limit_minutes": 10 } });
        let config = WorkerConfig::from_json(&changed).unwrap();
        assert_eq!(config.talk.provider, "openai");
        assert_eq!(config.to_json()["talk"]["limit_minutes"], 10);
        for bad in [
            json!({ "limit_minutes": 0 }),
            json!({ "limit_minutes": 600 }),
            json!({ "pause_after_secs": 1 }),
            json!({ "provider": " " }),
            json!({ "speaker": "x" }),
        ] {
            assert!(
                WorkerConfig::from_json(&json!({ "talk": bad })).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_cleanup_timeout_under_a_second_is_rejected_only_while_enabled() {
        let too_short = serde_json::json!({"stt": {"cleanup": {"timeout_ms": 200}}});
        assert!(WorkerConfig::from_json(&too_short).is_err());
        let off = serde_json::json!({"stt": {"cleanup": {"enabled": false, "timeout_ms": 200}}});
        assert!(WorkerConfig::from_json(&off).is_ok());
    }

    #[test]
    fn speech_is_separate_from_the_deployment_value() {
        assert!(WorkerConfig::default().to_json().get("speech").is_none());
        assert!(
            WorkerConfig::from_yaml(
                "speech:\n  presets:\n    demo:\n      chain:\n        - model: '${MODEL:example}'"
            )
            .is_err()
        );
    }

    #[test]
    fn a_whole_deployment_can_come_from_one_variable_but_speech_cannot() {
        let cfg = WorkerConfig::from_yaml("# deployment\n${VOICE_TEST_DOCUMENT:max_sessions: 7}\n")
            .unwrap();
        assert_eq!(cfg.max_sessions, 7);
        assert!(WorkerConfig::from_yaml("${VOICE_TEST_DOCUMENT:speech:\n  speed: 1.25}").is_err());
        assert!(WorkerConfig::from_yaml("${VOICE_TEST_DOCUMENT:speech:\n  speed: 1.0}").is_err());
        assert!(WorkerConfig::from_yaml("speech: { speed: ${VOICE_TEST_SPEED:1.0} }").is_err());
    }

    #[test]
    fn deployment_variables_still_expand_in_flow_mappings() {
        let cfg = WorkerConfig::from_yaml(
            "stt: { openai: { model: ${VOICE_TEST_FLOW_MODEL:example} } }\nspeech: { speed: 1.25 }",
        )
        .unwrap();
        assert_eq!(cfg.stt.openai.model, "example");
        assert_eq!(cfg.speech.speed, 1.25);
        assert!(
            WorkerConfig::from_yaml("speech: { speed: ${VOICE_TEST_FLOW_SPEED:1.25} }").is_err()
        );
    }

    #[test]
    fn deployment_expansion_preserves_yaml_speech_types() {
        let deployment = "stt: { openai: { model: ${VOICE_TEST_FLOW_MODEL:example} } }";
        for speech in [
            "speech:",
            "speech:\n  presets:",
            "speech:\n  languages:\n  presets:\n    demo:\n      chain: [{ model: edge, voice: 12345 }]",
        ] {
            let expected = WorkerConfig::from_yaml(speech).unwrap();
            let actual = WorkerConfig::from_yaml(&format!("{deployment}\n{speech}")).unwrap();
            assert_eq!(actual.speech, expected.speech);
            assert_eq!(actual.stt.openai.model, "example");
        }
    }

    #[test]
    fn a_speech_seed_with_a_dangling_preset_is_rejected() {
        let cfg = WorkerConfig::from_yaml(
            "speech:\n  languages: { en: { speak: english } }\n  presets: { english: { chain: [{ model: edge }] } }",
        )
        .unwrap();
        assert_eq!(cfg.speech.presets["english"].chain[0].model, "edge");
        let err =
            WorkerConfig::from_yaml("speech: { languages: { en: { speak: gone } } }").unwrap_err();
        assert!(err.contains("speak") && !err.contains("gone"), "{err}");
    }

    /// Boot and reload both read the deployment entry with `from_json`.
    #[test]
    fn an_obsolete_inline_speech_record_cannot_block_the_deployment() {
        for speech in [
            serde_json::json!({ "speed": 1.5 }),
            serde_json::json!({ "languages": { "en": { "speak": "gone" } } }),
            serde_json::json!({ "unknown": true }),
            serde_json::json!("not a record"),
            Value::Null,
        ] {
            let cfg = WorkerConfig::from_json(
                &serde_json::json!({ "max_sessions": 3, "speech": speech }),
            )
            .unwrap();
            assert_eq!(cfg.max_sessions, 3);
            assert_eq!(cfg.speech, WorkerConfig::default().speech);
        }
        let invalid = serde_json::json!({ "max_sessions": 0, "speech": "not a record" });
        assert!(WorkerConfig::from_json(&invalid).is_err());

        // The engine checks the stored value against this schema on every
        // read. The property must exist, because unknown ones are refused.
        let schema = WorkerConfig::json_schema();
        assert_eq!(schema["additionalProperties"], false);
        let speech = schema["properties"]["speech"].as_object().unwrap();
        for key in speech.keys() {
            assert!(["description", "default"].contains(&key.as_str()), "{key}");
        }
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let err = WorkerConfig::from_json(&serde_json::json!({ "modle": "x" })).unwrap_err();
        assert!(err.contains("unknown field"), "{err}");
    }

    #[test]
    fn nonsense_values_are_rejected() {
        let err = WorkerConfig::from_json(&serde_json::json!({ "max_sessions": 0 })).unwrap_err();
        assert!(err.contains("max_sessions"), "{err}");
        let err = WorkerConfig::from_json(&serde_json::json!({ "unload_after_minutes": 1441 }))
            .unwrap_err();
        assert!(err.contains("unload_after_minutes"), "{err}");
        let err = WorkerConfig::from_json(
            &serde_json::json!({ "stt": { "silence_after_speech_secs": -1.0 } }),
        )
        .unwrap_err();
        assert!(err.contains("silence_after_speech_secs"), "{err}");
    }

    #[test]
    fn yaml_seed_expands_env() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::yaml_seed_expands_env");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("VOICE_TEST_KEY", "secret")
                .output()
                .expect("start isolated environment test");
            assert!(
                output.status.success(),
                "isolated environment test failed: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated test did not execute"
            );
            return;
        }
        let cfg = WorkerConfig::from_yaml(
            "stt:\n  backend: openai\n  openai:\n    api_key: ${VOICE_TEST_KEY}\n",
        )
        .expect("parses");
        assert_eq!(cfg.stt.backend, SttBackend::Openai);
        assert_eq!(cfg.stt.openai.api_key, "secret");
    }

    #[test]
    fn whisper_cpp_config_parses() {
        let cfg = WorkerConfig::from_yaml(
            "stt:\n  backend: whisper_cpp\n  whisper_cpp:\n    command: /usr/local/bin/whisper-cli\n    model: /models/ggml-large-v3.bin\n    language: pt\n    timeout_secs: 120\n",
        )
        .expect("parses");
        assert_eq!(cfg.stt.backend, SttBackend::WhisperCpp);
        assert_eq!(cfg.stt.whisper_cpp.language, "pt");
        assert_eq!(cfg.stt.whisper_cpp.device, WhisperDevice::Auto);
    }

    #[test]
    fn whisper_cpp_can_force_cpu() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({
            "stt": { "backend": "whisper_cpp", "whisper_cpp": { "device": "cpu" } }
        }))
        .unwrap();
        assert_eq!(cfg.stt.whisper_cpp.device, WhisperDevice::Cpu);
    }

    #[test]
    fn whisper_cpp_requires_a_model() {
        let err = WorkerConfig::from_json(&serde_json::json!({
            "stt": { "backend": "whisper_cpp", "whisper_cpp": { "model": "" } }
        }))
        .unwrap_err();
        assert!(err.contains("stt.whisper_cpp.model"), "{err}");
    }

    #[test]
    fn schema_carries_the_defaults_as_example() {
        let schema = WorkerConfig::json_schema();
        assert_eq!(schema["example"], WorkerConfig::default().to_json());
        assert!(schema["properties"]["stt"].is_object());
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn bearer_only_over_https_or_loopback() {
        assert!(check_bearer_transport("https://api.openai.com/v1", "k").is_ok());
        assert!(check_bearer_transport("http://127.0.0.1:8080/v1", "k").is_ok());
        assert!(check_bearer_transport("http://localhost:8080/v1", "k").is_ok());
        assert!(check_bearer_transport("http://[::1]:8080/v1", "k").is_ok());
        assert!(check_bearer_transport("http://whisper.internal/v1", "k").is_err());
        assert!(check_bearer_transport("http://whisper.internal/v1", "").is_ok());
        assert!(check_bearer_transport("not a url", "k").is_err());
    }

    #[test]
    fn idle_timeout_must_be_positive() {
        let err = WorkerConfig::from_json(&serde_json::json!({ "session_idle_secs": 0 }))
            .err()
            .unwrap_or_default();
        assert!(err.contains("session_idle_secs"), "{err}");
    }
}
