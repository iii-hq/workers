//! The provider's part in the latest launch, for `browser::chromium::status`,
//! and the step that asks it and installs its build before a launch.

use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use tokio::time::Instant;

use super::{Caller, ChromiumProvider, Launch, ask};

/// Where the provider stands, for `browser::chromium::status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProviderState {
    /// Set, and no launch has asked it yet.
    Unasked,
    /// Asking the provider what to launch.
    Asking,
    /// Downloading or checking the build it named.
    Installing,
    /// The build is installed; the launch follows.
    Ready,
    /// The browser runs the provider's build.
    Launched,
    /// Not used (`code` says why): the launch used the browser's own Chromium,
    /// or was given up (`launch_cancelled`).
    Failed,
}

/// The provider's part in the latest launch.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProviderStatus {
    /// The worker `chromium_provider` names.
    pub worker: String,
    pub state: ProviderState,
    /// The build the provider named, once it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The installed executable of that build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Why it was not used (failed): `provider_unavailable`,
    /// `provider_not_named_worker`, `provider_not_configured`,
    /// `provider_unsupported_platform`, `provider_refused`,
    /// `provider_unrecognized`, `provider_invalid_<part>`, `install_failed`,
    /// `install_pending` (still downloading when the launch stopped waiting),
    /// `launch_cancelled` (the launch was given up while it waited, as when a
    /// PDF render runs out of time), `launch_failed` or `settings_changed` (the
    /// browser's settings changed while the provider was asked).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The same in words, the browser's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For `launch_failed`: the build's exit status, when it exited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub timestamp: i64,
}

impl ProviderStatus {
    fn new(worker: &str, state: ProviderState) -> Self {
        Self {
            worker: worker.to_string(),
            state,
            build: None,
            path: None,
            code: None,
            detail: None,
            exit_code: None,
            timestamp: crate::session::now_ms(),
        }
    }

    /// A provider set but not asked yet: no launch since it was named.
    pub fn unasked(worker: &str) -> Self {
        Self::new(worker, ProviderState::Unasked)
    }
}

static LATEST: std::sync::Mutex<Option<ProviderStatus>> = std::sync::Mutex::new(None);

/// The provider's part in the latest launch, if a provider was set then.
pub fn latest() -> Option<ProviderStatus> {
    LATEST.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Forget the latest provider record: a launch that does not ask a provider
/// leaves nothing of an earlier one to report.
pub fn clear() {
    *LATEST.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

fn record(worker: &str, state: ProviderState, edit: impl FnOnce(&mut ProviderStatus)) {
    let mut status = ProviderStatus::new(worker, state);
    edit(&mut status);
    *LATEST.lock().unwrap_or_else(|p| p.into_inner()) = Some(status);
}

/// The longest a launch waits for a provider's build to download.
const INSTALL_WAIT: Duration = Duration::from_secs(120);

/// What asking, and then the look for an installed build, get at least each,
/// also past `until`: a build that is there takes milliseconds.
const LEAST_WAIT: Duration = Duration::from_secs(1);

/// Says in the status that the launch was given up while it waited, unless
/// `prepare` came to an end of its own and disarmed it.
struct Unfinished<'a> {
    worker: &'a str,
    build: Option<String>,
    armed: bool,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        record(self.worker, ProviderState::Failed, |s| {
            s.build = self.build.take();
            s.code = Some("launch_cancelled".to_string());
            s.detail = Some(
                "this launch was given up while it waited for the provider, as when a PDF \
                 render runs out of time; a download that began goes on, for the next launch"
                    .to_string(),
            );
        });
    }
}

/// A provider's answer with its build installed: ready to launch.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub launch: Launch,
    pub executable: std::path::PathBuf,
}

/// Ask `provider` and install the build it names. `None` on any failure,
/// said once in the log and in status: the launch then uses the browser's
/// own Chromium. So it does soon after `until`, for a launch that has less
/// time than the waits here allow.
pub async fn prepare(
    caller: &dyn Caller,
    provider: &ChromiumProvider,
    headless: bool,
    until: Option<Instant>,
) -> Option<Prepared> {
    prepare_with(
        caller,
        provider,
        headless,
        until,
        crate::chromium::provided::root(),
        INSTALL_WAIT,
        crate::chromium::provided::Timings::default(),
    )
    .await
}

