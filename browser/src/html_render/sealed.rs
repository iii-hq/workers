//! A Chromium with no way out, for pages somebody else wrote.
//!
//! It is a process of its own, not a context of the tabs' browser, because
//! what seals it exists only for a whole process: the proxy that leads
//! nowhere covers a context, but a WebRTC connection goes past it (a page in
//! a proxied context of a plain Chromium 151 reached a STUN server), and so
//! can a name that is looked up. And a page that never ends goes with its
//! process, which nobody else is using.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::chromium;
use crate::config::{BrowserEngine, WorkerConfig};
use crate::pdf_render::RenderProxy;
use crate::scrapling::cdp::{CdpClient, CdpError, CdpSession};

/// A launch that takes longer has failed.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Processes that were killed are gone in milliseconds.
const END_TIMEOUT: Duration = Duration::from_secs(2);
/// Closing a page that works takes milliseconds.
const DISPOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// Most memory for one page's browser, all its processes together. An
/// ordinary screen takes about 200 MiB; 40 megapixels of noise in a canvas,
/// 1.7 GiB.
pub(super) const MAX_MEMORY: u64 = 2 * 1024 * 1024 * 1024;
const MEMORY_CHECK: Duration = Duration::from_millis(200);

/// What the browser does by itself (updates, sync, casting, reporting) is off:
/// it would find no network, and only take time.
const ARGS: &[&str] = &[
    "--headless=new",
    "--proxy-bypass-list=<-loopback>",
    "--host-resolver-rules=MAP * ~NOTFOUND",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--force-webrtc-ip-handling-policy",
    "--disable-quic",
    "--disable-features=DialMediaRouteProvider,MediaRouter,OptimizationHints,PaintHolding,Translate",
    "--deny-permission-prompts",
    "--disable-background-networking",
    "--disable-client-side-phishing-detection",
    "--disable-component-extensions-with-background-pages",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-domain-reliability",
    "--disable-extensions",
    "--disable-field-trial-config",
    "--disable-sync",
    "--metrics-recording-only",
    "--no-pings",
    "--no-service-autorun",
    // Nobody is there to be asked anything.
    "--no-default-browser-check",
    "--no-first-run",
    "--password-store=basic",
    "--use-mock-keychain",
    "--disable-breakpad",
    "--disable-search-engine-choice-screen",
    // The same picture on every machine, whole when it is taken.
    "--disable-gpu",
    "--enable-unsafe-swiftshader",
    "--disable-checker-imaging",
    "--force-color-profile=srgb",
    "--font-render-hinting=none",
    "--hide-scrollbars",
    "--mute-audio",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--disable-dev-shm-usage",
];

/// The browser's folder, gone when this drops.
struct Profile(PathBuf);

