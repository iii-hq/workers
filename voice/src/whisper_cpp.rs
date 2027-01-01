//! In-memory whisper.cpp inference and compatibility with external commands.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio::process::Command;
use tokio::sync::Semaphore;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::config::{WhisperDevice, WorkerConfig};
use crate::engine::{Segment, Transcript, join_segments};
use crate::memory::Clock;
use crate::models::{self, ModelKind};
use crate::utterance::is_steady;

const GGML_FILE_MAGIC: u32 = 0x6767_6d6c;
// Vulkan registration mutates ggml's process-wide backend registry.
static EMBEDDED_INFERENCE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(1)));

pub(crate) struct Runtime {
    cli_inference: Arc<Semaphore>,
    loaded: Arc<Mutex<Option<LoadedModel>>>,
    /// When a transcription last began or ended.
    used: Arc<Clock>,
}

struct LoadedModel {
    file: ModelFile,
    preference: WhisperDevice,
    device: ComputeDevice,
    context: Arc<WhisperContext>,
    state: Option<WhisperState>,
    state_initialized: bool,
    load_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComputeDevice {
    Cpu,
    #[cfg(any(voice_whisper_vulkan, target_os = "macos"))]
    Gpu(i32),
}

impl ComputeDevice {
    fn label(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            #[cfg(voice_whisper_vulkan)]
            Self::Gpu(_) => "vulkan",
            #[cfg(target_os = "macos")]
            Self::Gpu(_) => "metal",
        }
    }

