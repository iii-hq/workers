//! `voice::models::*` — the local model catalog and its downloads.

use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{AppState, choices};
use crate::events::EventKind;
use crate::memory;
use crate::models::{self, ModelSpec, Progress, ProgressSink};
use crate::piper_program::{self, Lack, Program};
use crate::screens;
use crate::whisper_cpp;

pub const LIST_ID: &str = "voice::models::list";
pub const LIST_DESC: &str = "List the speech models the local backend can run, which one is active, \
                             and whether each is installed under models_dir.";

pub const DOWNLOAD_ID: &str = "voice::models::download";
pub const DOWNLOAD_DESC: &str = "Download a local speech model (the active one when id is omitted), \
                                 verifying every file's checksum, with the program that runs it on \
                                 this computer's graphics card, when there is one (faster_bytes in \
                                 voice::models::list), and with the one a Piper voice needs, when the \
                                 engine has none (program_bytes). An agent, `iii call` and other workers say \
                                 id and size, as voice::models::list has it in download_size: it \
                                 is what the person is asked to allow. Progress arrives as calls \
                                 of voice::on-model-progress.";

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
    /// What a download brings besides, for this computer's graphics card, in
    /// bytes. Absent when there is nothing more to bring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faster_bytes: Option<u64>,
    /// What a download of a Piper voice brings besides, in bytes: the program
    /// that reads, when the engine has none. Absent when it is there, or has to
    /// be installed by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_bytes: Option<u64>,
    /// What a download brings now, as `size` of voice::models::download
    /// repeats it. Absent when there is nothing to bring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_size: Option<String>,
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
    let program = Program::of(&cfg);
    let mut entries = Vec::new();
    for spec in models::catalog() {
        let installed = spec.is_installed(&dir);
        let faster_bytes = state.engine.accelerator_bytes(spec, &spec.dir(&dir)).await;
        let program_bytes = match program.lacks(spec) {
            Lack::Download(bytes) => Some(bytes),
            Lack::Nothing | Lack::ByHand(_) => None,
        };
        let bytes = to_bring(spec, installed, [faster_bytes, program_bytes]);
        entries.push(ModelEntry {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            kind: spec.kind,
            languages: spec.languages.iter().map(|l| l.to_string()).collect(),
            license: spec.license.to_string(),
            author: spec.author.to_string(),
            source: spec.source.to_string(),
            size_bytes: spec.size_bytes(),
            installed,
            faster_bytes,
            program_bytes,
            download_size: (bytes > 0).then(|| memory::said(bytes)),
        });
    }
    Ok(ListResponse {
        active: cfg.stt.model.clone(),
        models_dir: dir.to_string_lossy().into_owned(),
        models: entries,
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

const UNKNOWN_MODEL: &str = "`id` is not a model; voice::models::list names the choices";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DownloadRequest {
    /// Model id from voice::models::list. Only the person's own screens omit
    /// it, for the active one.
    #[serde(default)]
    pub id: Option<String>,
    /// The size of the download, as `78 MB`: download_size of
    /// voice::models::list. Everybody but the person's own screens says it,
    /// and another size is refused.
    #[serde(default)]
    pub size: Option<String>,
}

/// The bytes a download of `spec` brings.
fn to_bring(spec: &ModelSpec, installed: bool, besides: [Option<u64>; 2]) -> u64 {
    let model = if installed { 0 } else { spec.size_bytes() };
    model + besides.iter().flatten().sum::<u64>()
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
    let id = req.id.as_deref().unwrap_or(&cfg.stt.model);
    let spec = models::find(id).ok_or(UNKNOWN_MODEL)?;
    let dir = cfg.models_path();
    if !screens::is_calling(&state.iii).await {
        let faster_bytes = state.engine.accelerator_bytes(spec, &spec.dir(&dir)).await;
        let besides = [faster_bytes, piper_program::bytes_for(&cfg, spec)];
        let bytes = to_bring(spec, spec.is_installed(&dir), besides);
        if bytes > 0 {
            // Without the id the question would not name the model.
            let size = req.id.as_ref().and(req.size.as_deref());
            screens::size_was_said(size, spec, bytes, Some(spec.id))?;
        }
    }
    let progress = progress_sink(state);
    let bytes = state.engine.install(spec, &cfg, &progress).await?;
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
pub const REMOVE_DESC: &str = "Delete a downloaded local model from models_dir. Nothing downloads it again by \
     itself: voice::models::download or voice::choices::set does, when somebody asks.";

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
    let spec = models::find(&req.id).ok_or(UNKNOWN_MODEL)?;
    let dir = cfg.models_path();
    let removed = spec.is_installed(&dir);
    models::remove(spec, &dir).await?;
    state.engine.invalidate().await;
    if removed {
        // Another screen still draws it as there.
        choices::say_options(&state.emitter).await;
    }
    Ok(RemoveResponse {
        id: spec.id.to_string(),
        removed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_download_weighs_has_the_part_for_the_graphics_card() {
        let spec = models::find("whisper-tiny").unwrap();
        let own = spec.size_bytes();
        for (installed, besides, weighs) in [
            (false, [None, None], own),
            (false, [Some(300), None], own + 300),
            (true, [Some(300), None], 300),
            (true, [None, Some(26)], 26),
            (false, [None, Some(26)], own + 26),
            (true, [None, None], 0),
        ] {
            assert_eq!(to_bring(spec, installed, besides), weighs);
        }
    }
}
