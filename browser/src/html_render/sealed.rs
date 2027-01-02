//! A Chromium with no way out, for pages somebody else wrote.
//!
//! It is a process of its own, not a context of the tabs' browser, because
//! what seals it exists only for a whole process: the proxy that leads
//! nowhere covers a context, but a WebRTC connection goes past it (a page in
//! a proxied context of a plain Chromium 151 reached a STUN server), and so
//! can a name that is looked up. And a page that never ends goes with its
//! process, which nobody else is using.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::pinned::{Mark, Pinned};
use super::{Turn, room, sandbox};
use crate::chromium;
use crate::config::{BrowserEngine, WorkerConfig};
use crate::pdf_render::RenderProxy;
use crate::scrapling::cdp::{CdpClient, CdpError, CdpSession, EventReceiver};

/// A launch that takes longer has failed.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Processes that were killed are gone in milliseconds.
const END_TIMEOUT: Duration = Duration::from_secs(2);
/// Closing a page that works takes milliseconds.
const DISPOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long what a closed page took may take to be given back. Most is by
/// then; a gigabyte of textures takes about a second, and another browser
/// starts sooner.
const CLEAN_TIMEOUT: Duration = Duration::from_millis(300);
const CLEAN_CHECK: Duration = Duration::from_millis(10);
/// How long a page's process may take to close itself in.
const SANDBOX_TIMEOUT: Duration = Duration::from_secs(2);
/// How long Chromium may take to answer how it runs, all of it.
const SANDBOX_ANSWER: Duration = Duration::from_secs(5);
/// Looking at every process takes over a millisecond, and a page with a few
/// workers takes a gigabyte between two looks; looking at what is free takes
/// microseconds.
const MEMORY_CHECK: Duration = Duration::from_millis(200);
const FREE_CHECK: Duration = Duration::from_millis(5);
/// Most that a browser may hold over what it started with and still draw
/// another page, which has [`room::MOST`] for both.
const MAX_LEFT: u64 = 256 * 1024 * 1024;

/// How a browser's folder is called, and the file in it that says that it is
/// one: locked for as long as the folder is in use.
const FOLDER: &str = "browser-render-";
const OWNER: &str = "in-use.log";

/// What the browser does by itself (updates, sync, casting, reporting) is off:
/// it would find no network, and only take time.
const ARGS: &[&str] = &[
    "--headless=new",
    "--proxy-bypass-list=<-loopback>",
    "--host-resolver-rules=MAP * ~NOTFOUND",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--force-webrtc-ip-handling-policy",
    "--disable-quic",
    // The spare renderer too: every process that runs a page is of a page.
    "--disable-features=DialMediaRouteProvider,MediaRouter,OptimizationHints,PaintHolding,SpareRendererForSitePerProcess,Translate",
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
struct Profile {
    path: PathBuf,
    owner: File,
}

impl Profile {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("{FOLDER}{}", uuid::Uuid::new_v4().simple()));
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
        match Self::claim(&path) {
            Ok(owner) => Ok(Self { path, owner }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&path);
                Err(format!("cannot write in {}: {e}", path.display()))
            }
        }
    }

    fn claim(path: &Path) -> std::io::Result<File> {
        let new = path.join("new.log");
        let owner = File::options()
            .read(true)
            .append(true)
            .create_new(true)
            .open(&new)?;
        // It gets the name `sweep` looks for only once it is locked. Where
        // files have no locks it never does, and the folder is nobody's to sweep.
        if owner.try_lock().is_ok() {
            std::fs::rename(new, path.join(OWNER))?;
        }
        Ok(owner)
    }

    /// Where Chromium writes what goes wrong. The lock goes with the file:
    /// a Chromium that still ends when its worker is gone holds its folder.
    #[cfg(unix)]
    fn log(&self) -> std::io::Result<File> {
        self.owner.try_clone()
    }

    /// Nobody else can write in a locked file there.
    #[cfg(not(unix))]
    fn log(&self) -> std::io::Result<File> {
        File::options()
            .read(true)
            .append(true)
            .create_new(true)
            .open(self.path.join("stderr.log"))
    }
}

/// Removes the folders whose worker was killed, and whose browser ended with
/// it. Another worker's on this machine are locked.
pub(super) fn sweep() {
    let Ok(folders) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for folder in folders.flatten() {
        let named = folder.file_name().to_string_lossy().starts_with(FOLDER);
        if !named || !is_ours(&folder) {
            continue;
        }
        let free = File::open(folder.path().join(OWNER)).is_ok_and(|it| it.try_lock().is_ok());
        if free && let Err(error) = std::fs::remove_dir_all(folder.path()) {
            tracing::warn!(%error, folder = %folder.path().display(), "a killed worker's browser folder stays");
        }
    }
}

