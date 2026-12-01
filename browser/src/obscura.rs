//! `browser::obscura::install`: download the pinned Obscura release into
//! `<cache root>/obscura/<version>/`, so `engine: obscura` works with no
//! manual install. The worker also runs it on its own the first time an
//! Obscura browser launches and no binary is found.
//!
//! The version and each platform's archive digest are pinned here (the
//! release's GitHub-published sha256), so a download that does not match is
//! refused. Steps: stream the archive to a `.partial` file while hashing it,
//! check the digest, unpack into a staging folder, run `obscura --version`,
//! then rename the staging folder into place. Nothing outside the install
//! dir is touched, and an `obscura` on PATH or a configured `executable`
//! still wins.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::chromium::install::{InstallLock, http_client};

/// The Obscura release the worker installs.
pub const VERSION: &str = "0.2.8";
/// Points the installer at a mirror of the GitHub release downloads; the
/// archive name is appended (`<base>/<asset>`).
pub const BASE_URL_ENV: &str = "III_BROWSER_OBSCURA_BASE_URL";
const BASE_URL: &str = "https://github.com/h4ckf0r0day/obscura/releases/download";
/// No bytes for this long and the download is declared stalled.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(60);
/// The whole download, however it trickles in.
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(10 * 60);
/// How long to wait for another worker's install into the same cache.
const LOCK_WAIT: Duration = Duration::from_secs(15 * 60);

/// One platform's release archive: its name and sha256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub name: &'static str,
    pub sha256: &'static str,
}

/// The default (rendering, non-stealth) archive for `os`/`arch`
/// (`std::env::consts` values), when Obscura ships one.
pub fn asset_for(os: &str, arch: &str) -> Option<Asset> {
    let (name, sha256) = match (os, arch) {
        ("linux", "x86_64") => (
            "obscura-x86_64-linux.tar.gz",
            "f651a7f478affbc386d2b1a64b8583893b7d81760fb00de7b1ce75a7f8c244ec",
        ),
        ("linux", "aarch64") => (
            "obscura-aarch64-linux.tar.gz",
            "8992da970524571f6d41973b66f0f868098db78078e9268118e2d903608a905f",
        ),
        ("macos", "x86_64") => (
            "obscura-x86_64-macos.tar.gz",
            "f17d82c2f1389126e327f9eaf4b7952499fd28cf0e3000814eee025462323dbe",
        ),
        ("macos", "aarch64") => (
            "obscura-aarch64-macos.tar.gz",
            "399c1359e164a15818af3fc7b4d6831b2ad1ee9b43151e60f30881db96b03736",
        ),
        ("windows", "x86_64") => (
            "obscura-x86_64-windows.zip",
            "467bce9ce8b3c8dbc5759b0da3aa22737b6d2ceba50c819bb602093768a54417",
        ),
        _ => return None,
    };
    Some(Asset { name, sha256 })
}

/// Where the installer keeps Obscura: `<cache root>/obscura`.
pub fn install_dir() -> PathBuf {
    crate::chromium::cache_root().join("obscura")
}

/// The installed binary of the pinned version under `dir`, when present.
pub fn managed_executable(dir: &Path) -> Option<PathBuf> {
    let exe = dir
        .join(VERSION)
        .join(crate::functions::doctor::OBSCURA_BINARY);
    crate::chromium::is_executable(&exe).then_some(exe)
}

/// What [`install`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub path: PathBuf,
    pub version: String,
    /// False when the pinned version was already there.
    pub downloaded: bool,
}

/// One install at a time in this process; [`InstallLock`] covers other
/// workers sharing the cache.
static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Install the pinned Obscura into [`install_dir`] (again when `force`).
pub async fn install(force: bool) -> Result<Installed, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asset =
        asset_for(os, arch).ok_or_else(|| format!("Obscura ships no build for {os}/{arch}"))?;
    let base = std::env::var(BASE_URL_ENV).unwrap_or_else(|_| format!("{BASE_URL}/v{VERSION}"));
    install_into(&install_dir(), &base, asset, force).await
}

