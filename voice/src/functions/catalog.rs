//! `voice::models::*` — the local model catalog and its downloads.

use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AppState;
use crate::events::EventKind;
use crate::models::{self, Progress, ProgressSink};
use crate::whisper_cpp;

pub const LIST_ID: &str = "voice::models::list";
pub const LIST_DESC: &str = "List the speech models the local backend can run, which one is active, \
                             and whether each is installed under models_dir.";

pub const DOWNLOAD_ID: &str = "voice::models::download";
pub const DOWNLOAD_DESC: &str = "Download a local speech model (the active one when id is omitted), \
                                 verifying every file's checksum. Progress arrives as calls of \
                                 voice::on-model-progress.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    /// `streaming_transducer` (live partials), `offline_nemo_transducer`
    /// (second pass), `whisper_ggml` (Whisper weights), or `piper_onnx` (neural TTS).
    pub kind: crate::models::ModelKind,
    pub languages: Vec<String>,
    /// SPDX id of the model weights' license.
    pub license: String,
    /// Who trained the model; CC-BY weights must carry this when redistributed.
    pub author: String,
    /// Model card with the license text and the files' origin.
    pub source: String,
    pub size_bytes: u64,
    pub installed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    /// The model the configuration names.
    pub active: String,
    pub models_dir: String,
    pub models: Vec<ModelEntry>,
    pub whisper_languages: Vec<&'static str>,
    pub custom_models: Vec<CustomModelEntry>,
}

pub async fn list(state: &AppState, _req: ListRequest) -> Result<ListResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let dir = cfg.models_path();
    let custom_paths = cfg.stt.whisper_cpp.custom_models.clone();
    let custom_models = tokio::task::spawn_blocking(move || {
        custom_paths
            .into_iter()
            .map(|path| {
                let size = whisper_cpp::custom_model_size(&path).ok();
                CustomModelEntry::new(path, size)
            })
            .collect()
    })
    .await
    .map_err(|e| format!("Cannot list custom voice models: {e}"))?;
    Ok(ListResponse {
        active: cfg.stt.model.clone(),
        models_dir: dir.to_string_lossy().into_owned(),
        models: models::catalog()
            .iter()
            .map(|m| ModelEntry {
                id: m.id.to_string(),
                name: m.name.to_string(),
                kind: m.kind,
                languages: m.languages.iter().map(|l| l.to_string()).collect(),
                license: m.license.to_string(),
                author: m.author.to_string(),
                source: m.source.to_string(),
                size_bytes: m.size_bytes(),
                installed: m.is_installed(&dir),
            })
            .collect(),
        whisper_languages: (0..=whisper_rs::get_lang_max_id())
            .filter_map(whisper_rs::get_lang_str)
            .collect(),
        custom_models,
    })
}

pub const INSPECT_CUSTOM_ID: &str = "voice::models::inspect_custom";
pub const INSPECT_CUSTOM_DESC: &str = "Check that a custom Whisper model path points to a readable \
                                      GGML file on the worker and return its name and size.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InspectCustomRequest {
    /// Absolute path or path relative to the Compose project directory.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CustomModelEntry {
    pub path: String,
    pub name: String,
    /// Null when the saved path is unavailable or has an invalid header.
    pub size_bytes: Option<u64>,
}

impl CustomModelEntry {
    fn new(path: String, size_bytes: Option<u64>) -> Self {
        let name = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&path)
            .to_owned();
        Self {
            path,
            name,
            size_bytes,
        }
    }
}

pub async fn inspect_custom(
    _state: &AppState,
    request: InspectCustomRequest,
) -> Result<CustomModelEntry, String> {
    tokio::task::spawn_blocking(move || {
        let path = request.path.trim();
        let size = whisper_cpp::custom_model_size(path)?;
        Ok(CustomModelEntry::new(path.to_owned(), Some(size)))
    })
    .await
    .map_err(|e| format!("Cannot check custom voice model: {e}"))?
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DownloadRequest {
    /// Model id from voice::models::list; omit for the active one.
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DownloadResponse {
    pub id: String,
    pub installed: bool,
    /// Bytes written for catalog model files (0 when those files were already present).
    /// Optional accelerator runtimes and alternate weights are excluded.
    pub bytes: u64,
}

pub async fn download(state: &AppState, req: DownloadRequest) -> Result<DownloadResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let id = req.id.unwrap_or_else(|| cfg.stt.model.clone());
    let spec = models::find(&id)
        .ok_or_else(|| format!("unknown model `{id}`; voice::models::list names the choices"))?;
    let dir = cfg.models_path();
    let progress = progress_sink(state);
    let bytes = models::download(spec, &dir, Some(progress.clone())).await?;
    state
        .engine
        .prepare_final_device(spec, &spec.dir(&dir), &progress)
        .await;
    Ok(DownloadResponse {
        id: spec.id.to_string(),
        installed: spec.is_installed(&dir),
        bytes,
    })
}

/// A sink that calls `voice::on-model-progress` with download progress.
pub fn progress_sink(state: &AppState) -> ProgressSink {
    let emitter = state.emitter.clone();
    Arc::new(move |progress: Progress| {
        let emitter = emitter.clone();
        tokio::spawn(async move {
            emitter.emit(EventKind::ModelProgress, &progress).await;
        });
    })
}

pub const REMOVE_ID: &str = "voice::models::remove";
pub const REMOVE_DESC: &str = "Delete a downloaded local model from models_dir. Configured ONNX transcription \
     models may download on use; Whisper and Piper models require an explicit download.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveRequest {
    /// Model id from voice::models::list.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveResponse {
    pub id: String,
    pub removed: bool,
}

pub async fn remove(state: &AppState, req: RemoveRequest) -> Result<RemoveResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let spec = models::find(&req.id).ok_or_else(|| {
        format!(
            "unknown model `{}`; voice::models::list names the choices",
            req.id
        )
    })?;
    let dir = cfg.models_path();
    let removed = spec.is_installed(&dir);
    models::remove(spec, &dir).await?;
    state.engine.invalidate().await;
    Ok(RemoveResponse {
        id: spec.id.to_string(),
        removed,
    })
}
