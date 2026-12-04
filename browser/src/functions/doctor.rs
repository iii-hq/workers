//! `browser::doctor` — read-only environment diagnostics. Reports what the
//! worker can and cannot do right now and how to enable what is degraded.
//! Never launches a browser; the only side effect is running the detected
//! binary with `--version`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chromium::Source;
use crate::config::{BrowserEngine, WorkerConfig};

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DoctorInput {}

/// One degraded capability plus the way to enable it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DoctorIssue {
    pub what: String,
    pub enable_how: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DoctorOutput {
    /// True when sessions can start right now.
    pub ok: bool,
    /// Configured engine: `chromium`, `lightpanda`, or `obscura`.
    pub engine: String,
    /// The engine binary the worker would launch (a Chromium/Chrome, or the
    /// `lightpanda` / `obscura` binary). The field name predates the `engine` setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chromium_path: Option<String>,
    /// `<binary> --version`, first line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chromium_version: Option<String>,
    /// Where the Chromium came from: `configured`, `env`, `system`,
    /// `managed` (downloaded by browser::chromium::install), `playwright`,
    /// or `puppeteer`. Absent for Lightpanda, Obscura, or when nothing was
    /// found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chromium_source: Option<Source>,
    pub headless_default: bool,
    /// Live-tab cap (`max_sessions`).
    pub max_sessions: u64,
    /// Tabs with a page open right now.
    pub active_sessions: u64,
    /// Every tab, live or asleep.
    pub open_tabs: u64,
    /// Whether the shared Chromium process is running.
    pub browser_running: bool,
    /// Where the profile, downloads and tab list live.
    pub data_dir: String,
    pub allowed_schemes: Vec<String>,
    pub configured_origin_policies: u64,
    pub default_origin_policy_set: bool,
    pub allow_history_access: bool,
    pub allow_cookie_import: bool,
    /// Whether attach mode is enabled (allow_attach).
    pub attach_enabled: bool,
    /// Whether ffmpeg is on PATH, which browser::recording requires.
    pub recording_available: bool,
    pub issues: Vec<DoctorIssue>,
}

/// Whether ffmpeg is invokable, gating `browser::recording`. Blocking; call
/// from spawn_blocking.
pub fn ffmpeg_available() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Resolve the engine binary the worker would launch: for Chromium, the
/// shared resolver ([`crate::chromium::resolve_executable`]: config,
/// `$CHROME`, system installs, the managed download, Playwright/Puppeteer
/// caches); for Lightpanda and Obscura, the configured `executable` or the
/// engine's binary on PATH, and for Obscura then the copy
/// `browser::obscura::install` downloaded.
pub fn detect_executable(cfg: &WorkerConfig) -> Option<std::path::PathBuf> {
    detect(cfg).map(|(path, _)| path)
}

/// [`detect_executable`] plus where a Chromium came from (`None` for
/// Lightpanda and Obscura).
pub fn detect(cfg: &WorkerConfig) -> Option<(std::path::PathBuf, Option<Source>)> {
    match cfg.engine {
        BrowserEngine::Chromium => {
            crate::chromium::resolve_executable(cfg).map(|r| (r.path, Some(r.source)))
        }
        BrowserEngine::Lightpanda | BrowserEngine::Obscura => {
            if !cfg.executable.is_empty() {
                let path = std::path::PathBuf::from(&cfg.executable);
                return path.exists().then_some((path, None));
            }
            match cfg.engine {
                // Then the copy browser::obscura::install put in the cache.
                BrowserEngine::Obscura => find_on_path(OBSCURA_BINARY)
                    .or_else(|| crate::obscura::managed_executable(&crate::obscura::install_dir())),
                _ => find_on_path(LIGHTPANDA_BINARY),
            }
            .map(|p| (p, None))
        }
    }
}

/// Lightpanda ships Linux and macOS binaries only (Windows runs it in WSL).
pub const LIGHTPANDA_BINARY: &str = "lightpanda";

/// Obscura ships Linux, macOS, and Windows x86-64 binaries.
#[cfg(not(windows))]
pub const OBSCURA_BINARY: &str = "obscura";
#[cfg(windows)]
pub const OBSCURA_BINARY: &str = "obscura.exe";

/// First `PATH` entry holding a runnable `name`, the way a shell resolves a
/// command (a non-executable file of that name is skipped).
fn find_on_path(name: &str) -> Option<std::path::PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| crate::chromium::is_executable(p))
}

