//! Run optional native speech accelerators in a separate process.

use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use futures::StreamExt;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, OnceCell};

use crate::models::{self, ModelSpec, ProgressSink};

#[cfg(any(target_os = "linux", windows))]
#[path = "parakeet_vulkan.rs"]
mod vulkan;

#[cfg(windows)]
#[path = "parakeet_windows.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "sherpa_cuda.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "sherpa_coreml.rs"]
mod platform;

#[cfg(not(windows))]
const SHERPA_RELEASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.7";

#[cfg(any(target_os = "linux", windows))]
type Decode = dyn FnMut(&[f32]) -> Result<String>;

struct Archive {
    url: String,
    stem: String,
    prefix: PathBuf,
    size: u64,
    digest: &'static str,
    files: &'static [&'static str],
}

impl Archive {
    #[cfg(not(windows))]
    fn sherpa(
        stem: String,
        size: u64,
        digest: &'static str,
        files: &'static [&'static str],
    ) -> Self {
        Self {
            url: format!("{SHERPA_RELEASE}/{stem}.tar.bz2"),
            prefix: Path::new(&stem).join("lib"),
            stem,
            size,
            digest,
            files,
        }
    }
}

#[derive(Deserialize, Serialize)]
enum Request {
    Probe,
    #[cfg(any(target_os = "linux", windows))]
    ProbeVulkan,
    Load {
        accelerator: platform::Runtime,
        model: String,
        model_dir: PathBuf,
        runtime_dir: PathBuf,
        threads: usize,
    },
}

pub(crate) struct Recognizer {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    pub(crate) device: &'static str,
}

pub(crate) struct Backend {
    executable: PathBuf,
    runtime_cache: PathBuf,
    runtimes: OnceCell<Vec<platform::Runtime>>,
    /// The first probe, whatever came of it: a chooser asks often.
    offered: OnceCell<Vec<platform::Runtime>>,
    install_lock: Mutex<()>,
}

// A missing or crashing provider must not suppress the remaining candidates.
#[cfg(any(target_os = "linux", windows))]
fn ordered_probes<T>(cuda: Result<Vec<T>>, vulkan: Result<Vec<T>>) -> Result<Vec<T>> {
    match (cuda, vulkan) {
        (Ok(mut cuda), Ok(vulkan)) => {
            cuda.extend(vulkan);
            Ok(cuda)
        }
        (Ok(runtimes), Err(error)) | (Err(error), Ok(runtimes)) => {
            tracing::debug!(%error, "optional speech accelerator probe failed");
            Ok(runtimes)
        }
        (Err(error), Err(_)) => Err(error),
    }
}

impl Backend {
    pub(crate) fn new(executable: PathBuf) -> Self {
        Self {
            executable,
            runtime_cache: iii_worker_paths::project_path("data/voice/runtime"),
            runtimes: OnceCell::new(),
            offered: OnceCell::new(),
            install_lock: Mutex::new(()),
        }
    }

    /// The folder of the programs for a graphics card.
    pub(crate) fn cache(&self) -> &Path {
        &self.runtime_cache
    }

    async fn runtimes(&self) -> Result<&[platform::Runtime]> {
        let runtimes = self
            .runtimes
            .get_or_try_init(|| self.probe_runtimes())
            .await?;
        Ok(runtimes)
    }

    async fn probe(&self, request: Request) -> Result<Vec<platform::Runtime>> {
        let mut child = Recognizer::spawn(&self.executable, None)?;
        tokio::time::timeout(Duration::from_secs(3), child.request(request)).await?
    }

    async fn probe_runtimes(&self) -> Result<Vec<platform::Runtime>> {
        let preferred = self.probe(Request::Probe);
        #[cfg(target_os = "macos")]
        {
            preferred.await
        }

        #[cfg(any(target_os = "linux", windows))]
        {
            let (cuda, vulkan) = tokio::join!(preferred, self.probe(Request::ProbeVulkan));
            ordered_probes(cuda, vulkan)
        }
    }