    fn is_gpu(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ModelFile {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Default)]
pub(crate) struct Readiness {
    pub installed: bool,
    pub load_ms: Option<u64>,
    pub device: Option<&'static str>,
    pub problem: Option<String>,
}

struct Cancellation {
    deadline: Instant,
    cancelled: AtomicBool,
}

impl Cancellation {
    fn should_abort(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || Instant::now() >= self.deadline
    }
}

/// Notes the end of a transcription, however it ends.
struct Used(Arc<Clock>);

impl Drop for Used {
    fn drop(&mut self) {
        self.0.touch();
    }
}

struct CancelOnDrop(Arc<Cancellation>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Runtime {
    pub(crate) fn new() -> Self {
        Self {
            cli_inference: Arc::new(Semaphore::new(1)),
            loaded: Arc::new(Mutex::new(None)),
            used: Arc::default(),
        }
    }

    /// The model in memory: its id, or the name of a file of the person's own.
    pub(crate) fn in_memory(&self) -> Option<String> {
        let loaded = self.loaded.lock().ok()?;
        let file = loaded.as_ref()?.file.path.file_name()?.to_str()?.to_owned();
        let known = models::catalog()
            .iter()
            .find(|spec| spec.kind == ModelKind::WhisperGgml && spec.files[0].name == file);
        Some(known.map_or(file, |spec| spec.id.to_owned()))
    }

    /// Free the weights when nobody used them for `after`. A transcription on
    /// its way holds the slot, and keeps them.
    pub(crate) async fn unload_idle(&self, after: Duration) -> Option<String> {
        let _slot = EMBEDDED_INFERENCE.clone().try_acquire_owned().ok()?;
        let idle = self.used.idle(after);
        let model = self.in_memory().filter(|_| idle)?;
        let loaded = self.loaded.lock().ok()?.take();
        // Freeing hundreds of megabytes takes a moment.
        let _ = tokio::task::spawn_blocking(move || drop(loaded)).await;
        Some(model)
    }

    pub(crate) async fn readiness(&self, cfg: &WorkerConfig) -> Readiness {
        let cfg = cfg.clone();
        let loaded = self.loaded.clone();
        tokio::task::spawn_blocking(move || {
            let command = external_command(&cfg);
            let file = check_model(&cfg);
            let active_model = file.as_ref().ok().and_then(|file| {
                if command.is_some() {
                    return None;
                }
                loaded
                    .lock()
                    .ok()?
                    .as_ref()
                    .filter(|model| {
                        model.file == *file && model.preference == cfg.stt.whisper_cpp.device
                    })
                    .map(|model| {
                        (
                            model.load_ms,
                            model.state_initialized.then(|| model.device.label()),
                        )
                    })
            });
            Readiness {
                installed: file.is_ok(),
                load_ms: active_model.map(|(load_ms, _)| load_ms),
                device: active_model.and_then(|(_, device)| device),
                problem: file.err().or_else(|| match command {
                    Some(name) => resolve_command(name).err(),
                    None => check_embedded_cpu().err().map(str::to_owned),
                }),
            }
        })
        .await
        .unwrap_or_else(|e| Readiness {
            problem: Some(format!("Whisper readiness check failed: {e}")),
            ..Readiness::default()
        })
    }

    /// Load the embedded model ahead of a transcription. One that is on its way
    /// loads it by itself, and a program of the person's own loads its own.
    pub(crate) async fn prepare(&self, cfg: &WorkerConfig) -> Result<(), String> {
        if external_command(cfg).is_some() {
            return Ok(());
        }
        let Ok(permit) = EMBEDDED_INFERENCE.clone().try_acquire_owned() else {
            return Ok(());
        };
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(cfg.stt.whisper_cpp.timeout_secs))
            .ok_or_else(|| "stt.whisper_cpp.timeout_secs is too large".to_string())?;
        let (cfg, loaded, used) = (cfg.clone(), self.loaded.clone(), self.used.clone());
        used.touch();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _used = Used(used);
            check_embedded_cpu()?;
            let file = check_model(&cfg)?;
            let cancellation = Cancellation {
                deadline,
                cancelled: AtomicBool::new(false),
            };
            let device = cfg.stt.whisper_cpp.device;
            let (_, state) = prepare_model(&loaded, file, device, &cancellation)?;
            save_state(&loaded, state)
        })
        .await
        .map_err(|e| format!("Whisper task failed: {e}"))?
    }

    /// Transcribe normalized samples through the selected runtime. The deadline
    /// includes time spent waiting for the inference slot.
    pub(crate) async fn transcribe(
        &self,
        cfg: &WorkerConfig,
        samples: Vec<f32>,
        language: Option<&str>,
    ) -> Result<Transcript, String> {
        let language = language
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| cfg.stt.whisper_cpp.language.trim());
        let language = if language.is_empty() {
            "auto"
        } else {
            language
        };
        let timeout_secs = cfg.stt.whisper_cpp.timeout_secs;
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(timeout_secs))
            .ok_or_else(|| "stt.whisper_cpp.timeout_secs is too large".to_string())?;
        let timeout_error = move || format!("whisper.cpp timed out after {timeout_secs} seconds");
        let cancel = CancelOnDrop(Arc::new(Cancellation {
            deadline,
            cancelled: AtomicBool::new(false),
        }));
        let external = external_command(cfg).is_some();
        tokio::time::timeout_at(deadline.into(), async {
            let inference = if external {
                &self.cli_inference
            } else {
                &EMBEDDED_INFERENCE
            };
            let permit = inference
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| e.to_string())?;
            let check_cfg = cfg.clone();
            let cancellation = cancel.0.clone();
            if external {
                let (model, command) = tokio::task::spawn_blocking(move || {
                    Ok::<_, String>((
                        check_model(&check_cfg)?.path,
                        resolve_command(&check_cfg.stt.whisper_cpp.command)?,
                    ))
                })
                .await
                .map_err(|e| format!("Whisper readiness check failed: {e}"))??;
                let _permit = permit;
                return transcribe_cli(cfg, &samples, language, &command, &model).await;
            }
            let loaded = self.loaded.clone();
            let used = self.used.clone();
            used.touch();
            let language = language.to_owned();
            tokio::task::spawn_blocking(move || {
                // Keep the slot until native code returns, even if the caller times out.
                let _permit = permit;
                let _used = Used(used);
                if cancellation.should_abort() {
                    return Err(timeout_error());
                }
                check_embedded_cpu()?;
                let file = check_model(&check_cfg)?;
                let prepared = prepare_model(
                    &loaded,
                    file,
                    check_cfg.stt.whisper_cpp.device,
                    &cancellation,
                );
                if cancellation.should_abort() {
                    if let Ok((_, state)) = prepared {
                        save_state(&loaded, state)?;
                    }
                    return Err(timeout_error());
                }
                let (context, mut state) = prepared?;
                let result = transcribe_embedded(
                    &context,
                    &mut state,
                    &samples,
                    &language,
                    check_cfg.stt.num_threads,
                    &cancellation,
                );
                // A failed or aborted native call can leave partially updated
                // buffers. Keep the weights, and create a fresh state next time.
                if result.is_ok() {
                    save_state(&loaded, state)?;
                }
                if cancellation.should_abort() {
                    return Err(timeout_error());
                }
                result
            })
            .await
            .map_err(|e| format!("Whisper task failed: {e}"))?
        })
        .await
        .map_err(|_| timeout_error())?
    }
}