/// What `browser::doctor` tells an operator whose engine binary is missing.
pub fn missing_executable_issue(cfg: &WorkerConfig) -> DoctorIssue {
    let configured = (!cfg.executable.is_empty())
        .then(|| format!("configured executable '{}' does not exist", cfg.executable));
    match cfg.engine {
        BrowserEngine::Chromium => match configured {
            Some(what) => DoctorIssue {
                what,
                enable_how: "fix or clear the worker config `executable` (empty auto-detects)"
                    .to_string(),
            },
            None => DoctorIssue {
                what: format!(
                    "{}: no Chromium/Chrome install found",
                    crate::chromium::MISSING_CODE
                ),
                enable_how: crate::chromium::install_advice(),
            },
        },
        BrowserEngine::Lightpanda => DoctorIssue {
            what: configured.unwrap_or_else(|| "no `lightpanda` binary found on PATH".to_string()),
            enable_how: "install it with `brew install lightpanda-io/browser/lightpanda` or \
                         download the nightly binary from \
                         https://github.com/lightpanda-io/browser/releases/tag/nightly and \
                         put it on PATH, or point the worker config `executable` at it"
                .to_string(),
        },
        BrowserEngine::Obscura => DoctorIssue {
            what: configured.unwrap_or_else(|| "no `obscura` binary found on PATH".to_string()),
            enable_how: "call browser::obscura::install (the worker also installs it on the \
                         first Obscura launch), or download a release archive from \
                         https://github.com/h4ckf0r0day/obscura/releases (the default build, \
                         which renders) and put `obscura` on PATH, or point the worker config \
                         `executable` at it"
                .to_string(),
        },
    }
}

/// `<binary> --version`, first line. Blocking; call from spawn_blocking.
pub fn chromium_version(path: &std::path::Path) -> Option<String> {
    engine_version(BrowserEngine::Chromium, path)
}

/// The engine binary's version line: `chrome --version` / `obscura
/// --version`, or `lightpanda version` (its CLI takes subcommands,
/// `--version` is an unknown command).
/// Blocking; call from spawn_blocking.
pub fn engine_version(engine: BrowserEngine, path: &std::path::Path) -> Option<String> {
    let arg = match engine {
        BrowserEngine::Chromium | BrowserEngine::Obscura => "--version",
        BrowserEngine::Lightpanda => "version",
    };
    let output = std::process::Command::new(path).arg(arg).output().ok()?;
    first_line(&output.stdout)
}

/// [`chromium_version`] for async callers, bounded by `limit`: a binary that
/// hangs on `--version` is killed and counts as printing no version.
pub async fn chromium_version_within(
    path: &std::path::Path,
    limit: std::time::Duration,
) -> Option<String> {
    let output = tokio::process::Command::new(path)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(limit, output).await.ok()?.ok()?;
    first_line(&output.stdout)
}

fn first_line(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_probe_that_hangs_is_cut_off() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("browser-doctor-hang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (hangs, prints) = (dir.join("hangs"), dir.join("prints"));
        std::fs::write(&hangs, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::write(&prints, "#!/bin/sh\necho 'Chromium 1.2.3'\n").unwrap();
        for script in [&hangs, &prints] {
            std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let limit = std::time::Duration::from_millis(300);
        let started = std::time::Instant::now();
        assert_eq!(chromium_version_within(&hangs, limit).await, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(
            chromium_version_within(&prints, std::time::Duration::from_secs(5)).await,
            Some("Chromium 1.2.3".to_string())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn configured_missing_executable_is_none() {
        let cfg = WorkerConfig {
            executable: "/definitely/not/a/real/chromium".to_string(),
            ..WorkerConfig::default()
        };
        assert!(detect_executable(&cfg).is_none());
    }

    #[test]
    fn lightpanda_resolves_from_path_or_reports_how_to_get_it() {
        let dir = std::env::temp_dir().join(format!("browser-doctor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join(LIGHTPANDA_BINARY);
        std::fs::write(&bin, "").unwrap();
        let path = std::env::join_paths([dir.clone()]).unwrap();
        let cfg = WorkerConfig {
            engine: BrowserEngine::Lightpanda,
            ..WorkerConfig::default()
        };
        let found = std::env::split_paths(&path)
            .map(|d| d.join(LIGHTPANDA_BINARY))
            .find(|p| p.is_file());
        assert_eq!(found, Some(bin));
        assert!(
            missing_executable_issue(&cfg)
                .enable_how
                .contains("lightpanda-io/browser/releases")
        );
        let obscura = WorkerConfig {
            engine: BrowserEngine::Obscura,
            ..WorkerConfig::default()
        };
        assert!(
            missing_executable_issue(&obscura)
                .enable_how
                .contains("h4ckf0r0day/obscura/releases")
        );
        let chromium = missing_executable_issue(&WorkerConfig::default());
        assert!(chromium.what.starts_with(crate::chromium::MISSING_CODE));
        assert!(chromium.enable_how.contains("browser::chromium::install"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