/// Whether it is a folder, no link, of the person who runs this.
fn is_ours(folder: &std::fs::DirEntry) -> bool {
    // Not the target's of a link, for both.
    let Ok(about) = folder.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: it only answers.
        if about.uid() != unsafe { libc::geteuid() } {
            return false;
        }
    }
    about.is_dir()
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Windows keeps a file while a process that ends has it open.
        until(|| {
            let _ = std::fs::remove_dir_all(&self.path);
            !self.path.exists()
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

/// A Chromium that draws pages. Dropping it ends its processes.
pub(super) struct Sealed {
    client: CdpClient,
    executable: PathBuf,
    /// Set for the one the settings pin.
    pinned: Option<Mark>,
    kind: Kind,
    /// What it had before any page.
    first: Held,
    running: Option<Running>,
}

/// Which Chromium draws, and how it is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// The one the worker's settings lead to, without its sandbox where the
    /// machine lets it have none.
    Any,
    /// Whichever of [`chromium::resolve_for_strangers`] runs in a sandbox,
    /// looked at while it runs, with none of the worker's environment but what
    /// a browser needs.
    Sandboxed,
}

impl Kind {
    /// What drew without having to be in a sandbox, or saw the worker's
    /// environment, never gets a page that asks for more.
    fn serves(self, asked: Self) -> bool {
        self == asked
    }

    fn executables(self, config: &WorkerConfig) -> Result<Vec<chromium::Resolved>, String> {
        let found = match self {
            Self::Any => vec![executable(config)?],
            Self::Sandboxed => chromium::resolve_for_strangers(),
        };
        if found.is_empty() {
            return Err(format!(
                "{}: no Chromium was found that may draw this page; call \
                 browser::chromium::install, or install Google Chrome or Chromium",
                chromium::MISSING_CODE
            ));
        }
        Ok(found)
    }
}

/// What a sandboxed one sees of the worker's environment: where programs,
/// temporary files, its language, the time zone, the fonts and, on Windows, the
/// system are.
const ENVIRONMENT: &[&str] = &[
    "PATH",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
    "TZ",
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
];
/// These lead into its own folder.
const FOLDERS: &[&str] = &["HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA"];

/// What a browser runs and holds.
struct Held {
    /// Its processes that run pages. When it draws none: the one of the empty
    /// tab it opens with and, in some versions, one of the browser's own
    /// address bar.
    pages: Vec<u64>,
    /// `None` where the system has no cheap way to say.
    memory: Option<u64>,
}

impl Held {
    /// What it has before any page, when it shows `shown` of its own. A
    /// process more than those is a spare, for the first page to take. Which
    /// one can't be told, so none is taken for the browser's own.
    fn before_any_page(mut self, shown: usize) -> Self {
        if self.pages.len() > shown {
            self.pages.clear();
        }
        self
    }

    /// Whether nothing of a page is left in `now`.
    fn is_all_of(&self, now: &Held) -> bool {
        let left = now
            .memory
            .zip(self.memory)
            .map(|(now, first)| now.saturating_sub(first));
        now.pages.iter().all(|page| self.pages.contains(page))
            && left.is_none_or(|left| left <= MAX_LEFT)
    }
}

impl Drop for Sealed {
    /// Its processes are waited for, and its folder removed, where nothing
    /// else has to wait: this may drop on a thread that runs other calls.
    fn drop(&mut self) {
        let running = self.running.take();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn_blocking(move || drop(running));
        }
    }
}

/// The browser's processes and what is theirs. Dropping it ends them, and
/// waits until they are gone.
struct Running {
    client: CdpClient,
    #[cfg(unix)]
    group: i32,
    #[cfg(not(unix))]
    _child: Child,
    // Dropped after the processes that use them.
    _profile: Profile,
    _proxy: RenderProxy,
    /// The turn of the page it draws, which passes on when all this is gone.
    turn: Option<Turn>,
    /// Held by who measures its processes.
    measured: Arc<Mutex<()>>,
}

/// Ended when it drops, also when the launch gives up on it halfway.
#[cfg(not(unix))]
struct Child(std::process::Child);

