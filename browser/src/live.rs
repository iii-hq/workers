//! The WebRTC live view (`live_video`).
//!
//! The screencast live view asks Chromium for a JPEG per frame
//! (`Page.startScreencast`), base64s it into an iii call, and the console
//! decodes it into an `<img>`: every frame crosses the worker and the
//! engine, and input goes back the same way as `browser::act` calls. This
//! replaces both paths:
//!
//! - **Capture** happens inside Chromium, at the compositor: a small
//!   extension (`live-view/`, loaded into the worker's own browser only)
//!   captures a tab with `chrome.tabCapture`, which hands it the frames the
//!   GPU compositor produces, at the page's real pixel density.
//! - **Encode and transport** are Chromium's own WebRTC stack: H.264 on the
//!   hardware encoder where there is one (VideoToolbox on macOS), VP8
//!   otherwise, congestion-controlled and sent peer-to-peer to the viewer,
//!   which renders it in a `<video>`.
//! - **Input** comes back on the same peer connection's data channels and
//!   the extension dispatches it with `chrome.debugger` (CDP `Input.*`),
//!   coalescing moves and wheel ticks while one is in flight. Fingers go in
//!   as fingers, with the time they moved, and Chromium does the scrolling.
//!
//! The worker's part is signaling, over iii: `browser::stream::start`
//! returns the extension's offer, `browser::stream::answer` hands it the
//! viewer's answer, and leases, resizes and teardown follow the tab like a
//! screencast viewer does. No frame or input event crosses the bus.
//!
//! Incognito tabs run in their own browser context, which the extension
//! cannot capture; they (and Lightpanda/Obscura, and attached browsers)
//! stay on the screencast.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::{system_info, target};
use chromiumoxide::cdp::js_protocol::runtime;
use chromiumoxide::{Browser, Page};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::Value;

use crate::holder::Deed;

/// The extension's id: Chromium derives it from the public `key` in
/// `live-view/manifest.json` (see the test below), so it is the same in
/// every profile, which `--allowlisted-extension-id` needs.
pub const EXTENSION_ID: &str = "pddpnepbfijhlfiemdbenoonphcocgpl";

const MANIFEST: &str = include_str!("../live-view/manifest.json");
const HOST_HTML: &str = include_str!("../live-view/host.html");
const HOST_JS: &str = include_str!("../live-view/host.js");

/// The CDP binding the host reports stream events through.
pub const EVENT_BINDING: &str = "__iiiLiveEvent";

/// How long one host call may take. Opening a stream waits for Chromium to
/// capture the tab (at most 3 s in the host, `TAB_JOB_MS`) and for its ICE
/// candidates (at most 1.5 s).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// A call that takes longer than this asks the host whether it is there.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long the host may take to say so. Its script has nothing long to do,
/// but a loaded machine can leave it, or this worker, without a turn for as
/// long: it hangs when it says nothing twice.
const ALIVE_TIMEOUT: Duration = Duration::from_secs(2);

/// The host's page. In a browser that composites in software (`software`) it
/// corrects the name Chromium gives the captured colours there (`MISNAMED` in
/// host.js).
pub fn host_url(software: bool) -> String {
    let colours = if software { "?bt601" } else { "" };
    format!("chrome-extension://{EXTENSION_ID}/host.html{colours}")
}

/// Whether a browser composites its pages without a GPU; None when it does not
/// say so in time.
pub async fn composites_in_software(browser: &Browser) -> Option<bool> {
    let info = browser.execute(system_info::GetInfoParams::default());
    let info = tokio::time::timeout(ALIVE_TIMEOUT, info).await.ok()?.ok()?;
    Some(software_compositing(info.gpu.feature_status.as_ref()))
}

fn software_compositing(features: Option<&Value>) -> bool {
    features
        .and_then(|features| features.get("gpu_compositing")?.as_str())
        .is_some_and(|status| !status.starts_with("enabled"))
}

/// Chromium flags the live view needs: extensions may be loaded over CDP
/// (`Extensions.loadUnpacked`, the way that works on branded Chrome, which
/// ignores `--load-extension`), the extension may capture tabs without a
/// click on its action, and `chrome.debugger` shows no infobar (one would
/// shrink a headful window's viewport).
///
/// The field trial stamps every frame the host sends with a playout delay
/// of zero (the `playout-delay` RTP header extension the viewer already
/// negotiates). Without it a viewer's jitter buffer holds each frame for
/// 30-40 ms, more at high density, waiting for a smoothness nobody
/// watching a live page wants; with it the viewer shows a frame the moment
/// it decodes.
pub fn chromium_flags() -> Vec<(&'static str, Option<String>)> {
    vec![
        ("enable-unsafe-extension-debugging", None),
        ("allowlisted-extension-id", Some(EXTENSION_ID.to_string())),
        ("silent-debugger-extension-api", None),
    ]
    .into_iter()
    .chain(field_trials().map(|trials| ("force-fieldtrials", Some(trials))))
    .collect()
}

