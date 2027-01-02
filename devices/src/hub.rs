//! Expo's device hub (`expo-device-hub`): `serve-sim` for iPhones and
//! `serve-emu` for Android, over HTTP and WebSocket. One runs on a machine we
//! reach over SSH, and one beside every Expo simulator.
//!
//! Its token controls every device there. It goes to this one address only, and
//! no error repeats what the hub wrote.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::header::{self, HeaderValue};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::Url;

use crate::input::Screen;
use crate::models::Platform;
use crate::source::{Failure, Input, Picture, Socket, Speaks, Token, other};

mod avc;
pub mod emu;
mod live;

const TIMEOUT: Duration = Duration::from_secs(15);
/// The hub gives `simctl` 30 seconds, and says itself when that wasn't enough.
const LIST_WITHIN: Duration = Duration::from_secs(40);
/// It waits 120 seconds for a simulator and 180 for an emulator. What it says
/// then is worth waiting for: which emulator has to be stopped again.
const BOOT_IOS_WITHIN: Duration = Duration::from_secs(130);
const BOOT_ANDROID_WITHIN: Duration = Duration::from_secs(240);
const ATTACH_WITHIN: Duration = Duration::from_secs(180);
const SHUTDOWN_WITHIN: Duration = Duration::from_secs(45);
const SCREENSHOT_WITHIN: Duration = Duration::from_secs(20);
/// More than any picture of a screen, and than any list.
const MOST: usize = 64 * 1024 * 1024;

/// Where the two servers are at an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paths {
    /// Beside each other, each under its own path: a hub on a machine.
    Hub,
    /// serve-sim at the root: the preview beside an Expo simulator.
    Preview,
}

/// The size of each screen, told to the input lines that need it.
type Screens = Arc<Mutex<HashMap<String, watch::Sender<Screen>>>>;

#[derive(Clone)]
pub struct Hub {
    http: Client,
    address: Url,
    token: Token,
    paths: Paths,
    screens: Screens,
}

/// A device as the hub lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HubDevice {
    /// An emulator's is its serial while it runs, and its name while it doesn't.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    pub platform: Platform,
    pub booted: bool,
    /// Somebody's phone, plugged in there.
    pub physical: bool,
}

#[derive(Debug, Default)]
pub struct HubList {
    pub devices: Vec<HubDevice>,
    /// It couldn't list these: one that is missing may be there all the same.
    pub ios_unsure: bool,
    pub android_unsure: bool,
}

#[derive(Deserialize)]
struct Listed {
    simulators: Vec<HubDevice>,
    emulators: Vec<HubDevice>,
    #[serde(default)]
    errors: Vec<Said>,
}

#[derive(Deserialize)]
struct Said {
    message: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct Done {
    ok: bool,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    serial: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    errors: Vec<Said>,
}

/// A device didn't start.
#[derive(Debug, PartialEq, Eq)]
pub struct NotStarted {
    pub why: Failure,
    /// An emulator that may be running all the same.
    pub left: Option<String>,
}

/// How far `serve-emu` is with an emulator's picture.
#[derive(Debug, PartialEq, Eq)]
pub enum Warm {
    Ready,
    /// It failed a moment ago, and tries again in some seconds.
    CoolingDown,
    Failed,
    /// It said something else: asking again changes nothing.
    Unknown,
}

pub(crate) fn away() -> Failure {
    Failure::Unreachable(
        "the helper beside this device doesn't answer; try again in a moment".into(),
    )
}

fn refused() -> Failure {
    other("the helper beside this device couldn't do that; try again")
}

/// An emulator's serial: nothing an option could be made of.
pub fn is_serial(id: &str) -> bool {
    id.strip_prefix("emulator-")
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

impl Hub {
    pub fn new(address: Url, token: Token, paths: Paths) -> Result<Self, String> {
        let mut http = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10));
        // This same machine is asked directly.
        if address.scheme() == "http" {
            http = http.no_proxy();
        }
        Ok(Self {
            http: http.build().map_err(|_| "no HTTP client".to_string())?,
            address,
            token,
            paths,
            screens: Screens::default(),
        })
    }