async fn install_into(
    dir: &Path,
    base_url: &str,
    asset: Asset,
    force: bool,
) -> Result<Installed, String> {
    let _one = INSTALLING.lock().await;
    let present = |dir: &Path| {
        managed_executable(dir)
            .filter(|_| !force)
            .map(|path| Installed {
                path,
                version: VERSION.to_string(),
                downloaded: false,
            })
    };
    if let Some(done) = present(dir) {
        return Ok(done);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // Another worker sharing the cache may be installing: wait for it, then
    // look again (it may have installed exactly this).
    let deadline = tokio::time::Instant::now() + LOCK_WAIT;
    let _lock = loop {
        if let Some(lock) = InstallLock::try_acquire(dir)? {
            break lock;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "another browser worker has been installing Obscura into {} for {} min; try \
                 again once it finishes",
                dir.display(),
                LOCK_WAIT.as_secs() / 60
            ));
        }
        tracing::debug!("waiting for another obscura install");
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    if let Some(done) = present(dir) {
        return Ok(done);
    }
    sweep_leftovers(dir);
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let archive = dir.join(format!(".{}.partial", asset.name));
    let staging = dir.join(format!(".staging-{}", &tag[..12]));
    let _cleanup = Cleanup(vec![archive.clone(), staging.clone()]);

    let url = format!("{}/{}", base_url.trim_end_matches('/'), asset.name);
    tracing::info!(%url, "downloading obscura");
    let digest = tokio::time::timeout(DOWNLOAD_DEADLINE, download(&url, &archive))
        .await
        .map_err(|_| {
            format!(
                "the Obscura download took longer than {} min",
                DOWNLOAD_DEADLINE.as_secs() / 60
            )
        })??;
    if digest != asset.sha256 {
        return Err(format!(
            "the Obscura download does not match its pinned digest (got sha256 {digest}, \
             expected {}); refusing it",
            asset.sha256
        ));
    }

    std::fs::create_dir_all(&staging)
        .map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    unpack(&archive, &staging).await?;
    let root = archive_root(&staging);
    let version = verify(&root.join(crate::functions::doctor::OBSCURA_BINARY)).await?;

    // Swap, never delete first: the old copy (maybe running) is renamed
    // away, the new one renamed in, and only then is the old one removed.
    let dest = dir.join(VERSION);
    let old = dir.join(format!(".old-{}", &tag[..12]));
    let replaced = dest.exists();
    if replaced {
        std::fs::rename(&dest, &old)
            .map_err(|e| format!("cannot replace {}: {e}", dest.display()))?;
    }
    if let Err(e) = std::fs::rename(&root, &dest) {
        if replaced {
            let _ = std::fs::rename(&old, &dest);
        }
        return Err(format!("cannot move Obscura into {}: {e}", dest.display()));
    }
    if replaced {
        // Best-effort: Windows refuses to delete a running obscura.exe; the
        // next install's sweep takes it.
        let _ = std::fs::remove_dir_all(&old);
    }
    let path = dest.join(crate::functions::doctor::OBSCURA_BINARY);
    tracing::info!(path = %path.display(), %version, "obscura installed");
    Ok(Installed {
        path,
        version,
        downloaded: true,
    })
}