fn external_command(cfg: &WorkerConfig) -> Option<&str> {
    let command = cfg.stt.whisper_cpp.command.trim();
    (!matches!(command, "" | "whisper-cli")).then_some(command)
}

fn resolve_command(command: &str) -> Result<PathBuf, String> {
    command_path(command).ok_or_else(|| {
        format!(
            "whisper.cpp command `{}` was not found; set an executable path or clear stt.whisper_cpp.command to use embedded Whisper",
            command.trim()
        )
    })
}

/// Resolve the configured command exactly as process spawning will: explicit
/// paths use the worker path resolver, while bare names are searched on PATH.
pub fn command_path(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let path = Path::new(command);
    if path.is_absolute() || path.components().count() > 1 {
        return which::which(iii_worker_paths::resolve_path(command)).ok();
    }
    which::which(command).ok()
}

/// Whether a Whisper model can run here, with the program set or the one that
/// comes with this worker.
pub(crate) fn runs(cfg: &WorkerConfig) -> bool {
    match external_command(cfg) {
        Some(name) => resolve_command(name).is_ok(),
        None => check_embedded_cpu().is_ok(),
    }
}

/// Resolve a catalog GGML id under models_dir, or preserve a custom model path.
pub fn model_path(cfg: &WorkerConfig) -> PathBuf {
    let configured = cfg.stt.whisper_cpp.model.trim();
    if let Some(spec) = models::find(configured).filter(|s| s.kind == ModelKind::WhisperGgml) {
        return spec.dir(&cfg.models_path()).join(spec.files[0].name);
    }
    iii_worker_paths::resolve_path(configured)
}

/// Catalog weights must be complete; custom paths remain user-managed.
fn model_installed(cfg: &WorkerConfig) -> bool {
    if let Some(spec) =
        models::find(cfg.stt.whisper_cpp.model.trim()).filter(|s| s.kind == ModelKind::WhisperGgml)
    {
        return spec.is_installed(&cfg.models_path());
    }
    model_path(cfg).is_file()
}

fn check_model(cfg: &WorkerConfig) -> Result<ModelFile, String> {
    let path = model_path(cfg);
    if !model_installed(cfg) {
        return Err(model_error(&path, "is missing or incomplete"));
    }
    read_model_file(path, external_command(cfg).is_none())
}

pub(crate) fn custom_model_size(configured: &str) -> Result<u64, String> {
    if configured.is_empty() || models::find(configured).is_some() {
        return Err("Enter the path to a Whisper GGML model file on the worker".to_string());
    }
    let path = iii_worker_paths::resolve_path(configured);
    // The path came with the call, and an error does not repeat it.
    let shown = path.display().to_string();
    let size = if path.is_file() {
        read_model_file(path, true).map(|model| model.len)
    } else {
        Err(model_error(&path, "is missing or is not a file"))
    };
    size.map_err(|error| error.replace(&shown, "path"))
}

