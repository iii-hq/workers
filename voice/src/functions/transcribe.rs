//! `voice::transcribe` — a whole audio file to text.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use super::{AppState, agreed_to};
use crate::config::SttBackend;
use crate::engine::Segment;
use crate::problem::Side;
use crate::sound_file;

pub const ID: &str = "voice::transcribe";
pub const DESC: &str = "Transcribe a recording to text with timestamped segments: WAV, M4A, MP3, FLAC, or \
                        Opus in OGG or WebM. Pass a path on the worker's host or the file itself as \
                        base64 (up to max_audio_bytes). A compressed one can be 3 hours long.";

/// Path-based reads are bounded too, so a stray multi-gigabyte file cannot
/// take the worker down.
const MAX_PATH_BYTES: u64 = 256 * 1024 * 1024;

/// Large recordings go one after the other, from the file to the text: several at
/// once could fill the memory.
static LARGE: Semaphore = Semaphore::const_new(1);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Request {
    /// Path of a recording on the machine running the worker.
    #[serde(default)]
    pub path: Option<String>,
    /// The recording itself, base64.
    #[serde(default)]
    pub audio_base64: Option<String>,
    /// Language of the speech, as a BCP-47 tag: it picks the installed model
    /// that writes it, and goes to Whisper or a service as a hint.
    #[serde(default)]
    pub language: Option<String>,
    /// Who the person said yes to, as in `voice::dictation::start`.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Response {
    pub text: String,
    pub segments: Vec<Segment>,
    pub duration_secs: f32,
    pub model: String,
    /// `local`, `whisper_cpp`, `openai`, or `router`.
    pub backend: String,
    /// Language detected from audio by embedded Whisper in automatic mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
}

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    state.refuse_paid_step(ID, &cfg, Side::Listening).await?;
    let cfg = agreed_to(state, cfg, Side::Listening, &req.agreed.into()).await?;
    let bytes = match (req.path.as_deref(), req.audio_base64.as_deref()) {
        (Some(_), Some(_)) => {
            return Err("pass either path or audio_base64, not both".to_string());
        }
        (None, None) => {
            return Err(
                "pass a recording: path (on the worker's host) or audio_base64".to_string(),
            );
        }
        (Some(path), None) => read_path(path).await?,
        (None, Some(b64)) => {
            use base64::Engine;
            let trimmed = b64.trim();
            let encoded_cap = cfg.max_audio_bytes.div_ceil(3) * 4;
            if trimmed.len() > encoded_cap {
                return Err(format!(
                    "audio_base64 is {} characters, more than {} bytes (max_audio_bytes) encode to; pass a path instead",
                    trimmed.len(),
                    cfg.max_audio_bytes
                ));
            }
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(trimmed)
                .map_err(|e| format!("audio_base64 is not valid base64: {e}"))?;
            if decoded.len() > cfg.max_audio_bytes {
                return Err(format!(
                    "audio is {} bytes, over the {}-byte inline cap (max_audio_bytes); pass a path instead",
                    decoded.len(),
                    cfg.max_audio_bytes
                ));
            }
            decoded
        }
    };
    let _turn = match sound_file::is_large(&bytes) {
        true => Some(LARGE.acquire().await.map_err(|e| e.to_string())?),
        false => None,
    };
    let decoded = tokio::task::spawn_blocking(move || sound_file::decode(bytes))
        .await
        .map_err(|e| format!("decode task failed: {e}"))??;
    if decoded.samples.is_empty() {
        return Err("the file holds no audio samples".to_string());
    }
    let (transcript, backend, model) = if cfg.stt.backend == SttBackend::Router {
        let (transcript, model) =
            crate::router::transcribe(&state.iii, &cfg, &decoded.samples, req.language.as_deref())
                .await?;
        (transcript, "router", model)
    } else {
        let cfg = crate::address::with_key(&state.iii, &cfg, Side::Listening).await?;
        state
            .engine
            .transcribe(&cfg, decoded.samples, req.language.as_deref())
            .await?
    };
    Ok(Response {
        text: transcript.text,
        segments: transcript.segments,
        duration_secs: transcript.duration_secs,
        model,
        backend: backend.to_string(),
        detected_language: transcript.detected_language,
    })
}

async fn read_path(path: &str) -> Result<Vec<u8>, String> {
    use tokio::io::AsyncReadExt;
    let resolved = iii_worker_paths::resolve_path(path);
    let file = tokio::fs::File::open(&resolved).await.map_err(|e| {
        format!("`path` cannot be opened: {e}; a relative one starts at the project directory")
    })?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| format!("`path` cannot be read: {e}"))?;
    if !meta.is_file() {
        return Err("`path` is not a file".to_string());
    }
    if meta.len() > MAX_PATH_BYTES {
        return Err(format!(
            "the file is {} bytes, over the {MAX_PATH_BYTES}-byte limit",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PATH_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| format!("`path` cannot be read: {e}"))?;
    if bytes.len() as u64 > MAX_PATH_BYTES {
        return Err(format!(
            "the file grew past the {MAX_PATH_BYTES}-byte limit while it was read"
        ));
    }
    Ok(bytes)
}