/// The unpacked archive's root: the staging folder itself when the binary
/// sits at its top (the Linux archives), else its one folder.
fn archive_root(staging: &Path) -> PathBuf {
    if staging
        .join(crate::functions::doctor::OBSCURA_BINARY)
        .exists()
    {
        return staging.to_path_buf();
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(staging)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    match dirs.as_slice() {
        [only] => only.clone(),
        _ => staging.to_path_buf(),
    }
}

/// Staging and replaced folders a killed install left behind. Only called
/// while holding the install lock, so none of them is in use by an install.
fn sweep_leftovers(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".staging-") || name.starts_with(".old-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Removes the partial archive and the staging folder, whatever happened.
struct Cleanup(Vec<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for path in &self.0 {
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(path);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Stream `url` into `out`, returning the lowercase hex sha256 of the bytes.
async fn download(url: &str, out: &Path) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;

    let client = http_client()?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Obscura download failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Obscura download failed: HTTP {} from {url}",
            response.status()
        ));
    }
    let mut file = tokio::fs::File::create(out)
        .await
        .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    let mut hasher = Sha256::new();
    loop {
        let chunk = match tokio::time::timeout(CHUNK_TIMEOUT, response.chunk()).await {
            Err(_) => {
                return Err(format!(
                    "Obscura download stalled: no data for {} s",
                    CHUNK_TIMEOUT.as_secs()
                ));
            }
            Ok(Err(e)) => return Err(format!("Obscura download interrupted: {e}")),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    }
    file.flush()
        .await
        .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// `.zip` through the worker's own unzip; `.tar.gz` through the system
/// `tar` (every Linux and macOS has one). The digest was checked first.
async fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    let is_zip = archive.to_string_lossy().ends_with(".zip.partial");
    if is_zip {
        let (archive, dest) = (archive.to_path_buf(), dest.to_path_buf());
        return tokio::task::spawn_blocking(move || {
            crate::chromium::install::extract_zip(&archive, &dest, |_, _| {})
        })
        .await
        .map_err(|e| format!("unpacking stopped: {e}"))?;
    }
    let output = tokio::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run tar to unpack Obscura: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "unpacking Obscura failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// The new binary answers `--version` (`obscura 0.2.8`).
async fn verify(exe: &Path) -> Result<String, String> {
    if !crate::chromium::is_executable(exe) {
        return Err(format!(
            "the Obscura archive did not contain a runnable binary at {}",
            exe.display()
        ));
    }
    let run = tokio::process::Command::new(exe)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(VERIFY_TIMEOUT, run)
        .await
        .map_err(|_| "the new Obscura did not answer `--version`".to_string())?
        .map_err(|e| format!("the new Obscura does not start: {e}"))?;
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if !output.status.success() || line.is_empty() {
        return Err(format!(
            "the new Obscura does not start ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_platform_has_a_pinned_digest() {
        for (os, arch) in [
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
            ("windows", "x86_64"),
        ] {
            let asset = asset_for(os, arch).expect("asset");
            assert_eq!(asset.sha256.len(), 64, "{os}/{arch}");
            assert!(asset.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert_eq!(asset_for("windows", "aarch64"), None);
        assert_eq!(asset_for("freebsd", "x86_64"), None);
    }

    #[test]
    fn an_archive_with_one_top_folder_unpacks_from_that_folder() {
        let staging = std::env::temp_dir().join(format!("obscura-root-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(staging.join("obscura-x86_64-windows")).unwrap();
        assert_eq!(
            archive_root(&staging),
            staging.join("obscura-x86_64-windows")
        );
        std::fs::write(staging.join(crate::functions::doctor::OBSCURA_BINARY), "").unwrap();
        assert_eq!(archive_root(&staging), staging);
        let _ = std::fs::remove_dir_all(staging);
    }

    /// A tiny loopback server answering every request with `body`.
    fn serve(body: &'static [u8]) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn a_download_that_misses_its_digest_is_refused_and_cleaned_up() {
        let dir = std::env::temp_dir().join(format!("obscura-install-{}", uuid::Uuid::new_v4()));
        let base = serve(b"not the real archive");
        let asset = Asset {
            name: "obscura-test.tar.gz",
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        };
        let err = install_into(&dir, &base, asset, false).await.unwrap_err();
        assert!(err.contains("does not match its pinned digest"), "{err}");
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            // The lock file stays by design (only its OS lock is released).
            .filter(|n| n != crate::chromium::install::LOCK_FILE)
            .collect();
        assert!(left.is_empty(), "leftovers: {left:?}");
        assert!(managed_executable(&dir).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