/// `FIELD_TRIALS`, or `III_BROWSER_FIELD_TRIALS` when set (empty: none),
/// to measure the live view with and without them.
fn field_trials() -> Option<String> {
    let trials =
        std::env::var("III_BROWSER_FIELD_TRIALS").unwrap_or_else(|_| FIELD_TRIALS.to_string());
    (!trials.is_empty()).then_some(trials)
}

/// Chromium field trials of the live view's sender (see `chromium_flags`).
pub const FIELD_TRIALS: &str = "WebRTC-ForceSendPlayoutDelay/min_ms:0,max_ms:0/";

/// Write the extension under `<data_dir>/live-view/<version hash>/` and
/// return that folder. A folder per content hash: a worker upgrade never
/// loads an older host, and two workers sharing a data dir write the same
/// bytes.
pub fn install(data_dir: &Path) -> Result<PathBuf, String> {
    let dir = data_dir.join("live-view").join(content_hash());
    let files = [
        ("manifest.json", MANIFEST),
        ("host.html", HOST_HTML),
        ("host.js", HOST_JS),
    ];
    let complete = files.iter().all(|(name, body)| {
        std::fs::read(dir.join(name)).is_ok_and(|on_disk| on_disk == body.as_bytes())
    });
    if complete {
        return Ok(dir);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (name, body) in files {
        let path = dir.join(name);
        // Each writer stages its own file, so two workers installing at once
        // never rename the other's half-written copy away.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let partial = dir.join(format!(".{name}.{}.{nonce}.partial", std::process::id()));
        std::fs::write(&partial, body)
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(dir)
}

fn content_hash() -> String {
    use std::hash::Hasher;
    let mut hasher = siphasher::sip::SipHasher13::new_with_keys(0, 0);
    for part in [MANIFEST, HOST_HTML, HOST_JS] {
        hasher.write(part.as_bytes());
        hasher.write_u8(0);
    }
    format!("{:016x}", hasher.finish())
}

/// What the host reports through [`EVENT_BINDING`].
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HostEvent {
    /// A stream ended on the host's side: the tab closed, the connection
    /// failed or closed, or it was replaced.
    Closed { stream_id: String, reason: String },
    /// The peer connection's state moved.
    State { stream_id: String, state: String },
    /// A tab's frames did not have the shape of its page for a moment: its
    /// size was asked for again, or (`anew`) its capture made again. `over`:
    /// nothing helped, and it stays as it is until the page's size changes.
    Reshaped {
        target_id: String,
        anew: bool,
        #[serde(default)]
        over: bool,
    },
    /// The viewer of a stream touched the page or pressed something, which
    /// goes to it right after this.
    Pressed {
        stream_id: String,
        #[serde(default)]
        what: Pressed,
    },
    /// The viewer pressed the page there, as parts of its picture, and let go
    /// without a move: a finger or a button of the mouse. The page had that size
    /// as it was pressed.
    Tapped {
        stream_id: String,
        x: f64,
        y: f64,
        width: u32,
        height: u32,
    },
    /// What the viewer wrote in a field (`crate::field`).
    Edit {
        stream_id: String,
        /// Says which edits are done, once they are.
        batch: u64,
        field: String,
        edits: Value,
    },
    /// Frames of a page may wait for the host to let them in (`holdFrames` in
    /// host.js), or none does any more.
    Holds { on: bool },
    /// The encoder warm-up finished.
    Warm {
        ms: i64,
        #[serde(default)]
        encoder: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pressed {
    /// A finger, or a button of the mouse.
    Touch,
    Key,
    /// A wheel, now and then while it turns.
    Wheel,
    /// The end of one of them.
    #[default]
    Up,
}

impl Pressed {
    pub fn deed(self) -> Deed {
        match self {
            Self::Touch => Deed::Touched,
            Self::Key => Deed::Typed,
            Self::Wheel => Deed::Scrolled,
            Self::Up => Deed::Other,
        }
    }
}

/// Why a host call brought nothing.
#[derive(Debug)]
pub enum CallError {
    /// The host is not there: its page closed, or hangs. Another one may do.
    Gone(String),
    /// The browser holds the tab for a capture that is gone, and refuses
    /// every other (`HELD` in host.js), until the extension loads again.
    Held(String),
    /// The host is there, and could not.
    Failed(String),
}

/// How host.js begins that error.
const HELD: &str = "the tab is held: ";

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gone(reason) | Self::Held(reason) | Self::Failed(reason) => f.write_str(reason),
        }
    }
}

/// The extension's host page in the worker's browser, driven over CDP.
pub struct LiveHost {
    page: Page,
    events: tokio::task::JoinHandle<()>,
    closed: AtomicBool,
    /// The last [`HostEvent::Holds`].
    holds: Arc<tokio::sync::watch::Sender<bool>>,
}

impl Drop for LiveHost {
    fn drop(&mut self) {
        self.events.abort();
    }
}

impl LiveHost {
    /// Take over an opened host page: install the event binding and pump
    /// its events into `on_event`.
    pub async fn attach(
        page: Page,
        on_event: impl Fn(HostEvent) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        // Dropping a `Page` leaves its target open: a host that fails to
        // set up is closed here, or every retry would leave another behind.
        let cleanup = page.clone();
        match Self::setup(page, on_event).await {
            Ok(host) => Ok(host),
            Err(error) => {
                let _ = cleanup.close().await;
                Err(error)
            }
        }
    }

    async fn setup(
        page: Page,
        on_event: impl Fn(HostEvent) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let mut events = page
            .event_listener::<runtime::EventBindingCalled>()
            .await
            .map_err(|e| format!("live-view host events: {e}"))?;
        page.execute(runtime::AddBindingParams::new(EVENT_BINDING))
            .await
            .map_err(|e| format!("live-view host binding: {e}"))?;
        let holds = Arc::new(tokio::sync::watch::Sender::new(false));
        let held = holds.clone();
        let events = tokio::spawn(async move {
            while let Some(event) = events.next().await {
                if event.name != EVENT_BINDING {
                    continue;
                }
                match serde_json::from_str::<HostEvent>(&event.payload) {
                    Ok(event) => {
                        if let HostEvent::Holds { on } = event {
                            held.send_replace(on);
                        }
                        on_event(event);
                    }
                    // Not what it was: it can hold what somebody wrote.
                    Err(_) => tracing::debug!("unknown live-view host event"),
                }
            }
        });
        let host = Self {
            page,
            events,
            closed: AtomicBool::new(false),
            holds,
        };
        // The host script defines `iiiLive` as it loads; a page that is
        // not the host (an extension that failed to load shows an error
        // page) is refused here instead of on the first stream.
        // (`list` answers at once; the encoder warm-up runs on its own.)
        if let Err(error) = host.call("list", Value::Null).await {
            return Err(format!("live-view host did not load: {error}"));
        }
        Ok(host)
    }

    /// `iiiLive.<method>(<args>)` on the host, awaited, by value. A host that
    /// hangs is found out long before the call's own time is up.
    pub async fn call(&self, method: &str, args: Value) -> Result<Value, CallError> {
        tokio::select! {
            biased;
            answer = tokio::time::timeout(CALL_TIMEOUT, self.evaluate(method, args)) => {
                answer.unwrap_or_else(|_| {
                    Err(CallError::Failed(format!("live-view host call {method} timed out")))
                })
            }
            () = self.hangs() => Err(CallError::Gone(format!(
                "the live-view host stopped answering during {method}"
            ))),
        }
    }

    /// Ends when the host no longer answers.
    async fn hangs(&self) {
        loop {
            tokio::time::sleep(PATIENCE).await;
            if !self.answers().await && !self.answers().await {
                return;
            }
        }
    }

    /// Whether the host went, or hangs, while frames may wait for it: nobody
    /// else lets them in. False as soon as none does.
    pub async fn left_frames_waiting(&self) -> bool {
        let mut holds = self.holds.subscribe();
        tokio::select! {
            _ = holds.wait_for(|on| !on) => false,
            () = self.hangs() => true,
        }
    }

    /// Whether the host says that it is there.
    pub async fn answers(&self) -> bool {
        let answer = self.evaluate("list", Value::Null);
        matches!(tokio::time::timeout(ALIVE_TIMEOUT, answer).await, Ok(Ok(_)))
    }

    async fn evaluate(&self, method: &str, args: Value) -> Result<Value, CallError> {
        let expression = format!(
            "globalThis.iiiLive.{method}({})",
            serde_json::to_string(&args).unwrap_or_else(|_| "null".to_string())
        );
        let params = runtime::EvaluateParams::builder()
            .expression(expression)
            .await_promise(true)
            .return_by_value(true)
            .build()
            .map_err(CallError::Failed)?;
        let evaluated = self
            .page
            .execute(params)
            .await
            .map_err(|e| CallError::Gone(format!("live-view host call {method}: {e}")))?;
        if let Some(exception) = &evaluated.result.exception_details {
            let message = exception
                .exception
                .as_ref()
                .and_then(|e| e.description.clone())
                .unwrap_or_else(|| exception.text.clone());
            let message = first_line(&message).to_string();
            return Err(if message.contains(HELD) {
                CallError::Held(message)
            } else {
                CallError::Failed(message)
            });
        }
        Ok(evaluated.result.result.value.clone().unwrap_or(Value::Null))
    }

    /// End a host that no longer answers, and its streams with it. Back once
    /// its page is gone. (`browser` is locked for one command at a time: tabs
    /// open and wake through it.)
    pub async fn close(&self, browser: &tokio::sync::Mutex<Browser>) {
        self.closed.store(true, Ordering::Relaxed);
        // The one command a script that never ends lets through. An extension
        // has one process: the next host would hang behind it as well.
        let stop = self
            .page
            .execute(runtime::TerminateExecutionParams::default());
        let _ = tokio::time::timeout(PATIENCE, stop).await;
        let id = self.page.target_id();
        let gone = async {
            let close = target::CloseTargetParams::new(id.clone());
            let _ = browser.lock().await.execute(close).await;
            loop {
                let open = target::GetTargetsParams::default();
                let open = browser.lock().await.execute(open).await;
                if !open.is_ok_and(|open| {
                    let mut open = open.target_infos.iter();
                    open.any(|open| open.target_id == *id)
                }) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        };
        if tokio::time::timeout(ALIVE_TIMEOUT, gone).await.is_err() {
            tracing::warn!("a live-view host that hangs did not close");
        }
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or(message).trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    /// Chromium's id for an unpacked extension with a `key`: the first 128
    /// bits of SHA-256 over the DER public key, each hex digit mapped to
    /// a..p. Pinned so the allowlist flag and the key cannot drift apart.
    #[test]
    fn the_extension_id_is_the_one_its_key_derives() {
        use base64::Engine;
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let key = manifest["key"].as_str().unwrap();
        let der = base64::engine::general_purpose::STANDARD
            .decode(key)
            .unwrap();
        let digest = sha2::Sha256::digest(&der);
        let id: String = digest[..16]
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0x0f])
            .map(|nibble| char::from(b'a' + nibble))
            .collect();
        assert_eq!(id, EXTENSION_ID);
    }

    #[test]
    fn install_writes_the_extension_once_per_version() {
        let tmp = std::env::temp_dir().join(format!("iii-live-{}", uuid::Uuid::new_v4()));
        let dir = install(&tmp).unwrap();
        assert!(dir.join("manifest.json").is_file());
        assert!(dir.join("host.js").is_file());
        let modified = std::fs::metadata(dir.join("host.js"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(install(&tmp).unwrap(), dir);
        assert_eq!(
            std::fs::metadata(dir.join("host.js"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_browser_without_a_gpu_is_known_by_its_compositing() {
        let with = |status: &str| serde_json::json!({ "gpu_compositing": status });
        for (status, software) in [
            ("disabled_software", true),
            ("unavailable_software", true),
            ("disabled_off", true),
            ("enabled", false),
            ("enabled_force", false),
        ] {
            assert_eq!(
                software_compositing(Some(&with(status))),
                software,
                "{status}"
            );
        }
        assert!(!software_compositing(None));
    }

    /// Without the zero playout delay a viewer's jitter buffer holds every
    /// frame 30-40 ms (measured at density 2).
    #[test]
    fn the_sender_stamps_a_zero_playout_delay() {
        if std::env::var_os("III_BROWSER_FIELD_TRIALS").is_some() {
            eprintln!("skipping: III_BROWSER_FIELD_TRIALS takes the place of the worker's own");
            return;
        }
        let flags = chromium_flags();
        let trials = flags
            .iter()
            .find(|(flag, _)| *flag == "force-fieldtrials")
            .and_then(|(_, value)| value.as_deref());
        assert_eq!(
            trials,
            Some("WebRTC-ForceSendPlayoutDelay/min_ms:0,max_ms:0/")
        );
    }

    #[test]
    fn host_events_parse() {
        let closed: HostEvent =
            serde_json::from_str(r#"{"event":"closed","stream_id":"s","reason":"failed"}"#)
                .unwrap();
        assert!(matches!(closed, HostEvent::Closed { reason, .. } if reason == "failed"));
        let warm: HostEvent =
            serde_json::from_str(r#"{"event":"warm","ms":2300,"encoder":"VideoToolbox"}"#).unwrap();
        assert!(matches!(warm, HostEvent::Warm { ms: 2300, .. }));
    }
}