    /// What the graphics card of this computer still needs for `spec`, in
    /// bytes to download. `None`: there is none, or everything is there.
    pub(crate) async fn missing_bytes(&self, spec: &ModelSpec, model_dir: &Path) -> Option<u64> {
        let offered = self
            .offered
            .get_or_init(|| async {
                self.runtimes()
                    .await
                    .map(<[_]>::to_vec)
                    .inspect_err(|error| tracing::debug!(%error, "no speech accelerator"))
                    .unwrap_or_default()
            })
            .await;
        // One runtime that is there is enough, whichever it is.
        if offered
            .iter()
            .any(|&runtime| self.is_ready(runtime, spec, model_dir))
        {
            return None;
        }
        let first = *offered.first()?;
        let archive = first.archive();
        let runtime = match files_present(&self.runtime_cache.join(&archive.stem), archive.files) {
            true => 0,
            false => archive.size,
        };
        let weights = first
            .weights(spec)
            .filter(|file| !file.is_installed_in(model_dir));
        Some(runtime + weights.map_or(0, |file| file.size_bytes))
    }

    fn is_ready(&self, runtime: platform::Runtime, spec: &ModelSpec, model_dir: &Path) -> bool {
        let archive = runtime.archive();
        files_present(&self.runtime_cache.join(&archive.stem), archive.files)
            && runtime
                .weights(spec)
                .is_none_or(|file| file.is_installed_in(model_dir))
    }

    /// Download what [`Self::missing_bytes`] counted, and nothing else: that
    /// size is the one the person said yes to.
    pub(crate) async fn prepare(
        &self,
        spec: &ModelSpec,
        model_dir: &Path,
        progress: &ProgressSink,
    ) -> Result<()> {
        if self.missing_bytes(spec, model_dir).await.is_none() {
            return Ok(());
        }
        let Some(&runtime) = self.offered.get().and_then(|offered| offered.first()) else {
            return Ok(());
        };
        let _guard =
            tokio::time::timeout(Duration::from_secs(120), self.install_lock.lock()).await?;
        let archive = runtime.archive();
        let (file, total) = (archive.stem.clone(), archive.size);
        let received = |bytes: u64| {
            progress(models::Progress {
                id: spec.id.to_string(),
                file: file.clone(),
                received_bytes: bytes,
                total_bytes: total,
                done: bytes == total,
                error: None,
            });
        };
        install_runtime(&self.runtime_cache, archive, &received).await?;
        if let Some(file) = runtime.weights(spec) {
            models::download_accelerator_weights(spec, &file, model_dir, Some(progress))
                .await
                .map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }

    /// Start a runtime that is there. It never downloads one.
    pub(crate) async fn start(
        &self,
        spec: &ModelSpec,
        dir: &Path,
        threads: usize,
    ) -> Result<Option<Recognizer>> {
        let mut last_error = None;
        for &version in self.runtimes().await? {
            if !self.is_ready(version, spec, dir) {
                continue;
            }
            let result = async {
                let runtime = self.runtime_cache.join(version.archive().stem);
                let mut recognizer =
                    Recognizer::spawn(&self.executable, Some((version, &runtime)))?;
                tokio::time::timeout(
                    Duration::from_secs(20),
                    recognizer.request::<()>(Request::Load {
                        accelerator: version,
                        model: spec.id.to_owned(),
                        model_dir: dir.to_owned(),
                        runtime_dir: runtime,
                        threads,
                    }),
                )
                .await??;
                Ok(recognizer)
            }
            .await;
            match result {
                Ok(recognizer) => return Ok(Some(recognizer)),
                Err(error) => last_error = Some(error),
            }
        }
        last_error.map_or(Ok(None), Err)
    }
}

impl Recognizer {
    #[cfg(test)]
    pub(crate) fn failed_child() -> Self {
        let test_binary = std::env::current_exe().expect("test binary path");
        let mut child =
            Self::spawn(&test_binary, None).expect("start child that rejects the worker flag");
        child.device = "accelerated";
        child
    }

    fn spawn(exe: &Path, runtime: Option<(platform::Runtime, &Path)>) -> Result<Self> {
        let mut cmd = Command::new(exe);
        cmd.arg("--sherpa-accelerator-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        platform::configure_child(&mut cmd, runtime);
        let mut child = cmd.spawn()?;
        let input = child
            .stdin
            .take()
            .context("missing speech accelerator worker input")?;
        let output = BufReader::new(
            child
                .stdout
                .take()
                .context("missing speech accelerator worker output")?,
        );
        Ok(Self {
            _child: child,
            input,
            output,
            device: runtime.map_or("cpu", |(runtime, _)| runtime.device()),
        })
    }

    async fn request<T: DeserializeOwned>(&mut self, request: Request) -> Result<T> {
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        self.reply().await
    }

    async fn reply<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut line = String::new();
        ensure!(
            self.output.read_line(&mut line).await? > 0,
            "speech accelerator worker exited"
        );
        Ok(serde_json::from_str(&line)?)
    }

