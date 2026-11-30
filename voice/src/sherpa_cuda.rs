//! Optional CUDA runtime for the offline sherpa-onnx recognizer.

use std::{ffi::c_void, path::Path, sync::OnceLock};

use anyhow::{Context, Result};
use libloading::Library;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::{Archive, vulkan};
use crate::{engine, models};

const RUNTIME_ENV: &str = "__III_VOICE_SHERPA_CUDA_ORT";
const ORT_FILES: [&str; 3] = [
    "libonnxruntime.so",
    "libonnxruntime_providers_shared.so",
    "libonnxruntime_providers_cuda.so",
];

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(super) enum Runtime {
    V12,
    V13,
    Vulkan,
}

impl Runtime {
    pub(super) fn device(self) -> &'static str {
        match self {
            Self::V12 | Self::V13 => "cuda",
            Self::Vulkan => "vulkan",
        }
    }

    pub(super) fn archive(self) -> Archive {
        let (major, size, digest) = match self {
            Self::V12 => (
                12,
                239_093_227,
                "5fb81446a46aedafb9c6ae707aeb21b8907eb7747ddc05af60ae3abb8a56b18c",
            ),
            Self::V13 => (
                13,
                229_599_924,
                "0ce8db69d12c6e750647e2fde39f8b6281baebb42f24f53f07be5605ca8dbdd2",
            ),
            Self::Vulkan => return vulkan::archive(),
        };
        Archive::sherpa(
            format!("sherpa-onnx-v1.13.7-cuda-{major}.x-cudnn-9.x-onnxruntime1.27.1-linux-x64-gpu"),
            size,
            digest,
            &ORT_FILES,
        )
    }

    pub(super) fn weights(self, spec: &models::ModelSpec) -> Option<models::ModelFile> {
        match self {
            Self::Vulkan => vulkan::weights(spec),
            Self::V12 | Self::V13 => None,
        }
    }
}

type GetApiBase = unsafe extern "C" fn() -> *const c_void;

unsafe extern "C" {
    fn __real_OrtGetApiBase() -> *const c_void;
}

static CUDA_ORT: OnceLock<Option<(Library, GetApiBase)>> = OnceLock::new();

fn cuda_ort() -> Option<&'static (Library, GetApiBase)> {
    CUDA_ORT
        .get_or_init(|| {
            let path = std::env::var_os(RUNTIME_ENV)?;
            // SAFETY: the parent sets this path to the verified, pinned ORT runtime.
            let lib = unsafe { Library::new(path) }.ok()?;
            // SAFETY: this symbol has the ORT C API signature in the pinned library.
            let get_api = unsafe { *lib.get::<GetApiBase>(b"OrtGetApiBase").ok()? };
            Some((lib, get_api))
        })
        .as_ref()
}

// Sherpa can obtain the ORT API from C++ static initializers. The CPU process
// uses its linked ORT. Only the CUDA child receives a path to the matching
// GPU build, and the library stays loaded for the life of that child.
#[unsafe(no_mangle)]
extern "C" fn __wrap_OrtGetApiBase() -> *const c_void {
    // SAFETY: both entry points return an API table owned by a process-lifetime runtime.
    unsafe { cuda_ort().map_or_else(|| __real_OrtGetApiBase(), |(_, get)| get()) }
}

pub(super) fn available_runtimes() -> Vec<Runtime> {
    // SAFETY: these are NVIDIA's driver API symbols with their C signatures.
    // The probe runs in the child because a broken driver can abort or hang.
    let usable = unsafe {
        (|| {
            let driver = Library::new("libcuda.so.1").ok()?;
            let init = driver
                .get::<unsafe extern "C" fn(u32) -> i32>(b"cuInit")
                .ok()?;
            let count = driver
                .get::<unsafe extern "C" fn(*mut i32) -> i32>(b"cuDeviceGetCount")
                .ok()?;
            let status = init(0);
            if status != 0 {
                const CUDA_ERROR_NO_DEVICE: i32 = 100;
                if status != CUDA_ERROR_NO_DEVICE {
                    eprintln!(
                        "CUDA driver initialization failed (cuInit returned {status}); using CPU"
                    );
                }
                return Some(false);
            }
            let mut devices = 0;
            Some(count(&mut devices) == 0 && devices > 0)
        })() == Some(true)
    };
    let mut runtimes = Vec::new();
    if usable {
        for (runtime, library) in [
            (Runtime::V13, "libcudart.so.13"),
            (Runtime::V12, "libcudart.so.12"),
        ] {
            // SAFETY: system runtime libraries are probed in the isolated child.
            if unsafe { Library::new(library).is_ok() && Library::new("libcudnn.so.9").is_ok() } {
                runtimes.push(runtime);
            }
        }
    }
    if runtimes.is_empty() && crate::whisper_cpp::vulkan_device_available() {
        runtimes.push(Runtime::Vulkan);
    }
    runtimes
}

pub(super) fn configure_child(cmd: &mut Command, runtime: Option<(Runtime, &Path)>) {
    cmd.env_remove(RUNTIME_ENV);
    if let Some((Runtime::V12 | Runtime::V13, dir)) = runtime {
        cmd.env(RUNTIME_ENV, dir.join(ORT_FILES[0]));
    }
}

pub(super) fn load(
    accelerator: Runtime,
    runtime: &Path,
    spec: &models::ModelSpec,
    model_dir: &Path,
    threads: usize,
) -> Result<Box<super::Decode>> {
    if let Runtime::Vulkan = accelerator {
        let weights = accelerator
            .weights(spec)
            .context("model has no Vulkan weights")?;
        return Ok(Box::new(vulkan::load(
            runtime,
            &model_dir.join(weights.name),
            threads,
        )?));
    }
    cuda_ort().context("CUDA ONNX Runtime could not be loaded")?;
    let config = engine::final_config(spec, model_dir, threads, "cuda");
    let recognizer = sherpa_onnx::OfflineRecognizer::create(&config)
        .context("CUDA recognizer refused the model")?;
    Ok(Box::new(move |samples: &[f32]| {
        Ok(engine::decode_final(&recognizer, samples))
    }))
}
