//! Optional transcribe.cpp GPU runtimes for Windows x64. Each runs in a child.

use std::path::Path;

use anyhow::{Context, Result};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::{Archive, Decode, vulkan};
use crate::models;

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(super) enum Runtime {
    Cuda,
    Vulkan,
}

impl Runtime {
    pub(super) fn device(self) -> &'static str {
        match self {
            Self::Cuda => "cuda",
            Self::Vulkan => "vulkan",
        }
    }

    pub(super) fn archive(self) -> Archive {
        let (lane, size, digest, files): (_, _, _, &[&str]) = match self {
            Self::Cuda => (
                "cuda",
                202_587_464,
                "ba43fb21a3fe0ab2630e0614fbd742e039c389c68ad10fe23aca903f986adc5b",
                &[
                    "transcribe.dll",
                    "ggml.dll",
                    "ggml-base.dll",
                    "ggml-cpu.dll",
                    "ggml-cuda.dll",
                ],
            ),
            Self::Vulkan => (
                "cpu-vulkan",
                18_052_295,
                "272eb97795048ccb557c85bb9dd44c9e530e1c928443114c39816a8a5f76269d",
                &[
                    "transcribe.dll",
                    "ggml.dll",
                    "ggml-base.dll",
                    "ggml-vulkan.dll",
                    "ggml-cpu-x64.dll",
                    "ggml-cpu-sse42.dll",
                    "ggml-cpu-sandybridge.dll",
                    "ggml-cpu-haswell.dll",
                    "ggml-cpu-alderlake.dll",
                    "ggml-cpu-cannonlake.dll",
                    "ggml-cpu-cascadelake.dll",
                    "ggml-cpu-icelake.dll",
                    "ggml-cpu-skylakex.dll",
                ],
            ),
        };
        let prefix = format!("transcribe-native-windows-x86_64-{lane}");
        let stem = format!("transcribe-native-0.4.1-windows-x86_64-{lane}");
        Archive {
            url: format!("{}/{stem}.tar.gz", vulkan::RELEASE),
            stem,
            prefix: prefix.into(),
            size,
            digest,
            files,
        }
    }

    pub(super) fn weights(self, spec: &models::ModelSpec) -> Option<models::ModelFile> {
        vulkan::weights(spec)
    }
}

fn has_cuda_device() -> Option<bool> {
    // SAFETY: load only the system NVIDIA driver, and call the documented CUDA
    // driver ABI while it is loaded. Driver failure is isolated to the probe.
    unsafe {
        let driver = Library::load_with_flags("nvcuda.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let init = driver
            .get::<unsafe extern "system" fn(u32) -> i32>(b"cuInit")
            .ok()?;
        let count = driver
            .get::<unsafe extern "system" fn(*mut i32) -> i32>(b"cuDeviceGetCount")
            .ok()?;
        let mut devices = 0;
        Some(init(0) == 0 && count(&mut devices) == 0 && devices > 0)
    }
}

pub(super) fn available_runtimes() -> Vec<Runtime> {
    // The pinned ggml-cuda.dll imports the CUDA 12 runtime and cuBLAS. Avoid
    // downloading its 200 MB archive for a driver-only installation.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let has_dll = |name: &str| {
        std::env::split_paths(&path).any(|dir| dir.is_absolute() && dir.join(name).is_file())
    };
    if has_cuda_device() == Some(true) && has_dll("cudart64_12.dll") && has_dll("cublas64_12.dll") {
        vec![Runtime::Cuda]
    } else {
        vec![]
    }
}

pub(super) fn configure_child(_: &mut Command, _: Option<(Runtime, &Path)>) {}

pub(super) fn load(
    accelerator: Runtime,
    runtime: &Path,
    spec: &models::ModelSpec,
    model_dir: &Path,
    threads: usize,
) -> Result<Box<Decode>> {
    let model = accelerator
        .weights(spec)
        .context("model has no GPU weights")?;
    let backend = match accelerator {
        Runtime::Cuda => vulkan::Backend::Cuda,
        Runtime::Vulkan => vulkan::Backend::Vulkan,
    };
    Ok(Box::new(vulkan::load(
        backend,
        runtime,
        &model_dir.join(model.name),
        threads,
    )?))
}