    pub(crate) async fn decode(&mut self, samples: &[f32]) -> Result<String> {
        let len = i32::try_from(samples.len())?;
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        self.input.write_all(&len.to_le_bytes()).await?;
        self.input.write_all(&bytes).await?;
        self.reply().await
    }
}

fn files_present(dir: &Path, files: &[&str]) -> bool {
    files.iter().all(|name| dir.join(name).is_file())
}

/// `on_bytes` hears of every megabyte, and of the last byte.
async fn install_runtime(
    cache: &Path,
    artifact: Archive,
    on_bytes: &(dyn Fn(u64) + Sync),
) -> Result<PathBuf> {
    const REPORT_EVERY: u64 = 1_000_000;
    let Archive {
        url,
        stem,
        prefix,
        size,
        digest,
        files,
    } = artifact;
    let dir = cache.join(&stem);
    if files_present(&dir, files) {
        return Ok(dir);
    }
    tokio::fs::create_dir_all(cache).await?;
    let install_lock = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(cache.join(format!("{stem}.lock")))
        .await?
        .into_std()
        .await;
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match install_lock.try_lock() {
                Ok(()) => break Ok(()),
                Err(std::fs::TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(std::fs::TryLockError::Error(error)) => break Err(error),
            }
        }
    })
    .await??;
    if files_present(&dir, files) {
        return Ok(dir);
    }
    let staging = tempfile::tempdir_in(cache)?;
    let archive = staging.path().join("runtime.archive");
    #[cfg(any(target_os = "linux", windows))]
    let gzip = url.ends_with(".tar.gz");
    let client = models::download_client()?;
    let mut stream = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .bytes_stream();
    let mut out = tokio::fs::File::create(&archive).await?;
    let mut hasher = Sha256::new();
    let mut received = 0;
    let mut reported = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        received += chunk.len() as u64;
        if received - reported >= REPORT_EVERY && received < size {
            reported = received;
            on_bytes(received);
        }
        ensure!(
            received <= size,
            "speech accelerator runtime archive is larger than expected"
        );
        hasher.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    drop(out);
    ensure!(
        received == size && format!("{:x}", hasher.finalize()) == digest,
        "speech accelerator runtime archive checksum mismatch"
    );
    on_bytes(size);

    let dest = dir.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        // Keep the cross-process lock until publication even if the caller times out.
        let _install_lock = install_lock;
        let lib_dir = staging.path().join("lib");
        std::fs::create_dir(&lib_dir)?;
        let archive = std::fs::File::open(archive)?;
        let decoder: Box<dyn Read> = {
            #[cfg(any(target_os = "linux", windows))]
            if gzip {
                Box::new(flate2::read::GzDecoder::new(archive))
            } else {
                Box::new(bzip2::read::BzDecoder::new(archive))
            }
            #[cfg(target_os = "macos")]
            Box::new(bzip2::read::BzDecoder::new(archive))
        };
        let mut archive = tar::Archive::new(decoder);
        for entry in archive.entries()? {
            let mut entry = entry?;
            let name = {
                let path = entry.path()?;
                let Ok(path) = path.strip_prefix(&prefix) else {
                    continue;
                };
                files.iter().copied().find(|name| path == Path::new(name))
            };
            if let Some(name) = name {
                ensure!(
                    entry.header().entry_type().is_file(),
                    "speech accelerator runtime library is not a regular file"
                );
                let mut out = std::fs::File::options()
                    .write(true)
                    .create_new(true)
                    .open(lib_dir.join(name))?;
                io::copy(&mut entry, &mut out)?;
            }
        }
        publish_runtime(&lib_dir, &dest, staging.path(), files)
    })
    .await??;
    Ok(dir)
}

fn publish_runtime(lib_dir: &Path, dest: &Path, staging: &Path, files: &[&str]) -> Result<()> {
    ensure!(
        files_present(lib_dir, files),
        "speech accelerator runtime archive is missing libraries"
    );
    if files_present(dest, files) {
        return Ok(());
    }
    match std::fs::rename(dest, staging.join("incomplete")) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    std::fs::rename(lib_dir, dest)?;
    Ok(())
}

