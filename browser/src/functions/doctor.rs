//! `browser::doctor` — read-only environment diagnostics. Reports what the
//! worker can and cannot do right now and how to enable what is degraded.
//! Never launches a browser; the only side effect is running the detected
//! binary with `--version`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::chromium::Source;
use crate::config::{BrowserEngine, WorkerConfig};
use crate::recorder::encoder::{self, Ffmpeg, Format};

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DoctorInput {}

/// One degraded capability plus the way to enable it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DoctorIssue {
    pub what: String,
    pub enable_how: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PinnedChromium {
    pub executable: String,
    pub sha256: String,
    /// `start` wins over `settings`.
    pub from: crate::configuration::PinnedBy,
    /// Why it draws nothing. Absent when the program is there and has this
    /// checksum.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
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
    /// The one Chromium that draws documents, where the worker's start options
    /// or its settings name one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_chromium: Option<PinnedChromium>,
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
    /// How many proxies an incognito tab may be opened through
    /// (`allowed_proxies`); 0 = per-tab proxies are off.
    pub allowed_proxy_count: u64,
    /// Whether browser::recording::start can record a tab of the configured
    /// engine: it draws the page, and ffmpeg is on PATH and makes mp4. When
    /// false, one of `issues` says why and what to do.
    pub recording_available: bool,
    pub issues: Vec<DoctorIssue>,
}

/// The Chromium that is pinned for drawing now, and whether it can draw.
pub async fn pinned_chromium(
    iii: &iii_sdk::IIIClient,
    known: std::sync::Arc<WorkerConfig>,
) -> Option<PinnedChromium> {
    let named = known.render_chromium.clone();
    let (pin, problem) = match crate::configuration::for_drawing(iii, known, false).await {
        Ok(now) => {
            let pin = now.render_chromium.clone()?;
            let problem = crate::html_render::pin_problem(&pin).await;
            (pin, problem)
        }
        Err(error) => (named?, Some(error)),
    };
    Some(PinnedChromium {
        executable: pin.executable,
        sha256: pin.sha256,
        from: crate::configuration::pinned_by(),
        problem,
    })
}

/// Why a tab cannot be recorded right now, or None when it can: what a
/// screen shows before the person presses record.
pub async fn recording_issue(cfg: &WorkerConfig) -> Option<DoctorIssue> {
    if cfg.engine == BrowserEngine::Lightpanda {
        return Some(DoctorIssue {
            what: "Lightpanda draws no page, so its tabs cannot be recorded".to_string(),
            enable_how: "set the worker config `engine` to chromium or obscura; a tab attached \
                         from a Chromium that runs already can be recorded as it is"
                .to_string(),
        });
    }
    let found = match Ffmpeg::find().await {
        Ok(ffmpeg) => ffmpeg.check(Format::Mp4),
        Err(error) => Err(error),
    };
    found.err().map(|what| DoctorIssue {
        what,
        enable_how: encoder::MISSING_HOW.to_string(),
    })
}

/// How scraping's Chromium gets its sandbox back, whichever Chromium it is.
pub const SCRAPING_SANDBOX_HOW: &str = "allow unprivileged user, PID and network namespaces (in \
     a container, its seccomp profile must allow `CLONE_NEWUSER`, `CLONE_NEWPID`, `CLONE_NEWNET` \
     and `chroot`, some profiles the latter only with the capability `SYS_CHROOT`), or, where user \
     namespaces stay denied, use a distribution Chromium whose `chrome-sandbox` belongs to root \
     with mode 4755, in a worker that runs without `no_new_privs`";

/// Scraping without its sandbox: it may use another Chromium than the tabs,
/// and goes without one where they don't.
pub(crate) fn scraping_sandbox_issue(cfg: &WorkerConfig) -> Option<DoctorIssue> {
    let lasts = crate::scrapling::raw_browser::without_sandbox(cfg)?;
    Some(unsandboxed_scraping(crate::chromium::runs_as_root(), lasts))
}