/// [`prepare`] with the cache, the wait for a download and the network's time
/// limits given.
pub(crate) async fn prepare_with(
    caller: &dyn Caller,
    provider: &ChromiumProvider,
    headless: bool,
    until: Option<Instant>,
    root: std::path::PathBuf,
    wait: Duration,
    timings: crate::chromium::provided::Timings,
) -> Option<Prepared> {
    let within = |wait: Duration| match until {
        Some(until) => wait.min(
            until
                .saturating_duration_since(Instant::now())
                .max(LEAST_WAIT),
        ),
        None => wait,
    };
    let worker = provider.worker.as_str();
    let mut unfinished = Unfinished {
        worker,
        build: None,
        armed: true,
    };
    record(worker, ProviderState::Asking, |_| {});
    let asked = ChromiumProvider {
        timeout_ms: within(Duration::from_millis(provider.timeout_ms)).as_millis() as u64,
        ..provider.clone()
    };
    let launch = match ask(caller, &asked, headless).await {
        Ok(launch) => launch,
        Err(refusal) => {
            unfinished.armed = false;
            tracing::warn!(
                worker,
                code = %refusal.code,
                "chromium provider not used: {}; launching the browser's own Chromium",
                refusal.detail
            );
            record(worker, ProviderState::Failed, |s| {
                s.code = Some(refusal.code);
                s.detail = Some(refusal.detail);
            });
            return None;
        }
    };
    let build = launch.build.id.clone();
    unfinished.build = Some(build.clone());
    record(worker, ProviderState::Installing, |s| {
        s.build = Some(build.clone())
    });
    let installing = crate::chromium::provided::ensure_with(
        root,
        launch.worker.clone(),
        launch.build.clone(),
        timings,
    );
    // The install goes on in the background past this wait (every tab waits
    // behind a launch); the next launch finds it done, or waits for the same
    // download.
    let wait = within(wait);
    let installed = tokio::time::timeout(wait, installing).await;
    unfinished.armed = false;
    let Ok(installed) = installed else {
        let detail = format!(
            "the build {build} is still downloading after {} s; this launch tries the \
             browser's own Chromium instead, and the build is used from the next launch on",
            wait.as_secs()
        );
        tracing::warn!(worker, build = %build, code = "install_pending", "chromium provider not used yet: {detail}");
        record(worker, ProviderState::Failed, |s| {
            s.build = Some(build);
            s.code = Some("install_pending".to_string());
            s.detail = Some(detail);
        });
        return None;
    };
    match installed {
        Ok(executable) => {
            record(worker, ProviderState::Ready, |s| {
                s.build = Some(build);
                s.path = Some(executable.display().to_string());
            });
            Some(Prepared { launch, executable })
        }
        Err(error) => {
            tracing::warn!(
                worker,
                build = %build,
                code = "install_failed",
                "chromium provider not used: {error}; launching the browser's own Chromium"
            );
            record(worker, ProviderState::Failed, |s| {
                s.build = Some(build);
                s.code = Some("install_failed".to_string());
                s.detail = Some(error);
            });
            None
        }
    }
}

/// The browser now runs `prepared`'s build.
pub fn note_launched(prepared: &Prepared) {
    record(&prepared.launch.worker, ProviderState::Launched, |s| {
        s.build = Some(prepared.launch.build.id.clone());
        s.path = Some(prepared.executable.display().to_string());
    });
}

/// `prepared` was not used: the browser's settings (the provider, or the
/// mode it was asked for) changed while it was asked, so this launch is the
/// browser's own Chromium.
pub fn note_not_used(prepared: &Prepared) {
    tracing::info!(
        worker = %prepared.launch.worker,
        build = %prepared.launch.build.id,
        code = "settings_changed",
        "the browser's settings changed while the provider was asked; launching the browser's own Chromium"
    );
    record(&prepared.launch.worker, ProviderState::Failed, |s| {
        s.build = Some(prepared.launch.build.id.clone());
        s.path = Some(prepared.executable.display().to_string());
        s.code = Some("settings_changed".to_string());
        s.detail = Some(
            "the browser's settings changed while the provider was asked; this launch is the \
             browser's own Chromium"
                .to_string(),
        );
    });
}

/// `prepared`'s build did not start; the browser's own Chromium is tried.
/// Its stderr is not repeated: it may echo what the provider passed it.
pub fn note_launch_failed(prepared: &Prepared, exit_code: Option<i32>) {
    tracing::warn!(
        worker = %prepared.launch.worker,
        build = %prepared.launch.build.id,
        exit_code,
        code = "launch_failed",
        "the provided chromium did not start; launching the browser's own Chromium"
    );
    record(&prepared.launch.worker, ProviderState::Failed, |s| {
        s.build = Some(prepared.launch.build.id.clone());
        s.path = Some(prepared.executable.display().to_string());
        s.code = Some("launch_failed".to_string());
        s.detail = Some(match exit_code {
            Some(code) => format!("the provided build exited with status {code} at launch"),
            None => "the provided build did not start".to_string(),
        });
        s.exit_code = exit_code;
    });
}