fn read_model_file(path: PathBuf, require_ggml: bool) -> Result<ModelFile, String> {
    let mut file = std::fs::File::open(&path)
        .map_err(|e| model_error(&path, &format!("cannot be opened ({e})")))?;
    let metadata = file
        .metadata()
        .map_err(|e| model_error(&path, &format!("cannot be read ({e})")))?;
    if require_ggml {
        let mut magic = [0; 4];
        file.read_exact(&mut magic)
            .map_err(|e| model_error(&path, &format!("cannot be read ({e})")))?;
        if u32::from_le_bytes(magic) != GGML_FILE_MAGIC {
            return Err(model_error(&path, "has an invalid GGML header"));
        }
    }
    Ok(ModelFile {
        path,
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn model_error(path: &Path, problem: &str) -> String {
    format!(
        "whisper.cpp model `{}` {problem}; download the model again on the Voice page or set stt.whisper_cpp.model to a readable Whisper GGML file",
        path.display()
    )
}

fn prepare_model(
    loaded: &Mutex<Option<LoadedModel>>,
    file: ModelFile,
    preference: WhisperDevice,
    cancellation: &Cancellation,
) -> Result<(Arc<WhisperContext>, WhisperState), String> {
    let cached = loaded
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .filter(|model| model.file == file && model.preference == preference)
        .map(|model| (model.context.clone(), model.device, model.state.take()));
    let device = match cached {
        Some((context, _, Some(state))) => return Ok((context, state)),
        Some((_, device, None)) => device,
        None => {
            whisper_rs::install_logging_hooks();
            let device = preferred_device(preference);
            if preference == WhisperDevice::Auto && !device.is_gpu() {
                tracing::debug!("No supported Whisper GPU found; using CPU");
            }
            device
        }
    };
    let initialize = |device| {
        let context = load_model(loaded, &file, preference, device, cancellation)?;
        // Keep the completed context even when the caller timed out in the load.
        if cancellation.should_abort() {
            return Err("Whisper inference cancelled".to_string());
        }
        let state = context
            .create_state()
            .map_err(|e| format!("create Whisper state: {e}"))?;
        if let Some(model) = loaded.lock().map_err(|e| e.to_string())?.as_mut() {
            model.state_initialized = true;
        }
        Ok((context, state))
    };
    match initialize(device) {
        Err(e) if device.is_gpu() && !cancellation.should_abort() => {
            tracing::warn!(error = %e, "Whisper GPU initialization failed, retrying on CPU");
            initialize(ComputeDevice::Cpu)
        }
        result => result,
    }
}

fn save_state(loaded: &Mutex<Option<LoadedModel>>, state: WhisperState) -> Result<(), String> {
    if let Some(model) = loaded.lock().map_err(|e| e.to_string())?.as_mut() {
        model.state = Some(state);
    }
    Ok(())
}

fn load_model(
    loaded: &Mutex<Option<LoadedModel>>,
    file: &ModelFile,
    preference: WhisperDevice,
    device: ComputeDevice,
    cancellation: &Cancellation,
) -> Result<Arc<WhisperContext>, String> {
    let mut slot = loaded.lock().map_err(|e| e.to_string())?;
    if let Some(model) = slot.as_ref().filter(|model| {
        model.file == *file && model.preference == preference && model.device == device
    }) {
        return Ok(model.context.clone());
    }
    if cancellation.should_abort() {
        return Err("Whisper inference cancelled".to_string());
    }
    // Drop old weights before loading another model.
    *slot = None;
    drop(slot);
    let started = Instant::now();
    let mut params = WhisperContextParameters::default();
    params.use_gpu(device.is_gpu());
    #[cfg(any(voice_whisper_vulkan, target_os = "macos"))]
    if let ComputeDevice::Gpu(index) = device {
        params.gpu_device(index);
    }
    let context = WhisperContext::new_with_params(&file.path, params)
        .map(Arc::new)
        .map_err(|e| model_error(&file.path, &format!("could not be loaded ({e})")))?;
    *loaded.lock().map_err(|e| e.to_string())? = Some(LoadedModel {
        file: file.clone(),
        preference,
        device,
        context: context.clone(),
        state: None,
        state_initialized: false,
        load_ms: started.elapsed().as_millis() as u64,
    });
    Ok(context)
}

#[cfg(any(voice_whisper_vulkan, target_os = "macos"))]
fn preferred_device(preference: WhisperDevice) -> ComputeDevice {
    use whisper_rs_sys as sys;

    if preference == WhisperDevice::Cpu {
        return ComputeDevice::Cpu;
    }
    #[cfg(voice_whisper_vulkan)]
    let backend_name = c"Vulkan";
    #[cfg(target_os = "macos")]
    let backend_name = c"Metal";
    // SAFETY: The registry owns these devices and their names. The runtime
    // serializes model loads and keeps the registry alive for the process.
    let index = unsafe {
        #[cfg(voice_whisper_vulkan)]
        {
            unsafe extern "C" {
                fn voice_whisper_register_vulkan();
            }
            voice_whisper_register_vulkan();
        }
        (0..sys::ggml_backend_dev_count())
            .map(|index| sys::ggml_backend_dev_get(index))
            .filter(|&device| {
                matches!(
                    sys::ggml_backend_dev_type(device),
                    sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU
                        | sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU
                )
            })
            .position(|device| {
                let backend = sys::ggml_backend_dev_backend_reg(device);
                if backend.is_null()
                    || std::ffi::CStr::from_ptr(sys::ggml_backend_reg_name(backend)) != backend_name
                {
                    return false;
                }
                #[cfg(target_os = "macos")]
                {
                    // The Metal registry can expose a device even without a usable
                    // command queue. Probe it before reporting Metal to callers.
                    let probe = sys::ggml_backend_dev_init(device, std::ptr::null());
                    if probe.is_null() {
                        return false;
                    }
                    sys::ggml_backend_free(probe);
                }
                true
            })
            .and_then(|index| i32::try_from(index).ok())
    };
    index.map_or(ComputeDevice::Cpu, ComputeDevice::Gpu)
}

#[cfg(not(any(voice_whisper_vulkan, target_os = "macos")))]
fn preferred_device(_: WhisperDevice) -> ComputeDevice {
    ComputeDevice::Cpu
}

#[cfg(all(voice_accelerator, voice_whisper_vulkan))]
pub(crate) fn vulkan_device_available() -> bool {
    preferred_device(WhisperDevice::Auto).is_gpu()
}

pub(crate) fn check_embedded_cpu() -> Result<(), &'static str> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if !(std::is_x86_feature_detected!("avx")
        && std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("fma")
        && std::is_x86_feature_detected!("f16c")
        && std::is_x86_feature_detected!("bmi2")
        && std::is_x86_feature_detected!("sse4.2"))
    {
        return Err(
            "embedded Whisper requires AVX, AVX2, FMA, F16C, BMI2, and SSE4.2 on Linux x86-64. Configure an external Whisper command built for this CPU.",
        );
    }
    Ok(())
}

/// A noise this long is steady or it isn't; a word alone may be.
const LONG_NOISE: usize = TARGET_SAMPLE_RATE as usize * 3;

/// What Whisper heard where nobody spoke: a steady noise, for which it makes a
/// sentence up ("Thank you for watching!").
fn nothing_said(samples: &[f32]) -> Option<Transcript> {
    let is_noise = samples.len() >= LONG_NOISE && is_steady(samples);
    is_noise.then(|| Transcript {
        text: String::new(),
        segments: Vec::new(),
        duration_secs: samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
        detected_language: None,
    })
}

/// Whether somebody said `text`, by how sure Whisper itself is that nobody
/// spoke there. Speech under a louder hiss gives 0.58 at most, and the hiss
/// alone 0.65 at least. With a language named whisper.cpp does not know and
/// gives 0.
fn is_said(text: &str, nobody_speaks: f32) -> bool {
    !text.trim().is_empty() && nobody_speaks <= 0.6
}

/// The words of a transcript, without what Whisper writes of a sound that is
/// none: "[BLANK_AUDIO]", "[Music]", "(door closes)".
pub fn words_said(transcript: Transcript) -> String {
    let is_a_sound = |segment: &Segment| {
        [('[', ']'), ('(', ')')].iter().any(|(opens, closes)| {
            let text = segment.text.trim().trim_end_matches('.');
            let inside = text
                .strip_prefix(*opens)
                .and_then(|text| text.strip_suffix(*closes));
            inside.is_some_and(|inside| !inside.contains(*closes))
        })
    };
    let mut segments = transcript.segments;
    segments.retain(|segment| !is_a_sound(segment));
    join_segments(&segments)
}

unsafe extern "C" fn abort_inference(data: *mut c_void) -> bool {
    // SAFETY: transcribe_embedded passes a shared Cancellation reference
    // that stays live until Whisper returns.
    unsafe { &*data.cast::<Cancellation>() }.should_abort()
}

fn transcribe_embedded(
    context: &WhisperContext,
    state: &mut WhisperState,
    samples: &[f32],
    language: &str,
    num_threads: usize,
    cancellation: &Cancellation,
) -> Result<Transcript, String> {
    let detect = context.is_multilingual() && language == "auto";
    let mut params = decoder_params(if detect {
        "auto"
    } else if language == "auto" {
        "en"
    } else {
        language
    })?;
    params.set_n_threads(i32::try_from(num_threads).map_err(|_| "stt.num_threads is too large")?);
    // The buffers are reused across requests. Clear the previous prompt history.
    params.set_no_context(true);
    // SAFETY: full() is synchronous. The callback only reads the shared
    // Cancellation and the pointer stays valid for the entire native call.
    unsafe {
        params.set_abort_callback(Some(abort_inference));
        params.set_abort_callback_user_data(std::ptr::from_ref(cancellation).cast_mut().cast());
    }
    if cancellation.should_abort() {
        return Err("Whisper inference cancelled".to_string());
    }
    if let Some(nothing) = nothing_said(samples) {
        return Ok(nothing);
    }
    state
        .full(params, samples)
        .map_err(|e| format!("run Whisper inference: {e}"))?;
    let mut segments = Vec::new();
    for segment in state.as_iter() {
        let text = segment
            .to_str_lossy()
            .map_err(|e| format!("read Whisper segment: {e}"))?;
        let text = text.trim();
        if is_said(text, segment.no_speech_probability()) {
            segments.push(Segment {
                segment: segments.len() as u32,
                text: text.to_owned(),
                start_secs: Some(segment.start_timestamp() as f32 / 100.0),
                end_secs: Some(segment.end_timestamp() as f32 / 100.0),
            });
        }
    }
    Ok(Transcript {
        text: join_segments(&segments),
        segments,
        duration_secs: samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
        detected_language: if detect {
            whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_owned)
        } else {
            None
        },
    })
}