    /// `parts` one by one, so that an id can't lead to another route.
    fn route(&self, parts: &[&str]) -> Url {
        let mut url = self.address.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(parts);
        }
        url
    }

    /// A route of the server for this platform.
    fn of(&self, platform: Platform, parts: &[&str]) -> Url {
        let server: &[&str] = match (self.paths, platform) {
            (Paths::Preview, Platform::Ios) => &[],
            (Paths::Hub, Platform::Ios) => &["vendor", "serve-sim"],
            (_, Platform::Android) => &["vendor", "serve-emu"],
        };
        self.route(&[server, parts].concat())
    }

    /// The same for one device, as most routes name it.
    fn of_device(&self, platform: Platform, parts: &[&str], device: &str) -> Url {
        let mut url = self.of(platform, parts);
        url.query_pairs_mut().append_pair("device", device);
        url
    }

    /// The token goes out here and in [`Self::connect`], and nowhere else.
    async fn send(&self, request: RequestBuilder) -> Result<Response, Failure> {
        let request = request.bearer_auth(self.token.expose());
        request.send().await.map_err(|_| away())
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        within: Duration,
    ) -> Result<T, Failure> {
        let answer = self.send(request.timeout(within)).await?;
        let bytes = body(fine(answer)?).await?;
        serde_json::from_slice(&bytes).map_err(|_| refused())
    }

    /// Whether it is there. Asked without the token: any other program could
    /// listen on a port that `ssh` just let go of.
    pub async fn ready(&self, within: Duration) -> bool {
        let answer = self.http.get(self.route(&["readyz"])).timeout(within);
        answer.send().await.is_ok_and(|a| a.status().is_success())
    }

    pub async fn list(&self) -> Result<HubList, Failure> {
        let url = self.route(&["api", "devices"]);
        let listed: Listed = self.json(self.http.get(url), LIST_WITHIN).await?;
        let failed = |starts: &[&str]| {
            let mut said = listed.errors.iter().map(|e| e.message.as_str());
            said.any(|message| starts.iter().any(|start| message.starts_with(start)))
        };
        Ok(HubList {
            ios_unsure: listed.simulators.is_empty()
                && failed(&[
                    "[apple-utils] Failed to run `xcrun simctl list devices",
                    "[apple-utils] Failed to parse JSON output:",
                    "[apple-utils] Failed to list devices:",
                    "[apple-utils] `xcrun simctl list devices --json` did not respond within ",
                ]),
            // Then it doesn't even ask which emulators run.
            android_unsure: failed(&["[android-utils] Failed to run `avdmanager list avd`"]),
            devices: [listed.simulators, listed.emulators].concat(),
        })
    }

    /// Start a device: what it is called from now on. An emulator's id changes.
    pub async fn boot(&self, device: &HubDevice) -> Result<String, NotStarted> {
        let within = match device.platform {
            Platform::Ios => BOOT_IOS_WITHIN,
            Platform::Android => BOOT_ANDROID_WITHIN,
        };
        // It starts an emulator by its name.
        let wish = json!({
            "platform": device.platform.as_str(), "id": device.id, "name": device.name
        });
        let request = self.http.post(self.route(&["api", "devices", "boot"]));
        let done: Done = self
            .json(request.json(&wish), within)
            .await
            .map_err(|why| NotStarted { why, left: None })?;
        if done.ok {
            return Ok(done.serial.or(done.id).unwrap_or_else(|| device.id.clone()));
        }
        let ended = |e: &String| e.starts_with("The emulator process for ");
        let left = done.serial.clone().filter(|serial| {
            device.platform == Platform::Android
                && is_serial(serial)
                && !done.error.as_ref().is_some_and(ended)
        });
        Err(NotStarted {
            why: other(not_started(&done)),
            left,
        })
    }

    /// Let serve-sim take hold of a simulator that runs. Asked again, it changes
    /// nothing.
    pub async fn attach(&self, udid: &str) -> Result<(), Failure> {
        let url = self.of(Platform::Ios, &["grid", "api", "start"]);
        self.done(
            self.http.post(url).json(&json!({ "udid": udid })),
            ATTACH_WITHIN,
        )
        .await
    }

    pub async fn shutdown(&self, platform: Platform, id: &str) -> Result<(), Failure> {
        let request = match platform {
            // The hub's own way leaves serve-sim's hold on it behind.
            Platform::Ios => {
                let url = self.of(platform, &["grid", "api", "shutdown"]);
                self.http.post(url).json(&json!({ "udid": id }))
            }
            Platform::Android => {
                let url = self.route(&["api", "devices", "shutdown"]);
                let wish = json!({ "platform": platform.as_str(), "id": id });
                self.http.post(url).json(&wish)
            }
        };
        self.done(request, SHUTDOWN_WITHIN).await
    }

    async fn done(&self, request: RequestBuilder, within: Duration) -> Result<(), Failure> {
        let done: Done = self.json(request, within).await?;
        if done.ok { Ok(()) } else { Err(refused()) }
    }

    /// Have `serve-emu` begin with an emulator's picture, which takes a while.
    pub async fn warm(&self, serial: &str, within: Duration) -> Result<Warm, Failure> {
        let url = self.of_device(Platform::Android, &["health"], serial);
        let answer = self.send(self.http.get(url).timeout(within)).await?;
        let status = answer.status();
        let said: Value = serde_json::from_slice(&body(answer).await?).unwrap_or_default();
        Ok(if status.is_success() && said["ok"] == true {
            Warm::Ready
        } else if status != StatusCode::SERVICE_UNAVAILABLE {
            Warm::Unknown
        } else if said["error"]
            .as_str()
            .is_some_and(|e| e.contains("cooling down after a failure"))
        {
            Warm::CoolingDown
        } else {
            Warm::Failed
        })
    }

    /// The screen as PNG or JPEG.
    pub async fn screenshot(&self, platform: Platform, device: &str) -> Result<Vec<u8>, Failure> {
        let url = self.of_device(platform, &["api", "screenshot"], device);
        let request = self
            .http
            .request(Method::POST, url)
            .timeout(SCREENSHOT_WITHIN);
        let picture = body(fine(self.send(request).await?)?).await?;
        if let Some(size) = size_of(&picture) {
            self.sized(device, size);
        }
        Ok(picture)
    }

    pub async fn input(&self, platform: Platform, device: &str) -> Result<Input, Failure> {
        match platform {
            Platform::Ios => {
                self.prime(device).await;
                Ok(Input {
                    socket: self
                        .connect(platform, &["helper", "ws"], device, "")
                        .await?,
                    speaks: Speaks::ServeSim,
                    screen: None,
                })
            }
            Platform::Android => {
                // Gestures come in a screenshot's pixels, and serve-emu tells
                // the size of its video only, which can be another.
                if self.screen(device).is_none() {
                    self.screenshot(platform, device).await?;
                }
                let screen = self.screen(device).ok_or_else(refused)?;
                Ok(Input {
                    socket: self.connect(platform, &["ws"], device, "video=0").await?,
                    speaks: Speaks::ServeEmu,
                    screen: Some(screen),
                })
            }
        }
    }

    /// serve-sim takes input and tells its screen only once it captures, and its
    /// video doesn't reliably begin that. The still pictures do; one is enough.
    async fn prime(&self, device: &str) {
        let url = self.of(Platform::Ios, &["helper", device, "stream.mjpeg"]);
        let begun = async {
            if let Ok(mut answer) = self.send(self.http.get(url)).await {
                let _ = answer.chunk().await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), begun).await;
    }

    async fn connect(
        &self,
        platform: Platform,
        parts: &[&str],
        device: &str,
        more: &str,
    ) -> Result<Socket, Failure> {
        let mut url = self.of_device(platform, parts, device);
        if let Some((key, value)) = more.split_once('=') {
            url.query_pairs_mut().append_pair(key, value);
        }
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|()| away())?;
        let mut request = url.as_str().into_client_request().map_err(|_| away())?;
        let secret = |text: String| -> Result<HeaderValue, Failure> {
            let mut value = HeaderValue::try_from(text)
                .map_err(|_| other("the token has characters no token has"))?;
            value.set_sensitive(true);
            Ok(value)
        };
        let token = self.token.expose();
        let headers = request.headers_mut();
        headers.insert(header::AUTHORIZATION, secret(format!("Bearer {token}"))?);
        if self.paths == Paths::Preview {
            // As T3 Code asks a preview, whose proxy may look at this one only.
            let server = match platform {
                Platform::Ios => "serve-sim",
                Platform::Android => "serve-emu",
            };
            let protocol = secret(format!("{server}.token.{token}"))?;
            headers.insert(header::SEC_WEBSOCKET_PROTOCOL, protocol);
        }
        let opened = tokio::time::timeout(TIMEOUT, connect_async(request)).await;
        match opened {
            Ok(Ok((socket, _))) => Ok(socket),
            _ => Err(away()),
        }
    }

    /// The live picture in Simlock's frames.
    pub async fn picture(&self, platform: Platform, device: &str) -> Result<Picture, Failure> {
        match platform {
            Platform::Ios => live::sim(self, device).await,
            Platform::Android => live::emu(self, device).await,
        }
    }

    // ── screens ─────────────────────────────────────────────────────────

    fn screen(&self, device: &str) -> Option<watch::Receiver<Screen>> {
        let screens = self.screens.lock().unwrap_or_else(PoisonError::into_inner);
        screens.get(device).map(watch::Sender::subscribe)
    }

    fn sized(&self, device: &str, (width, height): (u32, u32)) {
        let screen = Screen {
            width: width.into(),
            height: height.into(),
            input_unavailable: false,
        };
        let mut screens = self.screens.lock().unwrap_or_else(PoisonError::into_inner);
        let known = screens
            .entry(device.to_string())
            .or_insert_with(|| watch::Sender::new(screen));
        known.send_if_modified(|now| std::mem::replace(now, screen) != screen);
    }

    /// Its video has another size: maybe the device was turned.
    fn turned(&self, device: &str, (width, height): (u32, u32)) {
        let screens = self.screens.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(known) = screens.get(device) else {
            return;
        };
        known.send_if_modified(|now| {
            let turned = (width > height) != (now.width > now.height);
            if turned {
                std::mem::swap(&mut now.width, &mut now.height);
            }
            turned
        });
    }
}

