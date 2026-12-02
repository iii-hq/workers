//! Native GPU inference for GGUF exports of Voice's offline Parakeet models.

use std::ffi::{CStr, CString, c_char, c_void};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{self, NonNull};

use anyhow::{Context, Result, ensure};
use libloading::Library;

#[cfg(target_os = "linux")]
use super::Archive;
use crate::models::{ModelFile, ModelSpec};

pub(super) const RELEASE: &str =
    "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.4.1";
#[cfg(target_os = "linux")]
const ARTIFACT: &str = "transcribe-native-0.4.1-linux-x86_64-cpu-vulkan";
#[cfg(target_os = "linux")]
const LIBRARIES: &[&str] = &[
    "libtranscribe.so",
    "libggml.so",
    "libggml-base.so",
    "libggml-vulkan.so",
    "libggml-cpu-alderlake.so",
    "libggml-cpu-cannonlake.so",
    "libggml-cpu-cascadelake.so",
    "libggml-cpu-cooperlake.so",
    "libggml-cpu-haswell.so",
    "libggml-cpu-icelake.so",
    "libggml-cpu-ivybridge.so",
    "libggml-cpu-piledriver.so",
    "libggml-cpu-sandybridge.so",
    "libggml-cpu-sapphirerapids.so",
    "libggml-cpu-skylakex.so",
    "libggml-cpu-sse42.so",
    "libggml-cpu-x64.so",
    "libggml-cpu-zen4.so",
];

#[cfg(target_os = "linux")]
pub(super) fn archive() -> Archive {
    Archive {
        url: format!("{RELEASE}/{ARTIFACT}.tar.gz"),
        stem: ARTIFACT.into(),
        prefix: "transcribe-native-linux-x86_64-cpu-vulkan".into(),
        size: 22_561_707,
        digest: "4b58e80c63d7f2b531b4e844b94c0703593f48a5be6afd829389cdda14a13edf",
        files: LIBRARIES,
    }
}

pub(super) fn weights(spec: &ModelSpec) -> Option<ModelFile> {
    let file = match spec.id {
        "parakeet-tdt-0.6b-v2" => ModelFile {
            name: "parakeet-tdt-0.6b-v2-Q8_0.gguf",
            url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf/resolve/58239cf6d0ecb0af921e7936c1e5e0a8dba91dbb/parakeet-tdt-0.6b-v2-Q8_0.gguf",
            size_bytes: 729_574_912,
            sha256: "f0d0e99cebb6d3b83f1f7069b82b5d3c2e39a54545b0da039cb4bafd9c4e5caa",
        },
        "parakeet-tdt-0.6b-v3" => ModelFile {
            name: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
            url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q8_0.gguf",
            size_bytes: 739_508_576,
            sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
        },
        "orukeet" => ModelFile {
            name: "orukeet-Q8_0.gguf",
            url: "https://huggingface.co/handy-computer/orukeet-gguf/resolve/c5511a3850fce1cbbfa5d94ef815966e1d99275f/orukeet-Q8_0.gguf",
            size_bytes: 739_508_704,
            sha256: "68cd64b2a6c3c747f0a9f109884ed75b277c266c0fb8e5888c5a9f4d824fb9f7",
        },
        _ => return None,
    };
    Some(file)
}

// Layouts and IDs from transcribe.cpp v0.4.1's public transcribe.h.
#[repr(C)]
struct LoadParams {
    struct_size: u64,
    backend: i32,
    device: *mut c_void,
    no_mmap: bool,
}

#[repr(C)]
struct SessionParams {
    struct_size: u64,
    threads: i32,
    kv_type: i32,
    context_size: i32,
}

type Open = unsafe extern "C" fn(
    *const c_char,
    *const LoadParams,
    *const SessionParams,
    *mut *mut c_void,
) -> i32;
type Run = unsafe extern "C" fn(*mut c_void, *const f32, i32, *const c_void) -> i32;
type Text = unsafe extern "C" fn(*const c_void) -> *const c_char;
type Free = unsafe extern "C" fn(*mut c_void);

