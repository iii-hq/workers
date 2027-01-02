//! `voice::doctor` — what the worker can do right now.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AppState;
use crate::config::{SttBackend, TtsBackend, WorkerConfig};
use crate::engine::FinalState;
use crate::models;
use crate::problem::Service;
use crate::tts;

pub const ID: &str = "voice::doctor";
pub const DESC: &str = "Report the speech-to-text backend and whether its model is installed and \
                        loaded, the read-aloud backend and whether its command exists, and how many \
                        dictation sessions are open.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Request {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SttReport {
    /// `local`, `whisper_cpp`, `router` or `openai`.
    pub backend: String,
    /// The model that writes final text: bundled local, whisper.cpp GGML,
    /// router, or OpenAI-compatible endpoint model.
    pub model: String,
    pub installed: bool,
    pub loaded: bool,
    /// Compute backend of the loaded embedded Whisper model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whisper_device: Option<&'static str>,
    /// The local streaming model that shows live words and finds sentence
    /// ends while dictating, whatever the engine.
    pub live_model: String,
    pub live_installed: bool,
    pub live_loaded: bool,
    /// The service that shows them instead, by its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_ms: Option<u64>,
    pub models_dir: String,
    /// Set when the local model id is unknown or the selected host/remote
    /// backend is unavailable or incomplete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The second-pass model that gives final text its punctuation and
    /// accuracy, and where it stands.
    pub final_model: String,
    pub final_state: FinalState,
    /// Execution provider of the loaded second-pass model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_device: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_load_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TtsReport {
    /// `host`, `openai`, or `off`.
    pub backend: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub available: bool,
    /// Legacy field; browser playback is not tracked on the worker.
    pub playing: usize,
    pub model: String,
    pub problem: Option<String>,
    /// Requested Piper policy only, not an assertion that GPU is available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<crate::config::PiperDevice>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CleanupReport {
    /// Whether finished dictations go through the language-model clean-up.
    pub enabled: bool,
    /// The configured `provider::model`, or the provider default that will
    /// be used; empty when no provider is configured.
    pub model: String,
    /// Set when the pass is on but cannot run (no configured provider, no
    /// router).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// What the engine's traces keep of a dictation, as the worker is configured
/// now. A worker without this field is older, and its traces keep both.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KeepsReport {
    /// The sound of the microphone. Only the `router` backend keeps it: it goes
    /// through llm-router, which records what it gets.
    pub sound: bool,
    /// The words. The clean-up and the `router` backend send them through
    /// llm-router. A worker that observes `voice::on-transcript` answers for
    /// what it records itself.
    pub words: bool,
}

impl KeepsReport {
    fn now(cfg: &WorkerConfig) -> Self {
        // As the process runs, not as it was meant to: iii-sdk asks the same
        // variable on every call.
        let off = std::env::var_os("III_DISABLE_TRACE_PAYLOADS").is_some_and(|off| off == "1");
        Self::of(cfg, !off)
    }