const UNKNOWN_LANGUAGE: &str = "Whisper does not support this language; pass a code such as `pt`";

fn decoder_params(language: &str) -> Result<FullParams<'static, 'static>, String> {
    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: 5,
        patience: -1.0,
    });
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_print_special(false);
    if language == "auto" {
        // A null language detects and transcribes. set_detect_language(true)
        // would return immediately after detection.
        params.set_language(None);
    } else if language != "en" {
        // whisper-rs 0.16 leaves the language CString allocated. Reuse one
        // parameter template per canonical language to bound these allocations.
        static BY_LANGUAGE: LazyLock<Mutex<HashMap<i32, FullParams<'static, 'static>>>> =
            LazyLock::new(|| Mutex::new(HashMap::new()));
        let id = (!language.contains('\0'))
            .then(|| whisper_rs::get_lang_id(language))
            .flatten()
            .ok_or(UNKNOWN_LANGUAGE)?;
        let code = whisper_rs::get_lang_str(id).ok_or(UNKNOWN_LANGUAGE)?;
        let mut by_language = BY_LANGUAGE.lock().map_err(|e| e.to_string())?;
        params = by_language
            .entry(id)
            .or_insert_with(|| {
                params.set_language(Some(code));
                params
            })
            .clone();
    }
    Ok(params)
}