#[cfg(not(unix))]
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The renderers go with it. One in an endless loop would notice only
        // after a while that its browser went.
        let _ = self.client.close();
        // Only the browser itself was waited for. Until the others are gone
        // they hold their memory, and write in the folder that goes next.
        // SAFETY: signal 0 only asks whether the group has a process.
        #[cfg(unix)]
        until(|| unsafe { libc::kill(-self.group, 0) } != 0);
        // Nor is it free while somebody still counts it.
        let _done = self.measured.lock();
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

/// Whether a Chromium that didn't start says that its sandbox is why. One of
/// these is what [`chromium::is_no_usable_sandbox`] knows; the others are a
/// container's, where the tabs' Chromium is not started again without one.
fn ended_for_its_sandbox(error: &str) -> bool {
    chromium::is_no_usable_sandbox(error)
        || error.contains("Failed to move to new namespace")
        || error.contains("SUID sandbox helper binary was found, but is not configured correctly")
}

fn no_sandbox_here() -> String {
    format!(
        "no_sandbox: this page is only drawn by a Chromium that runs in its sandbox, and none \
         that was found does; {}",
        chromium::ALLOW_SANDBOX_HOW
    )
}

impl Sealed {
    pub(super) async fn launch(
        config: &WorkerConfig,
        kind: Kind,
        pinned: Option<Pinned>,
        turn: &Turn,
    ) -> Result<Self, String> {
        if kind == Kind::Sandboxed && !sandbox::CAN_TELL {
            return Err(
                "no_sandbox: this page is only drawn where the worker can see that Chromium \
                 runs in its sandbox, and so far it can on Linux only"
                    .to_owned(),
            );
        }
        if let Some(pinned) = pinned {
            let pinned = pinned.check().await?;
            let found = chromium::Resolved {
                path: pinned.path.clone(),
                source: chromium::Source::Configured,
            };
            return Self::launch_sandboxed(&[found], Some(&pinned), turn).await;
        }
        let found = kind.executables(config)?;
        match kind {
            Kind::Any => Self::launch_any(&found[0], turn).await,
            Kind::Sandboxed => Self::launch_sandboxed(&found, None, turn).await,
        }
    }

    async fn launch_any(resolved: &chromium::Resolved, turn: &Turn) -> Result<Self, String> {
        let no_sandbox = chromium::needs_no_sandbox(resolved);
        let launched = match Self::start(&resolved.path, None, Kind::Any, no_sandbox, turn).await {
            Err(error)
                if !no_sandbox
                    && crate::session::sandbox_abort_on_cache_copy(resolved, &error, true) =>
            {
                tracing::warn!(%error, "chromium has no usable sandbox here; relaunching without it");
                Self::start(&resolved.path, None, Kind::Any, true, turn).await
            }
            started => started,
        };
        launched.map_err(|error| format!("failed: {error}"))
    }

    /// The first of `found` that starts and runs in a sandbox. None is ever
    /// started without one, and what each says of itself is not taken for it.
    async fn launch_sandboxed(
        found: &[chromium::Resolved],
        pinned: Option<&Pinned>,
        turn: &Turn,
    ) -> Result<Self, String> {
        let mut no_sandbox = false;
        let mut failed = None;
        for resolved in found {
            if chromium::needs_no_sandbox(resolved) {
                no_sandbox = true;
                continue;
            }
            let start = Self::start(&resolved.path, pinned, Kind::Sandboxed, false, turn);
            let error = match start.await {
                Ok(sealed) => match sealed.is_sandboxed().await {
                    Ok(true) if !sealed.runs(pinned) => {
                        sealed.end().await;
                        "another program than the pinned one runs in it".to_owned()
                    }
                    Ok(true) => return Ok(sealed),
                    Ok(false) => {
                        tracing::warn!(chromium = %resolved.path.display(), "it runs without a sandbox, so it draws no page of a stranger");
                        sealed.end().await;
                        no_sandbox = true;
                        continue;
                    }
                    Err(error) => {
                        sealed.end().await;
                        error.to_string()
                    }
                },
                Err(error) => error,
            };
            tracing::warn!(chromium = %resolved.path.display(), %error, "it draws no page of a stranger");
            if ended_for_its_sandbox(&error) {
                no_sandbox = true;
            } else {
                failed = Some(error);
            }
        }
        match failed {
            Some(error) if !no_sandbox => Err(format!("failed: {error}")),
            _ => Err(no_sandbox_here()),
        }
    }