    /// `recorded`: this worker's own spans hold what its functions get and
    /// answer.
    fn of(cfg: &WorkerConfig, recorded: bool) -> Self {
        let router = cfg.stt.backend == SttBackend::Router;
        Self {
            sound: recorded || router,
            words: recorded || router || cfg.stt.cleanup.enabled,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Response {
    pub stt: SttReport,
    /// Where Voice may send hints when Listen for my names is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_hints: Option<String>,
    pub tts: TtsReport,
    /// Whether the Voice setup has applied the selected models.
    pub setup_completed: bool,
    /// The clean-up pass over finished dictations.
    pub cleanup: CleanupReport,
    /// Whether the Read aloud / Voice chat controls show above the composer.
    pub chat_controls: bool,
    /// The fn key as the dictation key (macOS, Input Monitoring).
    pub fn_key: crate::hotkey::HotkeyStatus,
    pub sessions: usize,
    pub version: String,
    /// What the engine's traces keep of a dictation.
    pub keeps: KeepsReport,
}

pub async fn handle(state: &AppState, _req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    let dir = cfg.models_path();
    let spec = models::find(&cfg.stt.model);
    let load_ms = state.engine.look(&cfg).await;
    let live_model = cfg.stt.model.clone();
    let live_installed = spec.is_some_and(|s| s.is_installed(&dir));
    let live_loaded = load_ms.is_some();
    let last = state.engine.look_final(&cfg).await;
    let stt = match cfg.stt.backend {
        SttBackend::Local => SttReport {
            backend: "local".into(),
            model: cfg.stt.model.clone(),
            installed: live_installed,
            loaded: live_loaded,
            whisper_device: None,
            live_model: live_model.clone(),
            live_installed,
            live_loaded,
            live_service: None,
            load_ms,
            models_dir: dir.to_string_lossy().into_owned(),
            problem: spec
                .is_none()
                .then(|| format!("unknown model `{}`", cfg.stt.model)),
            final_model: cfg.stt.final_model.clone(),
            final_state: state.engine.final_state(&cfg).await,
            final_device: last.map(|(_, device)| device),
            final_load_ms: last.map(|(load_ms, _)| load_ms),
        },
        SttBackend::WhisperCpp => {
            let readiness = state.engine.whisper.readiness(&cfg).await;
            SttReport {
                backend: "whisper_cpp".into(),
                model: cfg.stt.whisper_cpp.model.clone(),
                installed: readiness.installed,
                loaded: readiness.load_ms.is_some(),
                whisper_device: readiness.device,
                live_model: live_model.clone(),
                live_installed,
                live_loaded,
                live_service: None,
                load_ms: readiness.load_ms,
                models_dir: dir.to_string_lossy().into_owned(),
                problem: readiness.problem,
                final_model: String::new(),
                final_state: FinalState::Off,
                final_device: None,
                final_load_ms: None,
            }
        }
        SttBackend::Router => {
            let live_works = crate::router::writes_live(&state.iii, &cfg).await;
            SttReport {
                backend: "router".into(),
                model: if cfg.stt.router.model.trim().is_empty() {
                    "router picks".into()
                } else {
                    cfg.stt.router.model.clone()
                },
                installed: true,
                loaded: true,
                whisper_device: None,
                live_model: live_model.clone(),
                live_installed,
                live_loaded,
                live_service: cfg
                    .live_service()
                    .filter(|_| live_works)
                    .map(|id| Service::of(id).name),
                load_ms: None,
                models_dir: dir.to_string_lossy().into_owned(),
                problem: crate::router::problem(&state.iii, "stt").await,
                final_model: String::new(),
                final_state: FinalState::Off,
                final_device: None,
                final_load_ms: None,
            }
        }
        SttBackend::Off => SttReport {
            backend: "off".into(),
            model: String::new(),
            installed: false,
            loaded: false,
            whisper_device: None,
            live_model: live_model.clone(),
            live_installed,
            live_loaded,
            live_service: None,
            load_ms: None,
            models_dir: dir.to_string_lossy().into_owned(),
            problem: None,
            final_model: String::new(),
            final_state: FinalState::Off,
            final_device: None,
            final_load_ms: None,
        },
        SttBackend::Openai => SttReport {
            backend: "openai".into(),
            model: cfg.stt.openai.model.clone(),
            installed: true,
            loaded: true,
            whisper_device: None,
            live_model: live_model.clone(),
            live_installed,
            live_loaded,
            live_service: None,
            load_ms: None,
            models_dir: dir.to_string_lossy().into_owned(),
            problem: cfg
                .stt
                .openai
                .base_url
                .trim()
                .is_empty()
                .then(|| "stt.openai.base_url is empty".to_string()),
            final_model: String::new(),
            final_state: FinalState::Off,
            final_device: None,
            final_load_ms: None,
        },
    };
    let tts = match cfg.tts.backend {
        TtsBackend::Host => {
            let command = tts::host_command();
            TtsReport {
                backend: "host".into(),
                command: command.as_ref().map(|c| c.program.to_string()),
                available: command.is_some(),
                playing: 0,
                model: String::new(),
                problem: None,
                device: None,
            }
        }
        TtsBackend::Piper => {
            let problem = tts::piper_paths(&cfg).err().map(|problem| problem.message);
            TtsReport {
                backend: "piper".into(),
                command: Some(cfg.tts.piper.command.clone()),
                available: problem.is_none(),
                playing: 0,
                model: cfg.tts.piper.model.clone(),
                problem,
                device: Some(cfg.tts.piper.device),
            }
        }
        TtsBackend::Openai => TtsReport {
            backend: "openai".into(),
            command: None,
            available: !cfg.tts.openai.base_url.trim().is_empty(),
            playing: 0,
            model: String::new(),
            problem: None,
            device: None,
        },
        TtsBackend::Router => {
            let problem = crate::router::problem(&state.iii, "tts").await;
            TtsReport {
                backend: "router".into(),
                command: None,
                available: problem.is_none(),
                playing: 0,
                model: String::new(),
                problem,
                device: None,
            }
        }
        TtsBackend::Off => TtsReport {
            backend: "off".into(),
            command: None,
            available: false,
            playing: 0,
            model: String::new(),
            problem: None,
            device: None,
        },
    };
    let cleanup = cleanup_report(state, &cfg).await;
    Ok(Response {
        stt,
        name_hints: cfg.stt.listen_for_names.then(|| {
            let mut note = String::from(if cfg.stt.names_may_leave {
                "Whoever listens may receive project names and skill phrases, and the clean-up model project names. Both may receive dictionary words."
            } else {
                "Project names and skill phrases go only to sherpa-onnx on this machine. Dictionary words may go to any speech service and to the clean-up model."
            });
            if !cfg.stt.names_leave_out.is_empty() {
                note.push_str(" Voice leaves out projects in excluded folders everywhere.");
            }
            note
        }),
        tts,
        setup_completed: cfg.setup_completed,
        cleanup,
        chat_controls: cfg.tts.chat_controls,
        fn_key: crate::hotkey::status(),
        sessions: state.sessions.count().await,
        version: env!("CARGO_PKG_VERSION").to_string(),
        keeps: KeepsReport::now(&cfg),
    })
}

/// Where the clean-up pass stands: off, pinned to a model, or on the first
/// configured provider's default (resolved now so the Settings page can say
/// which model will answer).
async fn cleanup_report(state: &AppState, cfg: &crate::config::WorkerConfig) -> CleanupReport {
    let pinned = cfg.stt.cleanup.model.trim();
    if !cfg.stt.cleanup.enabled {
        return CleanupReport {
            enabled: false,
            model: pinned.to_string(),
            problem: None,
        };
    }
    if !pinned.is_empty() {
        return CleanupReport {
            enabled: true,
            model: pinned.to_string(),
            problem: None,
        };
    }
    let reply = state
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "router::provider::list".into(),
            payload: serde_json::json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await;
    match reply {
        Ok(reply) => match crate::cleanup::default_model_from(&reply) {
            Some(model) => CleanupReport {
                enabled: true,
                model,
                problem: None,
            },
            None => CleanupReport {
                enabled: true,
                model: String::new(),
                problem: Some(
                    "no llm-router provider is configured; add a provider key in Settings or \
                     set stt.cleanup.model"
                        .into(),
                ),
            },
        },
        Err(error) => CleanupReport {
            enabled: true,
            model: String::new(),
            problem: Some(format!("llm-router is not reachable: {error}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_says_where_a_dictation_goes() {
        let keeps = |backend, cleanup, recorded| {
            let mut cfg = WorkerConfig::default();
            cfg.stt.backend = backend;
            cfg.stt.cleanup.enabled = cleanup;
            let KeepsReport { sound, words } = KeepsReport::of(&cfg, recorded);
            (sound, words)
        };
        assert_eq!(keeps(SttBackend::Local, false, false), (false, false));
        // The clean-up, on by default, sends the words through llm-router.
        assert!(WorkerConfig::default().stt.cleanup.enabled);
        assert_eq!(keeps(SttBackend::Local, true, false), (false, true));
        assert_eq!(keeps(SttBackend::Router, false, false), (true, true));
        assert_eq!(keeps(SttBackend::Local, false, true), (true, true));
    }
}
