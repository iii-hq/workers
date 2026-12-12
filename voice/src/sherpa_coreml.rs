//! The pinned sherpa-onnx shared archive includes ONNX Runtime's Core ML provider.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{self, NonNull};

use anyhow::{Context, Result, ensure};
use libloading::Library;
use serde::{Deserialize, Serialize};
use sherpa_onnx_sys as sys;
use tokio::process::Command;

use super::Archive;
use crate::{audio::TARGET_SAMPLE_RATE, models::ModelSpec};

const SHERPA_LIB: &str = "libsherpa-onnx-c-api.dylib";
const LIBRARIES: &[&str] = &[SHERPA_LIB, "libonnxruntime.dylib"];

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(super) struct Runtime;

impl Runtime {
    pub(super) fn device(self) -> &'static str {
        "coreml"
    }

    pub(super) fn weights(self, _: &ModelSpec) -> Option<crate::models::ModelFile> {
        None
    }

    pub(super) fn archive(self) -> Archive {
        #[cfg(target_arch = "aarch64")]
        let (arch, size, digest) = (
            "arm64",
            8_259_565,
            "b3a5484f071094d3a922062e6793aca3e0ccc7388bfa5797959fa51fabffc906",
        );
        #[cfg(target_arch = "x86_64")]
        let (arch, size, digest) = (
            "x64",
            9_503_350,
            "ba1765ee7975ee04be08b94c2743860e5db7008faffd64c62976d17375126cb2",
        );
        Archive::sherpa(
            format!("sherpa-onnx-v1.13.7-osx-{arch}-shared-no-tts-lib"),
            size,
            digest,
            LIBRARIES,
        )
    }
}

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut c_void;
}

pub(super) fn available_runtimes() -> Vec<Runtime> {
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    let supported = version
        .and_then(|version| {
            let mut components = version.trim().split('.');
            let major = components.next()?.parse::<u32>().ok()?;
            let minor = components.next()?.parse::<u32>().ok()?;
            Some((major, minor))
        })
        .is_some_and(|version| version >= (15, 5));
    // SAFETY: Metal exposes this C function on macOS. The returned device is
    // used only to check availability in the short-lived probe process.
    if supported && !unsafe { MTLCreateSystemDefaultDevice() }.is_null() {
        vec![Runtime]
    } else {
        Vec::new()
    }
}

pub(super) fn configure_child(_: &mut Command, _: Option<(Runtime, &Path)>) {
    // dyld finds the sibling ONNX Runtime through the archive's @loader_path.
}

type RecognizerRef = *const sys::OfflineRecognizer;
type StreamRef = *const sys::OfflineStream;

struct Api {
    _library: Library,
    create: unsafe extern "C" fn(*const sys::OfflineRecognizerConfig) -> RecognizerRef,
    destroy: unsafe extern "C" fn(RecognizerRef),
    create_stream: unsafe extern "C" fn(RecognizerRef) -> StreamRef,
    destroy_stream: unsafe extern "C" fn(StreamRef),
    accept: unsafe extern "C" fn(StreamRef, i32, *const f32, i32),
    decode: unsafe extern "C" fn(RecognizerRef, StreamRef),
    result: unsafe extern "C" fn(StreamRef) -> *const c_char,
    destroy_result: unsafe extern "C" fn(*const c_char),
}

impl Api {
    fn load(runtime: &Path) -> Result<Self> {
        // SAFETY: the shipped artifact digest pins the library and the C ABI
        // to the same sherpa-onnx version as the vendored Rust bindings. Keep
        // the handle alive until no recognizer or function pointer uses it.
        unsafe {
            let library = Library::new(runtime.join(SHERPA_LIB))?;
            Ok(Self {
                create: *library.get(b"SherpaOnnxCreateOfflineRecognizer")?,
                destroy: *library.get(b"SherpaOnnxDestroyOfflineRecognizer")?,
                create_stream: *library.get(b"SherpaOnnxCreateOfflineStream")?,
                destroy_stream: *library.get(b"SherpaOnnxDestroyOfflineStream")?,
                accept: *library.get(b"SherpaOnnxAcceptWaveformOffline")?,
                decode: *library.get(b"SherpaOnnxDecodeOfflineStream")?,
                result: *library.get(b"SherpaOnnxGetOfflineStreamResultAsJson")?,
                destroy_result: *library.get(b"SherpaOnnxDestroyOfflineStreamResultJson")?,
                _library: library,
            })
        }
    }
}

struct Recognizer {
    api: Api,
    ptr: NonNull<sys::OfflineRecognizer>,
}

impl Drop for Recognizer {
    fn drop(&mut self) {
        // SAFETY: this pointer belongs to the API that created it.
        unsafe { (self.api.destroy)(self.ptr.as_ptr()) };
    }
}

impl Recognizer {
    fn decode(&self, samples: &[f32]) -> Result<String> {
        let len = i32::try_from(samples.len())?;
        // SAFETY: the recognizer, stream, and sample buffer stay live through
        // synchronous inference. The JSON result owns its buffer separately.
        unsafe {
            let stream = (self.api.create_stream)(self.ptr.as_ptr());
            ensure!(
                !stream.is_null(),
                "Core ML could not create a speech stream"
            );
            (self.api.accept)(stream, TARGET_SAMPLE_RATE as i32, samples.as_ptr(), len);
            (self.api.decode)(self.ptr.as_ptr(), stream);
            let result = (self.api.result)(stream);
            (self.api.destroy_stream)(stream);
            ensure!(!result.is_null(), "Core ML returned no speech result");
            #[derive(Deserialize)]
            struct SpeechResult {
                text: String,
            }
            let decoded = serde_json::from_slice::<SpeechResult>(CStr::from_ptr(result).to_bytes());
            (self.api.destroy_result)(result);
            Ok(decoded?.text.trim().to_owned())
        }
    }
}

pub(super) fn load(
    _: Runtime,
    runtime: &Path,
    spec: &ModelSpec,
    model_dir: &Path,
    threads: usize,
) -> Result<impl FnMut(&[f32]) -> Result<String> + use<>> {
    let api = Api::load(runtime)?;
    let path = |name| CString::new(model_dir.join(name).as_os_str().as_bytes());
    let encoder = path(spec.encoder)?;
    let decoder = path(spec.decoder)?;
    let joiner = path(spec.joiner)?;
    let tokens = path(spec.tokens)?;
    // SAFETY: this C record and its nested records contain only numbers and
    // raw pointers. Zero has the same meaning as in Sherpa's C examples.
    let mut config: sys::OfflineRecognizerConfig = unsafe { std::mem::zeroed() };
    config.feat_config.sample_rate = TARGET_SAMPLE_RATE as i32;
    config.feat_config.feature_dim = 80;
    config.model_config.transducer.encoder = encoder.as_ptr();
    config.model_config.transducer.decoder = decoder.as_ptr();
    config.model_config.transducer.joiner = joiner.as_ptr();
    config.model_config.tokens = tokens.as_ptr();
    config.model_config.num_threads = i32::try_from(threads)?;
    config.model_config.provider = c"coreml".as_ptr();
    config.model_config.model_type = c"nemo_transducer".as_ptr();
    config.decoding_method = c"greedy_search".as_ptr();
    config.max_active_paths = 4;
    // SAFETY: the pinned C API copies configuration strings during creation.
    let ptr = NonNull::new(unsafe { (api.create)(ptr::from_ref(&config)) }.cast_mut())
        .context("Core ML recognizer refused the model")?;
    let recognizer = Recognizer { api, ptr };
    Ok(move |samples: &[f32]| recognizer.decode(samples))
}