    /// Whether every process that runs a page is in a sandbox now. An error
    /// when Chromium doesn't say: that is another thing than none.
    pub(super) async fn is_sandboxed(&self) -> Result<bool, CdpError> {
        let look = async { Ok(self.is_closed_in().await? && self.says_sandboxed().await?) };
        tokio::time::timeout(SANDBOX_ANSWER, look)
            .await
            .unwrap_or_else(|_| {
                Err(CdpError::Transport(format!(
                    "it didn't say how it runs for {} s",
                    SANDBOX_ANSWER.as_secs()
                )))
            })
    }

    /// Whether the browser is the pinned program, where there is one. It
    /// starts its other processes from the file it runs itself; those that run
    /// pages close themselves in so far that nobody can ask which.
    fn runs(&self, pinned: Option<&Pinned>) -> bool {
        pinned.is_none_or(|pinned| {
            let browser = self.client.process_id();
            browser.is_some_and(|process| pinned.runs_as(process))
        })
    }

    /// By the system's word. A process that starts closes itself in a moment
    /// later.
    async fn is_closed_in(&self) -> Result<bool, CdpError> {
        let until = tokio::time::Instant::now() + SANDBOX_TIMEOUT;
        let group = self.client.process_id();
        loop {
            let pages = self.held().await?.pages;
            if !pages.is_empty() && pages.iter().all(|page| sandbox::holds(*page, group)) {
                return Ok(true);
            }
            if tokio::time::Instant::now() >= until {
                return Ok(false);
            }
            tokio::time::sleep(CLEAN_CHECK).await;
        }
    }

    /// By the arguments it runs with, which a script in front of it may have
    /// added to. It comes on top of the system's word, never in its place.
    async fn says_sandboxed(&self) -> Result<bool, CdpError> {
        let info = self.call("SystemInfo.getInfo", json!({})).await?;
        let weak = [
            "--no-sandbox",
            "--disable-gpu-sandbox",
            "--disable-seccomp-filter-sandbox",
            "--no-zygote-sandbox",
            "--single-process",
            "--in-process-gpu",
        ];
        Ok(info["commandLine"]
            .as_str()
            .is_some_and(|line| !weak.iter().any(|weak| line.contains(weak))))
    }