struct Session {
    _library: Library,
    session: NonNull<c_void>,
    run: Run,
    text: Text,
    free: Free,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: session is owned by this handle and the library is still loaded.
        unsafe { (self.free)(self.session.as_ptr()) };
    }
}

impl Session {
    fn decode(&self, samples: &[f32]) -> Result<String> {
        let len = i32::try_from(samples.len())?;
        // SAFETY: the worker serializes calls and the PCM buffer lives through
        // the synchronous call. Copy the session-owned result before the next run.
        unsafe {
            let status = (self.run)(self.session.as_ptr(), samples.as_ptr(), len, ptr::null());
            ensure!(status == 0, "GPU transcription failed with status {status}");
            let text = (self.text)(self.session.as_ptr());
            ensure!(!text.is_null(), "GPU transcription returned no text");
            Ok(CStr::from_ptr(text).to_str()?.trim().to_owned())
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub(super) enum Backend {
    Vulkan = 3,
    #[cfg(windows)]
    Cuda = 5,
}

pub(super) fn load(
    backend: Backend,
    runtime: &Path,
    model: &Path,
    threads: usize,
) -> Result<impl FnMut(&[f32]) -> Result<String> + use<>> {
    fn native_path(path: &Path) -> Result<CString> {
        #[cfg(unix)]
        let bytes = path.as_os_str().as_bytes();
        #[cfg(windows)]
        let bytes = path
            .to_str()
            .context("native model path is not UTF-8")?
            .as_bytes();
        Ok(CString::new(bytes)?)
    }
    let artifact_dir = native_path(runtime)?;
    let model = native_path(model)?;
    let threads = i32::try_from(threads)?;
    // SAFETY: the archive pins the native ABI. Verify its public struct sizes
    // before passing pointers, and retain the library for each copied symbol.
    let session = unsafe {
        #[cfg(unix)]
        let library = Library::new(runtime.join("libtranscribe.so"))?;
        #[cfg(windows)]
        let library: Library = {
            use libloading::os::windows::{
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
            };
            Library::load_with_flags(
                runtime.join("transcribe.dll").canonicalize()?,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
            .into()
        };
        let abi_size =
            library.get::<unsafe extern "C" fn(i32) -> usize>(b"transcribe_abi_struct_size")?;
        ensure!(
            abi_size(0) == size_of::<LoadParams>() && abi_size(1) == size_of::<SessionParams>(),
            "transcribe.cpp ABI mismatch"
        );
        let init = library
            .get::<unsafe extern "C" fn(*const c_char) -> i32>(b"transcribe_init_backends")?;
        let status = init(artifact_dir.as_ptr());
        ensure!(
            status == 0,
            "GPU backend initialization failed with status {status}"
        );
        let open = library.get::<Open>(b"transcribe_open")?;
        let run = *library.get::<Run>(b"transcribe_run")?;
        let text = *library.get::<Text>(b"transcribe_full_text")?;
        let free = *library.get::<Free>(b"transcribe_session_free")?;
        let load = LoadParams {
            struct_size: size_of::<LoadParams>() as u64,
            backend: backend as i32, // Never request AUTO: the reported device must be real.
            device: ptr::null_mut(),
            no_mmap: false,
        };
        let params = SessionParams {
            struct_size: size_of::<SessionParams>() as u64,
            threads,
            kv_type: 0, // TRANSCRIBE_KV_TYPE_AUTO
            context_size: 0,
        };
        let mut raw = ptr::null_mut();
        let status = open(model.as_ptr(), &load, &params, &mut raw);
        ensure!(status == 0, "GPU model load failed with status {status}");
        let session = NonNull::new(raw).context("GPU model load returned no session")?;
        Session {
            _library: library,
            session,
            run,
            text,
            free,
        }
    };
    Ok(move |samples: &[f32]| session.decode(samples))
}