fn send(out: &mut impl Write, value: impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, &value)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

/// Serve one model over private pipes. Native accelerator failures end only this process.
pub fn serve() -> Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut line = String::new();
    input.read_line(&mut line)?;
    let (accelerator, model, model_dir, runtime_dir, threads) = match serde_json::from_str(&line)? {
        Request::Probe => return send(&mut out, platform::available_runtimes()),
        #[cfg(any(target_os = "linux", windows))]
        Request::ProbeVulkan => {
            let runtimes = if crate::whisper_cpp::vulkan_device_available() {
                &[platform::Runtime::Vulkan][..]
            } else {
                &[]
            };
            return send(&mut out, runtimes);
        }
        Request::Load {
            accelerator,
            model,
            model_dir,
            runtime_dir,
            threads,
        } => (accelerator, model, model_dir, runtime_dir, threads),
    };
    let spec = models::find(&model).context("unknown accelerator transcription model")?;
    ensure!(
        spec.kind == models::ModelKind::OfflineNemoTransducer,
        "unsupported accelerator transcription model"
    );
    let mut decode = platform::load(accelerator, &runtime_dir, spec, &model_dir, threads)?;
    send(&mut out, ())?;

    let mut header = [0; 4];
    loop {
        match input.read_exact(&mut header) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            result => result?,
        }
        let len = usize::try_from(i32::from_le_bytes(header))?;
        let mut samples = Vec::with_capacity(len);
        for _ in 0..len {
            let mut sample = [0; 4];
            input.read_exact(&mut sample)?;
            samples.push(f32::from_le_bytes(sample));
        }
        send(&mut out, decode(&samples)?)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn cuda_precedes_vulkan_and_a_failed_probe_does_not_suppress_the_other() {
        assert_eq!(
            ordered_probes(Ok(vec!["cuda"]), Ok(vec!["vulkan"])).unwrap(),
            ["cuda", "vulkan"]
        );
        assert_eq!(
            ordered_probes(Err(anyhow::anyhow!("driver crashed")), Ok(vec!["vulkan"])).unwrap(),
            ["vulkan"]
        );
        assert!(
            ordered_probes::<()>(Ok(vec![]), Ok(vec![]))
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn cache_only_start_skips_missing_runtimes() {
        let cache = tempfile::tempdir().unwrap();
        let mut backend = Backend::new(cache.path().join("no-worker"));
        backend.runtime_cache = cache.path().to_path_buf();
        #[cfg(any(target_os = "linux", windows))]
        let runtime = platform::Runtime::Vulkan;
        #[cfg(target_os = "macos")]
        let runtime = platform::Runtime;
        assert!(backend.runtimes.set(vec![runtime]).is_ok());
        let model = models::find(models::DEFAULT_FINAL_MODEL).unwrap();
        assert!(
            backend
                .start(model, cache.path(), 2)
                .await
                .unwrap()
                .is_none()
        );
        // What it lacks has a size, to be said before anybody says yes.
        let missing = backend.missing_bytes(model, cache.path()).await;
        assert!(
            missing.is_some_and(|bytes| bytes > 1_000_000),
            "{missing:?}"
        );
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
    }

    #[test]
    fn publication_replaces_an_incomplete_cache_and_keeps_a_complete_one() {
        let cache = tempfile::tempdir().unwrap();
        let dest = cache.path().join("runtime");
        let staging = tempfile::tempdir_in(cache.path()).unwrap();
        let libs = staging.path().join("lib");
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(dest.join("old.so"), b"incomplete").unwrap();
        std::fs::create_dir(&libs).unwrap();
        std::fs::write(libs.join("runtime.so"), b"verified").unwrap();

        publish_runtime(&libs, &dest, staging.path(), &["runtime.so"]).unwrap();
        assert!(staging.path().join("incomplete/old.so").is_file());
        std::fs::create_dir(&libs).unwrap();
        std::fs::write(libs.join("runtime.so"), b"another installer").unwrap();
        publish_runtime(&libs, &dest, staging.path(), &["runtime.so"]).unwrap();
        assert_eq!(std::fs::read(dest.join("runtime.so")).unwrap(), b"verified");
    }
}