/// The answer, unless it is a refusal. What it says stays here.
fn fine(answer: Response) -> Result<Response, Failure> {
    if answer.status().is_success() {
        Ok(answer)
    } else {
        Err(refused())
    }
}

async fn body(mut answer: Response) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    while let Some(piece) = answer.chunk().await.map_err(|_| away())? {
        bytes.extend_from_slice(&piece);
        if bytes.len() > MOST {
            return Err(refused());
        }
    }
    Ok(bytes)
}

fn size_of(picture: &[u8]) -> Option<(u32, u32)> {
    let picture = image::ImageReader::new(Cursor::new(picture)).with_guessed_format();
    let (width, height) = picture.ok()?.into_dimensions().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Why, by what the hub tells of it: its own words can hold paths there.
fn not_started(done: &Done) -> &'static str {
    let said = done
        .errors
        .iter()
        .flat_map(|e| [Some(&e.message), e.error.as_ref()]);
    let said: Vec<String> = [done.error.as_ref()]
        .into_iter()
        .chain(said)
        .flatten()
        .map(|text| text.to_lowercase())
        .collect();
    let any = |words: &[&str]| {
        said.iter()
            .any(|text| words.iter().any(|w| text.contains(w)))
    };
    let full = |text: &String| {
        text.contains("no space left")
            || ["insufficient", "not enough"]
                .iter()
                .any(|w| text.contains(w))
                && ["disk", "space"].iter().any(|w| text.contains(w))
    };
    if said.iter().any(full) {
        "the device didn't start: its machine has too little room on its disk"
    } else if any(&["timed out", "timeout", "did not respond within"]) {
        "the device didn't start in time; try again, or start it once on its machine"
    } else {
        "the device didn't start; start it once on its machine to see why"
    }
}