/// Transcribe normalized samples with an explicitly configured process.
async fn transcribe_cli(
    cfg: &WorkerConfig,
    samples: &[f32],
    language: &str,
    command: &Path,
    model: &Path,
) -> Result<Transcript, String> {
    if let Some(nothing) = nothing_said(samples) {
        return Ok(nothing);
    }
    let wav = audio::encode_wav(samples, TARGET_SAMPLE_RATE)?;
    let duration_secs = samples.len() as f32 / TARGET_SAMPLE_RATE as f32;
    let temp = tempfile::Builder::new()
        .prefix("iii-voice-whisper-")
        .tempdir()
        .map_err(|e| format!("create whisper.cpp temporary directory: {e}"))?;
    let input = temp.path().join("audio.wav");
    let output_prefix = temp.path().join("transcript");
    tokio::fs::write(&input, wav)
        .await
        .map_err(|e| format!("write whisper.cpp input: {e}"))?;

    let mut process = Command::new(command);
    process
        .arg("--model")
        .arg(model)
        .arg("--file")
        .arg(&input)
        .arg("--output-json")
        .arg("--output-file")
        .arg(&output_prefix)
        .arg("--no-prints")
        .arg("--threads")
        .arg(cfg.stt.num_threads.to_string())
        .arg("--language")
        .arg(language)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let output = process
        .output()
        .await
        .map_err(|e| format!("start {}: {e}", command.display()))?;
    if !output.status.success() {
        return Err(format!(
            "whisper.cpp exited with {}: {}",
            output.status,
            crate::refusal::printed(
                &output.stderr,
                &[language],
                &command.to_string_lossy(),
                &format!(
                    "the language and stt.whisper_cpp.model (`{}`)",
                    model.display()
                ),
            )
        ));
    }

    let output_path = output_prefix.with_extension("json");
    let body = tokio::fs::read_to_string(&output_path)
        .await
        .map_err(|e| format!("read whisper.cpp output {}: {e}", output_path.display()))?;
    parse_output(&body, duration_secs)
}