fn unsandboxed_scraping(as_root: bool, lasts: bool) -> DoctorIssue {
    DoctorIssue {
        what: "scraping runs Chromium without its sandbox: browser::dynamic-fetch, \
               browser::stealthy-fetch, browser::screenshot-url, browser::auto-fetch and \
               browser::crawl where they open a browser, and the browser scraping sessions"
            .to_string(),
        enable_how: match (as_root, lasts) {
            (true, _) => "run the worker as a user other than root: Chromium has no sandbox for \
                          root on Linux"
                .to_string(),
            (false, true) => format!("{SCRAPING_SANDBOX_HOW}; then restart the worker"),
            (false, false) => format!(
                "this may pass: scraping tries the sandbox again at its next start. If it \
                 stays, {SCRAPING_SANDBOX_HOW}"
            ),
        },
    }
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

/// The same for a launch, which other tabs wait for: None from a wrapper that
/// has not said it in two seconds, and nothing of that is left running.
pub async fn version_soon(path: &std::path::Path) -> Option<String> {
    let mut command = tokio::process::Command::new(path);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().ok()?;
    let mut said = child.stdout.take()?.take(4_096);
    let mut line = Vec::new();
    let reads = async { said.read_to_end(&mut line).await };
    let read = tokio::time::timeout(std::time::Duration::from_secs(2), reads).await;
    // Whoever closed its output may still go on.
    let one = std::time::Duration::from_secs(1);
    let ended = read.is_ok() && tokio::time::timeout(one, child.wait()).await.is_ok();
    if !ended {
        // It has an id until somebody has waited for it, and until then the
        // group's is nobody else's.
        #[cfg(unix)]
        if let Some(group) = child.id() {
            // SAFETY: plain libc call on the group of a child spawned above as
            // its leader and not waited on.
            unsafe {
                libc::kill(-(group as i32), libc::SIGKILL);
            }
        }
        let _ = child.kill().await;
    }
    if read.is_err() {
        tracing::warn!(path = %path.display(), "it did not say its version in time");
        return None;
    }
    let line = String::from_utf8_lossy(&line);
    let line = line.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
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
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_missing_executable_is_none() {
        let cfg = WorkerConfig {
            executable: "/definitely/not/a/real/chromium".to_string(),
            ..WorkerConfig::default()
        };
        assert!(detect_executable(&cfg).is_none());
    }

    #[test]
    fn doctor_names_scraping_when_it_runs_without_the_sandbox() {
        for (as_root, lasts, says) in [
            (true, true, "a user other than root"),
            (false, true, "then restart the worker"),
            (false, false, "tries the sandbox again"),
        ] {
            let issue = unsandboxed_scraping(as_root, lasts);
            for id in ["dynamic-fetch", "stealthy-fetch", "screenshot-url", "crawl"] {
                assert!(issue.what.contains(id), "{}", issue.what);
            }
            let how = issue.enable_how;
            assert!(how.contains(says), "{how}");
            assert_eq!(how.contains("CLONE_NEWUSER"), !as_root, "{how}");
            assert_eq!(how.contains("CLONE_NEWPID"), !as_root, "{how}");
            assert_eq!(how.contains("CLONE_NEWNET"), !as_root, "{how}");
            assert_eq!(how.contains("SYS_CHROOT"), !as_root, "{how}");
            assert_eq!(how.contains("restart"), lasts && !as_root, "{how}");
            // Scraping may use one the person installed or named.
            assert!(!how.contains("the downloaded Chromium"), "{how}");
        }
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

    /// A wrapper that hangs gives no version, and neither it nor what it
    /// started is left.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_that_never_comes_leaves_nothing_behind() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("browser-version-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, does: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{does}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let says = script("says", "echo 'Chromium 151.0.1.2 '; echo more");
        assert_eq!(
            version_soon(&says).await.as_deref(),
            Some("Chromium 151.0.1.2")
        );
        assert_eq!(version_soon(&dir.join("none")).await, None);

        let pids = "echo $$ $! > \"$0.pids\"";
        let hangs = script("hangs", &format!("sleep 60 & {pids}; wait"));
        // It says it, ends its output and goes on.
        let goes_on = format!("sleep 60 >&- & {pids}; echo Chromium 1; exec >&-; wait");
        let goes_on = script("goes-on", &goes_on);
        for (path, version, most) in [(hangs, None, 4_000), (goes_on, Some("Chromium 1"), 3_000)] {
            let start = std::time::Instant::now();
            assert_eq!(version_soon(&path).await.as_deref(), version);
            let took = start.elapsed().as_millis();
            assert!((900..most).contains(&took), "{took}");
            let pids = std::fs::read_to_string(path.with_extension("pids")).unwrap();
            assert_eq!(pids.split_whitespace().count(), 2);
            for pid in pids.split_whitespace() {
                let pid: i32 = pid.parse().unwrap();
                // SAFETY: plain libc call that sends nothing.
                while unsafe { libc::kill(pid, 0) } == 0 {
                    assert!(start.elapsed().as_secs() < 10, "{pid} is still there");
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