impl Profile {
    fn new() -> Result<Self, String> {
        let path =
            std::env::temp_dir().join(format!("browser-render-{}", uuid::Uuid::new_v4().simple()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        Ok(Self(path))
    }

    fn log(&self) -> std::io::Result<std::fs::File> {
        std::fs::File::options()
            .read(true)
            .append(true)
            .create_new(true)
            .open(self.0.join("stderr.log"))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Windows keeps a file while a process that ends has it open.
        until(|| {
            let _ = std::fs::remove_dir_all(&self.0);
            !self.0.exists()
        });
    }
}

/// Asks until it is so, for [`END_TIMEOUT`] at most.
fn until(so: impl Fn() -> bool) {
    let from = std::time::Instant::now();
    while !so() && from.elapsed() < END_TIMEOUT {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Dropping it ends its processes.
pub(super) struct Sealed {
    client: CdpClient,
    #[cfg(not(unix))]
    child: std::process::Child,
    executable: PathBuf,
    // Dropped after `Drop` ended the processes that use them.
    _profile: Profile,
    _proxy: RenderProxy,
}

impl Drop for Sealed {
    fn drop(&mut self) {
        // The renderers are in the browser's group. One in an endless loop
        // would notice only after a while that its browser went.
        #[cfg(unix)]
        let group = self.client.process_id().map(|pid| -(pid as i32));
        #[cfg(unix)]
        if let Some(group) = group {
            // SAFETY: plain libc call on the group of a child this process
            // spawned as its leader and has not waited on.
            unsafe {
                libc::kill(group, libc::SIGKILL);
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let _ = self.client.close();
        // Only the browser itself was waited for. Until the others are gone
        // they hold their memory, and write in the folder that goes next.
        #[cfg(unix)]
        if let Some(group) = group {
            // SAFETY: signal 0 only asks whether the group has a process.
            until(|| unsafe { libc::kill(group, 0) } != 0);
        }
    }
}

/// Which Chromium to launch. Pages are drawn by Chromium whatever engine the
/// tabs run on, so another engine's `executable` is not looked at.
fn executable(config: &WorkerConfig) -> Result<chromium::Resolved, String> {
    let other;
    let config = if config.engine == BrowserEngine::Chromium {
        config
    } else {
        other = WorkerConfig {
            engine: BrowserEngine::Chromium,
            executable: String::new(),
            ..config.clone()
        };
        &other
    };
    chromium::resolve_executable(config).ok_or_else(|| chromium::missing_error(config))
}

impl Sealed {
    pub(super) async fn launch(config: &WorkerConfig) -> Result<Self, String> {
        let resolved = executable(config)?;
        let no_sandbox = chromium::needs_no_sandbox(&resolved);
        match Self::start(&resolved.path, no_sandbox).await {
            Err(error)
                if !no_sandbox
                    && crate::session::sandbox_abort_on_cache_copy(&resolved, &error) =>
            {
                tracing::warn!(%error, "chromium has no usable sandbox here; relaunching without it");
                Self::start(&resolved.path, true).await
            }
            started => started,
        }
    }

    async fn start(executable: &Path, no_sandbox: bool) -> Result<Self, String> {
        let profile = Profile::new()?;
        let proxy =
            RenderProxy::reserve().map_err(|e| format!("failed to reserve a render proxy: {e}"))?;
        let nowhere = proxy
            .address()
            .map_err(|e| format!("failed to reserve a render proxy: {e}"))?;
        // Read through this handle: after a failed launch the folder is gone.
        let log = profile
            .log()
            .map_err(|e| format!("cannot write in the browser's folder: {e}"))?;
        let stderr = log
            .try_clone()
            .map_err(|e| format!("cannot write in the browser's folder: {e}"))?;
        let mut command = Command::new(executable);
        command
            .args(ARGS)
            .arg(format!("--proxy-server={nowhere}"))
            .arg(format!("--user-data-dir={}", profile.0.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr);
        if no_sandbox {
            command.arg("--no-sandbox");
        }
        let started = async {
            let sealed = Self::spawn(command, executable, profile, proxy).await?;
            sealed.spend_the_external_address().await?;
            Ok::<_, CdpError>(sealed)
        };
        match tokio::time::timeout(LAUNCH_TIMEOUT, started).await {
            Ok(Ok(sealed)) => Ok(sealed),
            Ok(Err(error)) => Err(format!(
                "failed to launch Chromium: {error}{}",
                last_words(log)
            )),
            Err(_) => Err(format!(
                "failed to launch Chromium: it said nothing for {} s",
                LAUNCH_TIMEOUT.as_secs()
            )),
        }
    }

    #[cfg(unix)]
    async fn spawn(
        mut command: Command,
        executable: &Path,
        profile: Profile,
        proxy: RenderProxy,
    ) -> Result<Self, CdpError> {
        use std::os::unix::process::CommandExt;

        // A group of its own, to end every process at once. The pipe is what
        // keeps Chromium alive: it goes with this worker, however that ends.
        command.process_group(0).arg("about:blank");
        let client = CdpClient::launch_pipe(&mut command)?;
        Ok(Self {
            client,
            executable: executable.to_path_buf(),
            _profile: profile,
            _proxy: proxy,
        })
    }

    /// No pipe there: Chromium picks a loopback port and writes it, with a
    /// secret path, in its folder.
    #[cfg(not(unix))]
    async fn spawn(
        mut command: Command,
        executable: &Path,
        profile: Profile,
        proxy: RenderProxy,
    ) -> Result<Self, CdpError> {
        let mut child = command
            .arg("--remote-debugging-port=0")
            .arg("about:blank")
            .spawn()
            .map_err(|error| CdpError::Transport(format!("launching Chrome: {error}")))?;
        let port = profile.0.join("DevToolsActivePort");
        let connected = loop {
            if let Ok(text) = std::fs::read_to_string(&port)
                && let Some((port, path)) = text.trim().split_once('\n')
            {
                let url = format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                break CdpClient::connect_websocket_url(&url).await;
            }
            if let Ok(Some(status)) = child.try_wait() {
                break Err(CdpError::Transport(format!("Chrome ended: {status}")));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        match connected {
            Ok(client) => Ok(Self {
                client,
                child,
                executable: executable.to_path_buf(),
                _profile: profile,
                _proxy: proxy,
            }),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    /// `mailto:` and its like leave the browser for the person's own programs,
    /// and no policy of the page stops a page from going there. Chromium lets
    /// one through and no other until somebody touches a page, which nobody
    /// does here: so the one goes, before any page, to an address no program has.
    async fn spend_the_external_address(&self) -> Result<(), CdpError> {
        let targets = self.client.send("Target.getTargets", json!({}))?.await?;
        let page = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|target| target["type"] == "page")
            .and_then(|target| target["targetId"].as_str())
            .ok_or_else(|| CdpError::Transport("Chromium opened no page".into()))?;
        let session = self.attach(page).await?;
        // It answers that it didn't go, which is what it does with any of these.
        session
            .send("Page.navigate", json!({ "url": "iii-nowhere:" }))?
            .await
            .map(|_| ())
    }

    pub(super) async fn attach(&self, target: &str) -> Result<CdpSession, CdpError> {
        let attached = self
            .client
            .send(
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
            )?
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| CdpError::InvalidMessage("Chromium gave no session".into()))?;
        Ok(self.client.session(session))
    }

    pub(super) async fn call(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.client.send(method, params)?.await
    }

    /// Closes a drawn page's context. `false` when it didn't go: the browser
    /// is then not one to draw another page in.
    pub(super) async fn dispose(&self, context: &str) -> bool {
        let gone = self.call(
            "Target.disposeBrowserContext",
            json!({ "browserContextId": context }),
        );
        matches!(tokio::time::timeout(DISPOSE_TIMEOUT, gone).await, Ok(Ok(_)))
    }

    /// Whether it still runs, and is the Chromium `config` asks for now.
    pub(super) fn serves(&self, config: &WorkerConfig) -> bool {
        !self.client.is_closed()
            && executable(config).is_ok_and(|resolved| resolved.path == self.executable)
    }

    /// Ends when the browser's processes hold more than [`MAX_MEMORY`].
    pub(super) async fn eats_too_much(&self) {
        loop {
            tokio::time::sleep(MEMORY_CHECK).await;
            let held = self.client.process_id().and_then(memory);
            if held.is_some_and(|held| held > MAX_MEMORY) {
                return;
            }
        }
    }
}

/// What Chromium wrote before it ended, for the launch error.
fn last_words(mut log: std::fs::File) -> String {
    use std::io::{Read, Seek};

    let mut text = Vec::new();
    let _ = log.rewind();
    let _ = log.take(64 * 1024).read_to_end(&mut text);
    let text = String::from_utf8_lossy(&text);
    let words = text.trim();
    if words.is_empty() {
        return String::new();
    }
    format!(": {}", crate::session::truncate(words, 2_000))
}

/// The bytes a group of processes holds: its own and those it shares, not the
/// files it has open (the browser itself, mapped in each). `None` where the
/// system has no cheap way to say; the deadline still ends the page there.
#[cfg(target_os = "linux")]
fn memory(group: u32) -> Option<u64> {
    let mut kib = 0;
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let path = entry.path();
        // `pid (name) state parent group ...`: the name may hold anything.
        let in_group = std::fs::read_to_string(path.join("stat")).is_ok_and(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(2)?.parse().ok())
                == Some(group)
        });
        if !in_group {
            continue;
        }
        let status = std::fs::read_to_string(path.join("status")).unwrap_or_default();
        kib += status
            .lines()
            .filter_map(|line| {
                line.strip_prefix("RssAnon:")
                    .or(line.strip_prefix("RssShmem:"))
            })
            .filter_map(|held| held.trim().trim_end_matches(" kB").parse::<u64>().ok())
            .sum::<u64>();
    }
    Some(kib * 1024)
}

#[cfg(not(target_os = "linux"))]
fn memory(_group: u32) -> Option<u64> {
    None
}