fn parse_output(body: &str, duration_secs: f32) -> Result<Transcript, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("whisper.cpp returned invalid JSON: {e}"))?;
    let items = value
        .get("transcription")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "whisper.cpp output has no `transcription` array".to_string())?;
    let mut segments = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let offsets = item.get("offsets");
        let start_secs = offsets
            .and_then(|value| value.get("from"))
            .and_then(serde_json::Value::as_f64)
            .map(|millis| millis as f32 / 1000.0);
        let end_secs = offsets
            .and_then(|value| value.get("to"))
            .and_then(serde_json::Value::as_f64)
            .map(|millis| millis as f32 / 1000.0);
        segments.push(Segment {
            segment: segments.len() as u32,
            text,
            start_secs,
            end_secs,
        });
    }
    Ok(Transcript {
        text: join_segments(&segments),
        segments,
        duration_secs,
        detected_language: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisper_may_say_that_nobody_said_its_sentence() {
        assert!(is_said("Thank you for watching.", 0.58));
        assert!(!is_said("Thank you for watching.", 0.65));
        assert!(!is_said(" ", 0.0));
    }

    #[test]
    fn catalog_model_resolves_under_configured_models_directory() {
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = WorkerConfig {
            models_dir: temp.path().to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        cfg.stt.whisper_cpp.model = "whisper-tiny".into();
        assert_eq!(
            model_path(&cfg),
            temp.path().join("whisper-tiny/ggml-tiny.bin")
        );
        assert!(!model_installed(&cfg));
        std::fs::create_dir_all(model_path(&cfg).parent().unwrap()).unwrap();
        let file = std::fs::File::create(model_path(&cfg)).unwrap();
        file.set_len(1).unwrap();
        assert!(!model_installed(&cfg));
        file.set_len(models::find("whisper-tiny").unwrap().files[0].size_bytes)
            .unwrap();
        assert!(model_installed(&cfg));
    }

    #[test]
    fn custom_model_path_is_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let custom = temp.path().join("custom.bin");
        std::fs::write(&custom, b"user managed").unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.whisper_cpp.model = custom.to_string_lossy().into_owned();
        assert_eq!(model_path(&cfg), custom);
        assert!(model_installed(&cfg));
    }

    #[test]
    fn stock_and_empty_commands_select_embedded_whisper() {
        let mut cfg = WorkerConfig::default();
        for command in ["", "whisper-cli", " whisper-cli "] {
            cfg.stt.whisper_cpp.command = command.into();
            assert_eq!(external_command(&cfg), None);
        }
        for command in ["./whisper-cli", "/opt/whisper-cli", "custom-whisper"] {
            cfg.stt.whisper_cpp.command = command.into();
            assert_eq!(external_command(&cfg), Some(command));
        }
    }

    #[tokio::test]
    async fn readiness_reports_missing_and_corrupt_models() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("custom.bin");
        let mut cfg = WorkerConfig::default();
        cfg.stt.whisper_cpp.model = path.to_string_lossy().into_owned();
        let runtime = Runtime::new();

        let missing = runtime.readiness(&cfg).await;
        assert!(!missing.installed);
        assert!(missing.problem.unwrap().contains("missing or incomplete"));

        std::fs::write(&path, b"invalid weights").unwrap();
        let corrupt = runtime.readiness(&cfg).await;
        assert!(!corrupt.installed);
        let error = corrupt.problem.unwrap();
        assert!(error.contains("invalid GGML header"));
        assert!(error.contains("download the model again"));
    }

    #[tokio::test]
    async fn waiting_for_whisper_respects_the_transcription_timeout() {
        let runtime = Runtime::new();
        let _busy = EMBEDDED_INFERENCE.acquire().await.unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.whisper_cpp.timeout_secs = 1;
        let error = runtime
            .transcribe(&cfg, vec![0.0; 1600], None)
            .await
            .unwrap_err();
        assert_eq!(error, "whisper.cpp timed out after 1 seconds");
    }

    #[tokio::test]
    async fn a_completed_model_load_survives_cancellation_before_state_creation() {
        let Some(dir) = std::env::var_os("VOICE_TEST_WHISPER_MODELS_DIR") else {
            return;
        };
        check_embedded_cpu().unwrap();
        let mut cfg = WorkerConfig {
            models_dir: dir.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        cfg.stt.whisper_cpp.model = "whisper-tiny".into();
        let file = check_model(&cfg).unwrap();
        let _permit = EMBEDDED_INFERENCE.acquire().await.unwrap();
        let loaded = Mutex::new(None);
        let cancellation = Cancellation {
            deadline: Instant::now() + Duration::from_secs(60),
            cancelled: AtomicBool::new(false),
        };
        whisper_rs::install_logging_hooks();
        let context = load_model(
            &loaded,
            &file,
            WhisperDevice::Cpu,
            ComputeDevice::Cpu,
            &cancellation,
        )
        .unwrap();

        cancellation.cancelled.store(true, Ordering::Relaxed);
        assert!(prepare_model(&loaded, file, WhisperDevice::Cpu, &cancellation).is_err());
        let slot = loaded.lock().unwrap();
        assert!(Arc::ptr_eq(&slot.as_ref().unwrap().context, &context));
        assert!(slot.as_ref().unwrap().state.is_none());
    }

    #[cfg(all(target_os = "windows", voice_whisper_vulkan))]
    #[tokio::test]
    async fn missing_gpu_at_state_init_reloads_on_cpu() {
        let _permit = EMBEDDED_INFERENCE.acquire().await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("empty whisper model.bin");
        // whisper.cpp accepts a GGML header with no weights for initialization tests.
        let header: [u32; 15] = [
            GGML_FILE_MAGIC,
            128,
            32,
            32,
            1,
            4,
            128,
            32,
            1,
            4,
            80,
            1,
            0,
            0,
            0,
        ];
        std::fs::write(
            &path,
            header
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let file = read_model_file(path.clone(), true).unwrap();
        let runtime = Runtime::new();
        let cancellation = Cancellation {
            deadline: Instant::now() + Duration::from_secs(60),
            cancelled: AtomicBool::new(false),
        };
        // Simulate an auto-selected device that isn't available when creating the state.
        load_model(
            &runtime.loaded,
            &file,
            WhisperDevice::Auto,
            ComputeDevice::Gpu(i32::MAX),
            &cancellation,
        )
        .unwrap();
        let _initialized =
            prepare_model(&runtime.loaded, file, WhisperDevice::Auto, &cancellation).unwrap();
        let mut cfg = WorkerConfig::default();
        cfg.stt.whisper_cpp.model = path.to_string_lossy().into_owned();
        assert_eq!(runtime.readiness(&cfg).await.device, Some("cpu"));
    }

    #[test]
    fn native_callback_checks_deadline_and_caller_cancellation() {
        let cancel = CancelOnDrop(Arc::new(Cancellation {
            deadline: Instant::now() + Duration::from_secs(60),
            cancelled: AtomicBool::new(false),
        }));
        let state = cancel.0.clone();
        let expired = Cancellation {
            deadline: Instant::now(),
            cancelled: AtomicBool::new(false),
        };
        // SAFETY: Both cancellation values stay in scope across the calls.
        unsafe {
            let data = std::ptr::from_ref(state.as_ref()).cast_mut().cast();
            assert!(!abort_inference(data));
            drop(cancel);
            assert!(abort_inference(data));
            assert!(abort_inference(
                std::ptr::from_ref(&expired).cast_mut().cast()
            ));
        }
    }

    #[test]
    fn parse_output_preserves_whisper_cpp_segments() {
        let body = r#"{
            "result": {"language": "pt"},
            "transcription": [
                {"offsets": {"from": 0, "to": 1250}, "text": " Olá mundo."},
                {"offsets": {"from": 1250, "to": 2500}, "text": " Tudo bem?"}
            ]
        }"#;
        let actual = parse_output(body, 2.5).expect("valid whisper.cpp output");
        let expected = Transcript {
            text: "Olá mundo. Tudo bem?".to_string(),
            segments: vec![
                Segment {
                    segment: 0,
                    text: "Olá mundo.".to_string(),
                    start_secs: Some(0.0),
                    end_secs: Some(1.25),
                },
                Segment {
                    segment: 1,
                    text: "Tudo bem?".to_string(),
                    start_secs: Some(1.25),
                    end_secs: Some(2.5),
                },
            ],
            duration_secs: 2.5,
            detected_language: None,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn a_sound_that_is_no_word_is_not_said() {
        let of = |texts: &[&str]| {
            let segment = |text: &&str| Segment {
                segment: 0,
                text: text.to_string(),
                start_secs: None,
                end_secs: None,
            };
            words_said(Transcript {
                text: texts.join(" "),
                segments: texts.iter().map(segment).collect(),
                duration_secs: 1.0,
                detected_language: None,
            })
        };
        assert_eq!(of(&["[BLANK_AUDIO]"]), "");
        assert_eq!(
            of(&["[Music]", "Yes, go ahead.", "(music)."]),
            "Yes, go ahead."
        );
        assert_eq!(of(&["[a] and [b]", "f(x)"]), "[a] and [b] f(x)");
    }

    #[test]
    fn parse_output_rejects_an_unrelated_json_document() {
        let error = parse_output(r#"{"result": {"language": "pt"}}"#, 1.0)
            .expect_err("missing transcription must fail");
        assert_eq!(error, "whisper.cpp output has no `transcription` array");
    }

    #[cfg(unix)]
    #[test]
    fn command_path_rejects_a_regular_non_executable_file() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temporary directory");
        let command = temp.path().join("whisper-cli");
        std::fs::write(&command, b"not executable").expect("write command candidate");
        let mut permissions = std::fs::metadata(&command)
            .expect("command candidate metadata")
            .permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&command, permissions).expect("set non-executable mode");

        assert_eq!(command_path(command.to_str().expect("UTF-8 path")), None);
    }
}