    async fn start(
        executable: &Path,
        pinned: Option<&Pinned>,
        kind: Kind,
        no_sandbox: bool,
        turn: &Turn,
    ) -> Result<Self, String> {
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
        let mut command = pinned.map_or_else(|| Command::new(executable), Pinned::command);
        command
            .args(ARGS)
            .arg(format!("--proxy-server={nowhere}"))
            .arg(format!("--user-data-dir={}", profile.path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr);
        if no_sandbox {
            command.arg("--no-sandbox");
        }
        if kind == Kind::Sandboxed {
            command.env_clear();
            command.envs(
                ENVIRONMENT
                    .iter()
                    .filter_map(|name| Some((name, std::env::var_os(name)?))),
            );
            command.envs(FOLDERS.iter().map(|name| (name, &profile.path)));
        }
        let started = async {
            let running = Running::spawn(command, profile, proxy, turn.clone()).await?;
            let mut sealed = Self {
                client: running.client.clone(),
                executable: executable.to_path_buf(),
                pinned: pinned.map(|pinned| pinned.mark.clone()),
                kind,
                first: Held {
                    pages: Vec::new(),
                    memory: None,
                },
                running: Some(running),
            };
            sealed.spend_the_external_address().await?;
            let shown = sealed.shown().await?.len();
            sealed.first = sealed.held().await?.before_any_page(shown);
            Ok::<_, CdpError>(sealed)
        };
        match tokio::time::timeout(LAUNCH_TIMEOUT, started).await {
            Ok(Ok(sealed)) => Ok(sealed),
            Ok(Err(error)) => Err(format!("Chromium didn't start: {error}{}", last_words(log))),
            Err(_) => Err(format!(
                "Chromium didn't start: it said nothing for {} s",
                LAUNCH_TIMEOUT.as_secs()
            )),
        }
    }

    /// Whose turn its page has; `None` while it waits for one.
    pub(super) fn set_turn(&mut self, turn: Option<Turn>) {
        if let Some(running) = &mut self.running {
            running.turn = turn;
        }
    }

    /// Ends it, and returns when nothing of it is left.
    pub(super) async fn end(mut self) {
        let running = self.running.take();
        let _ = tokio::task::spawn_blocking(move || drop(running)).await;
    }

    /// `mailto:` and its like leave the browser for the person's own programs,
    /// and no policy of the page stops a page from going there. Chromium lets
    /// one through and no other until somebody touches a page, which nobody
    /// does here: so the one goes, before any page, to an address no program has.
    async fn spend_the_external_address(&self) -> Result<(), CdpError> {
        let shown = self.shown().await?;
        let page = shown
            .iter()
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

    /// What it shows: the pages, and what the browser draws as one.
    async fn shown(&self) -> Result<Vec<Value>, CdpError> {
        let mut listed = self.call("Target.getTargets", json!({})).await?;
        match listed["targetInfos"].take() {
            Value::Array(shown) => Ok(shown),
            _ => Err(CdpError::InvalidMessage("Chromium listed no page".into())),
        }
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

    /// A session of something the page started, such as a worker.
    pub(super) fn session(&self, id: &str) -> CdpSession {
        self.client.session(id)
    }

    /// The events of every session.
    pub(super) fn events(&self) -> EventReceiver {
        self.client.subscribe_any()
    }

    pub(super) async fn call(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.client.send(method, params)?.await
    }

    /// A context of its own for a page.
    pub(super) async fn open_context(&self) -> Result<String, String> {
        // With a pipe, the browser exits when the worker goes. But on macOS,
        // full Chromium (seen in 149 to 160) stays if a page is open in a
        // context with `disposeOnDetach`. Without a pipe a killed worker
        // leaves its browser anyway, and this at least closes the page.
        let context = self
            .call(
                "Target.createBrowserContext",
                json!({ "disposeOnDetach": cfg!(not(unix)) }),
            )
            .await
            .map_err(|e| format!("failed: Chromium opened no context for the page: {e}"))?;
        context["browserContextId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "failed: Chromium opened no context for the page".into())
    }

    /// Closes a drawn page's context. `false` when the page didn't go, or
    /// left something: the browser is then not one to draw another page in.
    pub(super) async fn forget(&self, context: &str) -> bool {
        let gone = async {
            self.call(
                "Target.disposeBrowserContext",
                json!({ "browserContextId": context }),
            )
            .await?;
            let until = tokio::time::Instant::now() + CLEAN_TIMEOUT;
            while !self.first.is_all_of(&self.held().await?) {
                if tokio::time::Instant::now() >= until {
                    return Ok(false);
                }
                tokio::time::sleep(CLEAN_CHECK).await;
            }
            Ok::<_, CdpError>(true)
        };
        matches!(
            tokio::time::timeout(DISPOSE_TIMEOUT, gone).await,
            Ok(Ok(true))
        )
    }

    async fn held(&self) -> Result<Held, CdpError> {
        let listed = self.call("SystemInfo.getProcessInfo", json!({})).await?;
        let pages = listed["processInfo"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|process| process["type"] == "renderer")
            .filter_map(|process| process["id"].as_u64())
            .collect();
        Ok(Held {
            pages,
            memory: self.memory(),
        })
    }

    /// Whether it still runs, and is what `config` and `kind` ask for now.
    pub(super) fn serves(
        &self,
        config: &WorkerConfig,
        kind: Kind,
        pinned: Option<&Pinned>,
    ) -> bool {
        if self.client.is_closed() || !self.kind.serves(kind) {
            return false;
        }
        if let Some(pinned) = pinned {
            // The same file, unchanged since it was read whole.
            return self.executable == pinned.path && self.pinned.as_ref() == Some(&pinned.mark);
        }
        self.pinned.is_none()
            && kind
                .executables(config)
                .is_ok_and(|found| found.iter().any(|it| it.path == self.executable))
    }

    /// What its processes hold, what they share counted in each.
    pub(super) fn memory(&self) -> Option<u64> {
        let group = self.client.process_id()?;
        memory(group, false)
    }

    /// Whether its processes hold more than `most`, what they share counted
    /// once: that takes the system some 25 ms a gigabyte, so it is asked only
    /// when the cheap sum, which is never less, is over.
    async fn is_over(&self, most: u64) -> bool {
        let (Some(group), Some(running)) = (self.client.process_id(), &self.running) else {
            return false;
        };
        let over = |held: Option<u64>| held.is_some_and(|held| held > most);
        if !over(memory(group, false)) {
            return false;
        }
        let measured = running.measured.clone();
        let held = tokio::task::spawn_blocking(move || {
            let _held = measured.lock();
            memory(group, true)
        });
        over(held.await.ok().flatten())
    }

    /// Ends the browser when its processes hold more than [`room::MOST`], or
    /// only the tabs' memory is left, and says which.
    pub(super) async fn eats_too_much(&self, free: impl Fn() -> Option<u64>) -> String {
        let gone = async {
            loop {
                tokio::time::sleep(FREE_CHECK).await;
                if room::is_gone(free()) {
                    break "the machine has hardly any left".to_string();
                }
            }
        };
        let over = async {
            loop {
                tokio::time::sleep(MEMORY_CHECK).await;
                if self.is_over(room::MOST).await {
                    break format!("the page took over {} MiB", room::MOST / (1024 * 1024));
                }
            }
        };
        let why = tokio::select! {
            why = gone => why,
            why = over => why,
        };
        // At once: it takes on until it is gone.
        let _ = self.client.close();
        format!("too_much_memory: {why}")
    }
}

impl Running {
    #[cfg(unix)]
    async fn spawn(
        mut command: Command,
        profile: Profile,
        proxy: RenderProxy,
        turn: Turn,
    ) -> Result<Self, CdpError> {
        // The pipe is what keeps Chromium alive: it goes with this worker,
        // however that ends.
        command.arg("about:blank");
        let (client, group) = CdpClient::launch_pipe_group(&mut command)?;
        Ok(Self {
            group,
            client,
            _profile: profile,
            _proxy: proxy,
            turn: Some(turn),
            measured: Arc::default(),
        })
    }

    /// No pipe there: Chromium picks a loopback port and writes it, with a
    /// secret path, in its folder.
    #[cfg(not(unix))]
    async fn spawn(
        mut command: Command,
        profile: Profile,
        proxy: RenderProxy,
        turn: Turn,
    ) -> Result<Self, CdpError> {
        let mut child = command
            .arg("--remote-debugging-port=0")
            .arg("about:blank")
            .spawn()
            .map(Child)
            .map_err(|error| CdpError::Transport(format!("launching Chrome: {error}")))?;
        let port = profile.path.join("DevToolsActivePort");
        let client = loop {
            if let Ok(text) = std::fs::read_to_string(&port)
                && let Some((port, path)) = text.trim().split_once('\n')
            {
                let url = format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                break CdpClient::connect_websocket_url(&url).await?;
            }
            if let Ok(Some(status)) = child.0.try_wait() {
                return Err(CdpError::Transport(format!("Chrome ended: {status}")));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        Ok(Self {
            client,
            _child: child,
            _profile: profile,
            _proxy: proxy,
            turn: Some(turn),
            measured: Arc::default(),
        })
    }
}

/// What Chromium wrote before it ended, for the launch error.
fn last_words(mut log: File) -> String {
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
/// files it has open (the browser itself, mapped in each). A big picture is
/// mapped in three of them, and counts in each unless `once`. `None` where the
/// system has no cheap way to say; the deadline still ends the page there.
#[cfg(target_os = "linux")]
fn memory(group: u32, once: bool) -> Option<u64> {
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
        let held = |file, names: &[&str]| {
            std::fs::read_to_string(path.join(file))
                .ok()
                .and_then(|list| room::kept(&list, names))
        };
        // Its part of what it shares. Chromium's older sandbox, the setuid
        // one, hides it: all of it then, in each.
        let part = once.then(|| held("smaps_rollup", &["Pss_Anon:", "Pss_Shmem:"]));
        kib += part
            .flatten()
            .or_else(|| held("status", &["RssAnon:", "RssShmem:"]))
            .unwrap_or(0);
    }
    Some(kib * 1024)
}

#[cfg(not(target_os = "linux"))]
fn memory(_group: u32, _once: bool) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warm_browser_of_another_kind_draws_no_page() {
        for (warm, asked, serves) in [
            (Kind::Any, Kind::Any, true),
            (Kind::Sandboxed, Kind::Sandboxed, true),
            (Kind::Any, Kind::Sandboxed, false),
            (Kind::Sandboxed, Kind::Any, false),
        ] {
            assert_eq!(warm.serves(asked), serves, "{warm:?} for {asked:?}");
        }
    }

    #[test]
    fn a_refused_sandbox_is_told_from_another_failure() {
        for words in [
            "Chromium didn't start: No usable sandbox! If you are running on Ubuntu",
            "Failed to move to new namespace: PID namespaces supported, but failed: errno = \
             Operation not permitted",
            "The SUID sandbox helper binary was found, but is not configured correctly.",
        ] {
            assert!(ended_for_its_sandbox(words), "{words}");
        }
        assert!(!ended_for_its_sandbox(
            "error while loading shared libraries: libnss3.so"
        ));
    }

    /// Prevents: a stranger's page drawn on the word of Chromium's arguments,
    /// where the system can't be asked.
    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn no_strangers_page_is_drawn_where_the_system_cant_be_asked() {
        let turns = Arc::new(tokio::sync::Semaphore::new(1));
        let turn: Turn = Arc::new(turns.acquire_owned().await.unwrap());
        let launched = Sealed::launch(&WorkerConfig::default(), Kind::Sandboxed, None, &turn).await;
        let error = launched.err().expect("nobody can tell");
        assert!(error.starts_with("no_sandbox:"), "{error}");
    }

    /// Chromiums that are scripts: each says that it ran, then does as told.
    #[cfg(target_os = "linux")]
    struct Scripts {
        dir: PathBuf,
        found: PathBuf,
        turn: Turn,
    }

    #[cfg(target_os = "linux")]
    impl Drop for Scripts {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[cfg(target_os = "linux")]
    impl Scripts {
        async fn new() -> Option<Self> {
            let required = std::env::var_os("BROWSER_TEST_REQUIRE_ENGINE").is_some();
            let Some(found) = chromium::resolve_executable(&WorkerConfig::default()) else {
                assert!(!required, "no Chromium to test with");
                return None;
            };
            if chromium::sandbox_blocked() {
                assert!(!required, "no sandbox for Chromium");
                return None;
            }
            let dir = std::env::temp_dir().join(format!(
                "browser-sealed-scripts-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let turns = Arc::new(tokio::sync::Semaphore::new(1));
            Some(Self {
                dir,
                found: found.path,
                turn: Arc::new(turns.acquire_owned().await.unwrap()),
            })
        }

        /// `does` is shell; `$CHROMIUM` is a real one.
        fn one(&self, name: &str, does: &str) -> chromium::Resolved {
            use std::os::unix::fs::PermissionsExt;

            // Written by another process: one another test starts meanwhile
            // would have it open too, and Linux doesn't run a file somebody
            // writes.
            let (draft, path) = (self.dir.join("draft"), self.dir.join(name));
            let text = format!(
                "#!/bin/sh\nCHROMIUM='{}'\necho {name} >> '{}/ran'\n{does}\n",
                self.found.display(),
                self.dir.display()
            );
            std::fs::write(&draft, text).unwrap();
            std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755)).unwrap();
            let copied = Command::new("cp").args([&draft, &path]).status();
            assert!(copied.unwrap().success());
            chromium::Resolved {
                path,
                source: chromium::Source::System,
            }
        }

        fn ran(&self) -> String {
            std::fs::read_to_string(self.dir.join("ran")).unwrap_or_default()
        }
    }

    #[cfg(target_os = "linux")]
    const CLOSED: &str = r#"exec "$CHROMIUM" "$@""#;
    #[cfg(target_os = "linux")]
    const OPEN: &str = r#"exec "$CHROMIUM" "$@" --no-sandbox"#;

    /// Prevents: a stranger's page drawn without a sandbox because nobody
    /// looked. This Chromium leaves its sandbox off by itself, and is the only
    /// one there is.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn one_that_leaves_its_sandbox_off_is_not_taken() {
        let Some(scripts) = Scripts::new().await else {
            return;
        };
        let only = [scripts.one("open", OPEN)];
        let error = Sealed::launch_sandboxed(&only, None, &scripts.turn)
            .await
            .err();
        let error = error.expect("it has no sandbox");
        assert!(error.starts_with("no_sandbox:"), "{error}");
        assert_eq!(scripts.ran(), "open\n", "it ran, and was looked at");
    }

    /// Prevents: a working Chromium that isn't tried, since one before it is
    /// broken or has no sandbox.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_first_that_starts_in_its_sandbox_is_taken() {
        let Some(scripts) = Scripts::new().await else {
            return;
        };
        let broken = scripts.one("broken", "echo 'libnss3.so: no such file' >&2; exit 127");
        let found = [
            broken.clone(),
            scripts.one("open", OPEN),
            scripts.one("closed", CLOSED),
            scripts.one("later", CLOSED),
        ];
        let sealed = Sealed::launch_sandboxed(&found, None, &scripts.turn)
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(sealed.executable, found[2].path);
        sealed.end().await;
        assert_eq!(scripts.ran(), "broken\nopen\nclosed\n");

        // Alone, a broken one is told as that.
        let error = Sealed::launch_sandboxed(&[broken], None, &scripts.turn)
            .await
            .err();
        assert!(error.is_some_and(|error| error.starts_with("failed:")));
    }

    /// Prevents: a check that goes by the arguments alone, and a page of its
    /// own process that nobody looks at. Both are asked of one that has no
    /// sandbox and was not started for a stranger's page.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_system_is_asked_and_asked_again_before_the_picture() {
        use crate::functions::render_html::{Job, RenderHtmlInput};

        let Some(scripts) = Scripts::new().await else {
            return;
        };
        let start = async |does: &str, no_sandbox| {
            let one = scripts.one("one", does);
            Sealed::start(&one.path, None, Kind::Any, no_sandbox, &scripts.turn)
                .await
                .unwrap_or_else(|error| panic!("{error}"))
        };
        let closed = start(CLOSED, false).await;
        assert!(closed.is_closed_in().await.unwrap());
        assert!(closed.is_sandboxed().await.unwrap());
        closed.end().await;

        let open = start(CLOSED, true).await;
        assert!(!open.is_closed_in().await.unwrap(), "by the system");
        assert!(!open.says_sandboxed().await.unwrap(), "by its arguments");
        let input = json!({ "html": "<p>Hi", "width": 200, "height": 200, "sandboxed": true });
        let input: RenderHtmlInput = serde_json::from_value(input).unwrap();
        let job = Job::check(input).unwrap();
        let context = open.open_context().await.unwrap();
        let drawn = super::super::page::draw(&open, &context, &job).await;
        let error = drawn.err().expect("no picture");
        assert!(error.starts_with("no_sandbox:"), "{error}");
        open.end().await;
    }

    #[test]
    fn a_browser_is_clean_when_nothing_of_a_page_is_left() {
        let held = |pages: &[u64], mib: Option<u64>| Held {
            pages: pages.to_vec(),
            memory: mib.map(|mib| mib * 1024 * 1024),
        };
        let first = held(&[7], Some(150));
        assert!(first.is_all_of(&held(&[7], Some(150 + 256))));
        assert!(first.is_all_of(&held(&[], Some(90))));
        // A page's process that goes on, or memory it didn't give back.
        assert!(!first.is_all_of(&held(&[7, 9], Some(150))));
        // The browser's own address bar was there before, and stays.
        let first = held(&[7, 8], None).before_any_page(2);
        assert!(first.is_all_of(&held(&[7, 8], None)));
        assert!(!first.is_all_of(&held(&[7, 8, 9], None)));
        // A spare was too, for the first page to take.
        let first = held(&[7, 9], None).before_any_page(1);
        assert!(!first.is_all_of(&held(&[7, 9], None)));
        let first = held(&[7], Some(150));
        assert!(!first.is_all_of(&held(&[7], Some(150 + 257))));
        // Where memory can't be told, the processes are.
        assert!(held(&[7], None).is_all_of(&held(&[7], None)));
        assert!(!held(&[7], None).is_all_of(&held(&[9], None)));
    }

    // Prevents: the biggest picture there may be ended for memory that was
    // counted in each process it is mapped in.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_processes_share_counts_once() {
        const SHARED: usize = 256 << 20;
        // SAFETY: the memory is this test's, and the children only read it and
        // wait to be killed.
        unsafe {
            let shared = libc::mmap(
                std::ptr::null_mut(),
                SHARED,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            assert_ne!(shared, libc::MAP_FAILED);
            libc::memset(shared, 1, SHARED);
            let mut children: [libc::pid_t; 3] = [0; 3];
            for at in 0..children.len() {
                let child = libc::fork();
                assert!(child >= 0, "{}", std::io::Error::last_os_error());
                if child == 0 {
                    // It goes with this test, however that ends.
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    for byte in (0..SHARED).step_by(4096) {
                        std::ptr::read_volatile(shared.cast::<u8>().add(byte));
                    }
                    loop {
                        libc::pause();
                    }
                }
                children[at] = child;
                assert_eq!(libc::setpgid(child, children[0]), 0);
            }
            libc::munmap(shared, SHARED);
            let group = children[0] as u32;
            let mut held = 0;
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(50));
                held = memory(group, true).unwrap() >> 20;
                if held >= 256 {
                    break;
                }
            }
            // Once the others have read it too.
            std::thread::sleep(Duration::from_millis(300));
            held = held.max(memory(group, true).unwrap() >> 20);
            let in_each = memory(group, false).unwrap() >> 20;
            libc::kill(-children[0], libc::SIGKILL);
            for child in children {
                libc::waitpid(child, std::ptr::null_mut(), 0);
            }
            // The children also hold what this process did when it forked, which is as much as the tests beside this one
            // had: so not how much it is, but how much less than in each of the three.
            assert!(held >= 256, "{held} MiB");
            assert!(
                in_each >= held + 2 * 256,
                "{in_each} MiB in each, {held} MiB"
            );
        }
    }
}
