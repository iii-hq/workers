//! The `ios-simulator::*` wire surface: typed request/response structs and
//! their registration. Every call takes an optional `tenant` (see
//! `tenant.rs`); `catalog()` lists the surface for the schema tests.

use std::sync::Arc;

use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bridge::{Bridge, WATCH_LEASE_MS, now_ms};
use crate::chat::calling_session;
use crate::control::{Act, ControlTold, Doing, UseTold, called_by_a_chat};
use crate::input;
use crate::room::{LeftOver, Storage};
use crate::sim::{MAX_READ_CHUNK, MediaInfo, Sim, content_blocks};
use crate::simctl::{Device, Runtime};
use crate::tenant::{self, Tenant};

// ── shared shapes ───────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TenantInput {
    /// Tenant whose simulators to use. Omit for `default`.
    #[serde(default)]
    pub tenant: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeviceInput {
    #[serde(default)]
    pub tenant: Option<String>,
    /// Simulator UDID from `ios-simulator::devices::list`.
    pub udid: String,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BootInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// Show the console's live preview for this boot. Default true; the
    /// Simulators page passes false because it already shows the phone.
    #[serde(default)]
    pub preview: Option<bool>,
    /// Start it although memory or disk are short. For a person who was told:
    /// an agent's is ignored.
    #[serde(default)]
    pub anyway: bool,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DevicesInput {
    /// Tenant whose simulators to list. Omit for `default`.
    #[serde(default)]
    pub tenant: Option<String>,
    /// Who asks, by the word of `ios-simulator::control`: `control.yours` is
    /// told by it.
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ControlInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// A word of the caller's own making. Whoever says it in the other calls
    /// has control. It tells one window from another and is no password.
    pub holder: String,
    /// How long to keep control, at most 60: renew it before it ends. 0 gives
    /// it back, when it is this holder's.
    pub seconds: u64,
    /// Take or renew it only while nobody else has it. Without it control is
    /// taken, whoever has it.
    #[serde(default)]
    pub if_free: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ControlOutput {
    /// Control as it is now (`yours` says whose); absent when nobody has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<ControlTold>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeviceInfo {
    #[serde(flatten)]
    pub device: Device,
    /// Someone is watching the live view.
    pub streaming: bool,
    pub recording: bool,
    /// A person has control: everybody else is refused until they give it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<ControlTold>,
    /// The chat whose agent uses it: other chats' agents wait.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_by: Option<UseTold>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeviceOutput {
    pub tenant: String,
    pub device: Device,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

// ── inputs and outputs ──────────────────────────────────────────────────

#[derive(Debug, Serialize, JsonSchema)]
pub struct TenantsOutput {
    pub tenants: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RuntimesOutput {
    pub runtimes: Vec<Runtime>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DevicesOutput {
    pub tenant: String,
    pub devices: Vec<DeviceInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateInput {
    #[serde(default)]
    pub tenant: Option<String>,
    /// Display name, e.g. `Checkout iPhone`.
    pub name: String,
    /// Device type identifier from `ios-simulator::runtimes`.
    pub device_type: String,
    /// Runtime identifier; omit for the newest one that runs `device_type`.
    #[serde(default)]
    pub runtime: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenshotInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// Return a ≤1280px JPEG preview in `content`. Default true; the PNG is
    /// saved either way.
    #[serde(default)]
    pub include_image: Option<bool>,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreenshotDetails {
    pub media: MediaInfo,
    /// The simulator's name.
    pub device: String,
    /// Screenshot pixels: the coordinate space of touch and gesture.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScreenshotOutput {
    /// `[{type:image,…}?, {type:text,…}]`.
    pub content: Value,
    pub details: ScreenshotDetails,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingStartOutput {
    /// Media name the finished recording will have.
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingStopOutput {
    /// False when nothing was recording.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaInfo>,
    pub duration_ms: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MediaListInput {
    #[serde(default)]
    pub tenant: Option<String>,
    /// Only this simulator's media.
    #[serde(default)]
    pub udid: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MediaListOutput {
    /// Newest first.
    pub media: Vec<MediaInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MediaInput {
    #[serde(default)]
    pub tenant: Option<String>,
    /// Media name from `media::list` (`<udid>/<file>`).
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MediaReadInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub name: String,
    /// Byte offset to read from. Default 0.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Bytes to read, at most 8 MiB per call. Default 8 MiB.
    #[serde(default)]
    pub length: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MediaReadOutput {
    /// Base64 of the slice.
    pub data: String,
    pub mime: String,
    pub offset: u64,
    pub total_bytes: u64,
    /// True when this slice ends the file.
    pub eof: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MediaDeleteOutput {
    pub ok: bool,
    /// False when there was no such file.
    pub removed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TouchInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// `down`, `move` or `up`.
    pub phase: String,
    /// Screenshot pixels (top-left origin).
    pub x: f64,
    pub y: f64,
    /// A second finger for pinch and two-finger drags.
    #[serde(default)]
    pub x2: Option<f64>,
    #[serde(default)]
    pub y2: Option<f64>,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GestureInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// `tap`, `double_tap`, `long_press`, `swipe` or `pinch`.
    pub kind: String,
    /// Where the gesture starts (pinch: its center), in screenshot pixels.
    pub x: f64,
    pub y: f64,
    /// Swipe end point.
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    /// Pinch: finger distance at the start and the end, in pixels. Growing
    /// zooms in, shrinking zooms out.
    #[serde(default)]
    pub from_distance: Option<f64>,
    #[serde(default)]
    pub to_distance: Option<f64>,
    /// Swipe/pinch/long-press duration. Defaults: 300 / 400 / 800 ms.
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ButtonInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// `home`, `lock` (side button), `action`, `volume_up` or `volume_down`.
    pub button: String,
    /// `press` (default), `down` or `up`.
    #[serde(default)]
    pub phase: Option<String>,
    /// How long a `press` holds the button. Default 100 ms.
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

/// What somebody types, or an error that does not repeat what came instead:
/// serde's own says it (`invalid type: integer 4821`).
fn typed<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    serde_json::from_value(value).map_err(|_| {
        serde::de::Error::custom("`text` must be a string, `keys` an array of strings")
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// Text for the focused field. US-keyboard characters are typed; anything
    /// else is pasted.
    #[serde(deserialize_with = "typed")]
    pub text: String,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// One key or a chord: `["enter"]`, `["cmd", "a"]`, `["shift", "tab"]`.
    #[serde(deserialize_with = "typed")]
    pub keys: Vec<String>,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// e.g. `com.apple.mobilesafari`.
    pub bundle_id: String,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenUrlInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// Any URL the simulator can open: `https://…` or an app scheme.
    pub url: String,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WatchInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// It is only the small preview that comes up by itself: nobody has to be
    /// looking, so an unused simulator may still be shut down.
    #[serde(default)]
    pub preview: bool,
    /// The word you took control with (`ios-simulator::control`).
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WatchOutput {
    /// Device pixels: the coordinate space of touch.
    pub device_width: u32,
    pub device_height: u32,
    /// Call again before this lapses to keep the frames coming.
    pub lease_ms: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FrameInput {
    #[serde(default)]
    pub tenant: Option<String>,
    pub udid: String,
    /// The `seq` you already have; the reply omits `frame` while it is current.
    #[serde(default)]
    pub since_seq: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FrameOutput {
    /// Base64 JPEG; absent when nothing newer than `since_seq` exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    pub width: u32,
    pub height: u32,
    pub device_width: u32,
    pub device_height: u32,
    pub seq: u64,
    pub timestamp: i64,
}

// ── catalog ─────────────────────────────────────────────────────────────

pub struct FunctionSpec {
    pub id: &'static str,
    pub description: &'static str,
    pub request: schemars::schema::RootSchema,
    pub response: schemars::schema::RootSchema,
}

fn spec<Req: JsonSchema, Resp: JsonSchema>(
    id: &'static str,
    description: &'static str,
) -> FunctionSpec {
    let generator = || schemars::r#gen::SchemaSettings::draft07().into_generator();
    FunctionSpec {
        id,
        description,
        request: generator().into_root_schema_for::<Req>(),
        response: generator().into_root_schema_for::<Resp>(),
    }
}

macro_rules! functions {
    ($( $name:ident = $id:literal, $desc:literal, $req:ty => $resp:ty; )*) => {
        $( pub const $name: (&str, &str) = ($id, $desc); )*
        /// The whole wire surface, in registration order.
        pub fn catalog() -> Vec<FunctionSpec> {
            vec![$( spec::<$req, $resp>($id, $desc) ),*]
        }
    };
}

functions! {
    TENANTS = "ios-simulator::tenants::list",
        "Operator: list tenants with simulators or media on this Mac. Never expose to tenants.",
        TenantInput => TenantsOutput;
    RUNTIMES = "ios-simulator::runtimes",
        "List installed simulator runtimes (iOS versions) and the device types each can run; feed them to devices::create.",
        TenantInput => RuntimesOutput;
    DEVICES_LIST = "ios-simulator::devices::list",
        "List the tenant's simulators with their state (Booted, Shutdown, …), and which chat's agent uses each (`used_by`): take one no other chat uses.",
        DevicesInput => DevicesOutput;
    CONTROL = "ios-simulator::control",
        "For a person at a console, never for an agent: take, renew or give back control of a simulator. Meanwhile everybody else's gestures, typing, apps and screenshots are refused.",
        ControlInput => ControlOutput;
    STORAGE = "ios-simulator::storage",
        "How much room the tenant's simulators, screenshots and recordings take, and how much the disk has left. Reads every file's entry, so it can take a while.",
        TenantInput => Storage;
    DEVICES_CREATE = "ios-simulator::devices::create",
        "Create a simulator for the tenant from a device type (and optional runtime). It starts shut down; boot it next.",
        CreateInput => DeviceOutput;
    DEVICES_DELETE = "ios-simulator::devices::delete",
        "Delete one of the tenant's simulators with its screenshots and recordings. Shuts it down first.",
        DeviceInput => Ack;
    DEVICES_BOOT = "ios-simulator::devices::boot",
        "Boot a simulator (headless; no Simulator.app window). Refused past the Mac-wide or per-tenant booted caps, and when memory or disk are short. One you boot is shut down when nobody used it for a while (idle_shutdown_minutes).",
        BootInput => DeviceOutput;
    DEVICES_SHUTDOWN = "ios-simulator::devices::shutdown",
        "Shut a simulator down, stopping its live view and any recording.",
        DeviceInput => DeviceOutput;
    DEVICES_ERASE = "ios-simulator::devices::erase",
        "Erase a shut-down simulator's content and settings (factory reset).",
        DeviceInput => DeviceOutput;
    OPEN = "ios-simulator::open",
        "Open a simulator for the user: a live iPhone floating over the console, booting it first if it is shut down. Use it (not ade::workspace::open) whenever the user asks to open, show or watch a simulator; driving one with gesture, type, button, apps or screenshot shows it too.",
        DeviceInput => DeviceOutput;
    SCREENSHOT = "ios-simulator::screenshot",
        "Take a screenshot of a booted simulator. Saves the PNG to the tenant's media and returns a preview; its pixels are the coordinate space of touch and gesture.",
        ScreenshotInput => ScreenshotOutput;
    RECORDING_START = "ios-simulator::recording::start",
        "Start recording a booted simulator's screen to an H.264 QuickTime movie (.mov) in the tenant's media.",
        DeviceInput => RecordingStartOutput;
    RECORDING_STOP = "ios-simulator::recording::stop",
        "Stop a recording and finalize the file. Succeeds with ok=false when nothing was recording.",
        DeviceInput => RecordingStopOutput;
    MEDIA_LIST = "ios-simulator::media::list",
        "List the tenant's saved screenshots and recordings, newest first.",
        MediaListInput => MediaListOutput;
    MEDIA_READ = "ios-simulator::media::read",
        "Read a saved screenshot or recording as base64, up to 8 MiB per call; page with offset until eof.",
        MediaReadInput => MediaReadOutput;
    MEDIA_DELETE = "ios-simulator::media::delete",
        "Delete a saved screenshot or recording.",
        MediaInput => MediaDeleteOutput;
    MEDIA_DELETE_LEFT_OVER = "ios-simulator::media::delete-left-over",
        "Delete for good every saved screenshot and recording of simulators that are gone. ios-simulator::storage tells first how many there are and how big (left_over). Returns what was deleted.",
        TenantInput => LeftOver;
    GESTURE = "ios-simulator::gesture",
        "Perform a touch gesture on a booted simulator: tap, double_tap, long_press, swipe or pinch, in screenshot pixels (top-left origin). Swipe up from the bottom edge to go home.",
        GestureInput => Ack;
    BUTTON = "ios-simulator::button",
        "Press a hardware button: home, lock (the side button; hold for Siri), action, volume_up or volume_down.",
        ButtonInput => Ack;
    TYPE = "ios-simulator::type",
        "Type text into the focused field of a booted simulator.",
        TypeInput => Ack;
    KEY = "ios-simulator::key",
        "Press a key or chord on the simulator's hardware keyboard: enter, backspace, tab, arrows, or [\"cmd\", \"a\"].",
        KeyInput => Ack;
    APP_LAUNCH = "ios-simulator::apps::launch",
        "Launch an installed app by bundle id.",
        AppInput => Ack;
    APP_TERMINATE = "ios-simulator::apps::terminate",
        "Terminate a running app by bundle id.",
        AppInput => Ack;
    OPEN_URL = "ios-simulator::open-url",
        "Open a URL on the simulator (Safari, or the app that owns the scheme).",
        OpenUrlInput => Ack;
    TOUCH = "ios-simulator::touch",
        "Internal: one raw touch phase (down/move/up, optional second finger) for the live view. Agents use ios-simulator::gesture.",
        TouchInput => Ack;
    WATCH = "ios-simulator::watch",
        "Internal: start or renew the live view of a simulator for 15s; frames arrive as calls of ios-simulator::on-frame-event, observed with its udid. Console plumbing; agents use ios-simulator::screenshot.",
        WatchInput => WatchOutput;
    FRAME = "ios-simulator::frame",
        "Internal: newest live-view frame of a watched simulator, or nothing when since_seq is current. Not an agent function.",
        FrameInput => FrameOutput;
}

// ── registration ────────────────────────────────────────────────────────

fn handler_err(e: String) -> Error {
    Error::Handler(e)
}

/// What a person types or touches, and the picture of their screen: nobody
/// observes these, and `main` keeps their error texts out of the traces.
pub const UNOBSERVED: [&str; 5] = [TYPE.0, KEY.0, TOUCH.0, GESTURE.0, FRAME.0];

/// Register one async function whose body gets the shared `Sim`.
fn register<Req, Resp, F, Fut>(iii: &IIIClient, sim: &Arc<Sim>, (id, desc): (&str, &str), body: F)
where
    Req: serde::de::DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Sim>, Req) -> Fut + Send + Sync + Copy + 'static,
    Fut: std::future::Future<Output = Result<Resp, String>> + Send + 'static,
{
    let sim = sim.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |Quiet(req): Quiet<Req>| {
            let sim = sim.clone();
            async move { body(sim, req).await.map_err(handler_err) }
        })
        .description(desc)
        .observable(!UNOBSERVED.contains(&id)),
    );
}

/// Begin an act on a simulator, or refuse it while a person has control or
/// another chat uses it. Call it before anything else happens, and keep it
/// until the act ended.
async fn begin(
    sim: &Arc<Sim>,
    t: &Tenant,
    udid: &str,
    holder: &Option<String>,
    doing: Doing,
) -> Result<Act, String> {
    let key = t.key(udid);
    sim.controls
        .begin_call(&sim.chats, &key, holder.as_deref(), doing)
        .await
}

/// The simulator's bridge for an act. Starting it can take a while.
async fn drive(sim: &Sim, t: &Tenant, udid: &str, act: &Act) -> Result<Arc<Bridge>, String> {
    let bridge = sim.bridge(t, udid).await?;
    act.check()?;
    Ok(bridge)
}

async fn device_info(sim: &Sim, tenant: &str, device: Device, asker: Option<&str>) -> DeviceInfo {
    DeviceInfo {
        streaming: sim
            .bridges
            .find(tenant, &device.udid)
            .is_some_and(|b| b.is_streaming()),
        recording: sim.is_recording(tenant, &device.udid).await,
        control: sim
            .controls
            .told(&format!("{tenant}/{}", device.udid), asker),
        used_by: sim.controls.user(&format!("{tenant}/{}", device.udid)),
        device,
    }
}

async fn run_app(
    sim: &Arc<Sim>,
    req: &AppInput,
    (id, _): (&str, &str),
    verb: &str,
) -> Result<Ack, String> {
    let t = sim.tenant(req.tenant.as_deref())?;
    let act = begin(sim, &t, &req.udid, &req.holder, Doing::Using).await?;
    sim.device(&t, &req.udid).await?;
    act.check()?;
    t.set.run(&[verb, &req.udid, &req.bundle_id]).await?;
    sim.used(&act, &t.name, &req.udid, id);
    Ok(Ack { ok: true })
}

pub fn register_all(iii: &Arc<IIIClient>, sim: &Arc<Sim>) {
    register(iii, sim, TENANTS, |sim, _req: TenantInput| async move {
        Ok(TenantsOutput {
            tenants: tenant::known(&sim.config.load()),
        })
    });
    register(iii, sim, RUNTIMES, |sim, req: TenantInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        Ok(RuntimesOutput {
            runtimes: sim.runtimes(&t).await?,
        })
    });
    register(
        iii,
        sim,
        DEVICES_LIST,
        |sim, req: DevicesInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let mut devices = Vec::new();
            for d in sim.devices(&t).await? {
                devices.push(device_info(&sim, &t.name, d, req.holder.as_deref()).await);
            }
            Ok(DevicesOutput {
                tenant: t.name,
                devices,
            })
        },
    );
    register(iii, sim, STORAGE, |sim, req: TenantInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        sim.storage(&t).await
    });
    register(
        iii,
        sim,
        DEVICES_CREATE,
        |sim, req: CreateInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let device = sim
                .create(&t, &req.name, &req.device_type, req.runtime.as_deref())
                .await?;
            Ok(DeviceOutput {
                tenant: t.name,
                device,
            })
        },
    );
    register(
        iii,
        sim,
        DEVICES_DELETE,
        |sim, req: DeviceInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
            sim.delete(&t, &req.udid, &act).await?;
            Ok(Ack { ok: true })
        },
    );
    register(iii, sim, DEVICES_BOOT, |sim, req: BootInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let device = sim
            .boot(&t, &req.udid, req.preview.unwrap_or(true), req.anyway, &act)
            .await?;
        if act.did() {
            sim.tell(&t.key(&req.udid), "use").await;
        }
        Ok(DeviceOutput {
            tenant: t.name,
            device,
        })
    });
    register(iii, sim, OPEN, |sim, req: DeviceInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let device = sim.boot(&t, &req.udid, true, false, &act).await?;
        sim.used(&act, &t.name, &req.udid, OPEN.0);
        Ok(DeviceOutput {
            tenant: t.name,
            device,
        })
    });
    register(
        iii,
        sim,
        DEVICES_SHUTDOWN,
        |sim, req: DeviceInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
            let device = sim.shutdown(&t, &req.udid, &act).await?;
            Ok(DeviceOutput {
                tenant: t.name,
                device,
            })
        },
    );
    register(
        iii,
        sim,
        DEVICES_ERASE,
        |sim, req: DeviceInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
            let device = sim.erase(&t, &req.udid, &act).await?;
            Ok(DeviceOutput {
                tenant: t.name,
                device,
            })
        },
    );
    register(
        iii,
        sim,
        SCREENSHOT,
        |sim, req: ScreenshotInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Looking).await?;
            let shot = sim
                .screenshot(&t, &req.udid, req.include_image.unwrap_or(true), &act)
                .await?;
            sim.used(&act, &t.name, &req.udid, SCREENSHOT.0);
            let (width, height) = (shot.width, shot.height);
            let mut text = format!(
                "Screenshot of {} ({}) saved as {}. Touch coordinates are {width}x{height} px",
                shot.device, req.udid, shot.media.name
            );
            let longest = width.max(height).max(1);
            if let Some(p) = shot.preview.as_ref().filter(|p| p.edge < longest) {
                let scale = f64::from(longest) / f64::from(p.edge);
                text += &format!(
                    "; this preview is {}x{}, so multiply what you read off it by {scale:.3}",
                    (f64::from(width) / scale).round(),
                    (f64::from(height) / scale).round(),
                );
            }
            text.push('.');
            Ok(ScreenshotOutput {
                content: content_blocks(shot.preview.map(|p| p.data), text),
                details: ScreenshotDetails {
                    media: shot.media,
                    device: shot.device,
                    width,
                    height,
                },
            })
        },
    );
    register(
        iii,
        sim,
        RECORDING_START,
        |sim, req: DeviceInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
            let name = sim.recording_start(&t, &req.udid, &act).await?;
            sim.used(&act, &t.name, &req.udid, RECORDING_START.0);
            Ok(RecordingStartOutput { name })
        },
    );
    register(
        iii,
        sim,
        RECORDING_STOP,
        |sim, req: DeviceInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let _act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
            Ok(match sim.recording_stop(&t, &req.udid).await? {
                Some((media, duration_ms)) => RecordingStopOutput {
                    ok: true,
                    media: Some(media),
                    duration_ms,
                },
                None => RecordingStopOutput {
                    ok: false,
                    media: None,
                    duration_ms: 0,
                },
            })
        },
    );
    register(
        iii,
        sim,
        MEDIA_LIST,
        |sim, req: MediaListInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            Ok(MediaListOutput {
                media: sim.media_list(&t, req.udid.as_deref()).await?,
            })
        },
    );
    register(
        iii,
        sim,
        MEDIA_READ,
        |sim, req: MediaReadInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            let offset = req.offset.unwrap_or(0);
            let length = req.length.unwrap_or(MAX_READ_CHUNK);
            let (data, read, total) = sim.media_read(&t, &req.name, offset, length).await?;
            Ok(MediaReadOutput {
                mime: if req.name.ends_with(".png") {
                    "image/png".into()
                } else {
                    "video/quicktime".into()
                },
                eof: offset + read >= total,
                data,
                offset,
                total_bytes: total,
            })
        },
    );
    register(iii, sim, MEDIA_DELETE, |sim, req: MediaInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        Ok(MediaDeleteOutput {
            ok: true,
            removed: sim.media_delete(&t, &req.name).await?,
        })
    });
    register(
        iii,
        sim,
        MEDIA_DELETE_LEFT_OVER,
        |sim, req: TenantInput| async move {
            let t = sim.tenant(req.tenant.as_deref())?;
            sim.delete_left_over(&t).await
        },
    );
    register(iii, sim, GESTURE, |sim, req: GestureInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let at = (req.x, req.y);
        let steps = match req.kind.as_str() {
            "tap" => input::tap(req.x, req.y, 60),
            "double_tap" => {
                let mut steps = input::tap(req.x, req.y, 50);
                steps.last_mut().expect("tap has steps").1 = 80;
                steps.extend(input::tap(req.x, req.y, 50));
                steps
            }
            "long_press" => input::tap(req.x, req.y, req.duration_ms.unwrap_or(800)),
            "swipe" => {
                let (Some(to_x), Some(to_y)) = (req.to_x, req.to_y) else {
                    return Err("swipe needs to_x and to_y".into());
                };
                // Starting on the bottom edge is the home-indicator swipe.
                input::swipe(at, (to_x, to_y), req.duration_ms.unwrap_or(300))
            }
            "pinch" => {
                let (Some(from), Some(to)) = (req.from_distance, req.to_distance) else {
                    return Err("pinch needs from_distance and to_distance".into());
                };
                input::pinch(at, from, to, req.duration_ms.unwrap_or(400))
            }
            other => return Err(format!("unknown gesture '{other}'")),
        };
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let bridge = drive(&sim, &t, &req.udid, &act).await?;
        sim.used(&act, &t.name, &req.udid, GESTURE.0);
        bridge.play(steps, &act).await?;
        Ok(Ack { ok: true })
    });
    register(iii, sim, BUTTON, |sim, req: ButtonInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let phase = req.phase.as_deref().unwrap_or("press");
        if !matches!(phase, "press" | "down" | "up") {
            return Err(format!("unknown phase '{phase}'"));
        }
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let bridge = drive(&sim, &t, &req.udid, &act).await?;
        sim.used(&act, &t.name, &req.udid, BUTTON.0);
        let cmd = |phase: &str| json!({ "op": "button", "button": req.button, "phase": phase });
        if phase == "press" {
            let held = req.duration_ms.unwrap_or(100).min(10_000);
            let steps = vec![(cmd("down"), held), (cmd("up"), 0)];
            bridge.play(steps, &act).await?;
        } else {
            bridge.call(cmd(phase), &act).await?;
        }
        Ok(Ack { ok: true })
    });
    register(iii, sim, TYPE, |sim, req: TypeInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        sim.type_text(&t, &req.udid, &req.text, &act).await?;
        sim.used(&act, &t.name, &req.udid, TYPE.0);
        Ok(Ack { ok: true })
    });
    register(iii, sim, KEY, |sim, req: KeyInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let cmds = input::chord_commands(&req.keys)?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let bridge = drive(&sim, &t, &req.udid, &act).await?;
        sim.used(&act, &t.name, &req.udid, KEY.0);
        bridge
            .play(cmds.into_iter().map(|c| (c, 0)).collect(), &act)
            .await?;
        Ok(Ack { ok: true })
    });
    register(iii, sim, APP_LAUNCH, |sim, req: AppInput| async move {
        run_app(&sim, &req, APP_LAUNCH, "launch").await
    });
    register(iii, sim, APP_TERMINATE, |sim, req: AppInput| async move {
        run_app(&sim, &req, APP_TERMINATE, "terminate").await
    });
    register(iii, sim, OPEN_URL, |sim, req: OpenUrlInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        sim.device(&t, &req.udid).await?;
        act.check()?;
        t.set.run(&["openurl", &req.udid, &req.url]).await?;
        sim.used(&act, &t.name, &req.udid, OPEN_URL.0);
        Ok(Ack { ok: true })
    });
    register(iii, sim, TOUCH, |sim, req: TouchInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let act = begin(&sim, &t, &req.udid, &req.holder, Doing::Using).await?;
        let bridge = drive(&sim, &t, &req.udid, &act).await?;
        if !matches!(req.phase.as_str(), "down" | "move" | "up") {
            return Err("phase must be down, move or up".into());
        }
        let mut cmd = json!({ "op": "touch", "phase": req.phase, "x": req.x, "y": req.y });
        if let (Some(x2), Some(y2)) = (req.x2, req.y2) {
            cmd["x2"] = json!(x2);
            cmd["y2"] = json!(y2);
        }
        // The live view awaits each call before sending the next, so plain
        // ordered writes are enough; waiting for the HID ack would halve
        // the drag rate.
        bridge.send(cmd, &act).await?;
        Ok(Ack { ok: true })
    });
    register(iii, sim, CONTROL, |sim, req: ControlInput| async move {
        if called_by_a_chat() {
            return Err("control is for a person at a console, not for a chat".into());
        }
        if req.holder.trim().is_empty() || req.holder.len() > 200 {
            return Err("holder must be 1-200 characters".into());
        }
        let t = sim.tenant(req.tenant.as_deref())?;
        let asked = sim
            .control(&t, &req.udid, &req.holder, req.seconds, req.if_free)
            .await?;
        Ok(ControlOutput {
            control: asked.control,
        })
    });
    register(iii, sim, WATCH, |sim, req: WatchInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        let bridge = sim.bridge(&t, &req.udid).await?;
        if !req.preview {
            sim.controls.seen(&t.key(&req.udid));
        }
        bridge.watch(&sim.config.load()).await?;
        let (device_width, device_height) = bridge.size();
        Ok(WatchOutput {
            device_width,
            device_height,
            lease_ms: WATCH_LEASE_MS,
        })
    });
    register(iii, sim, FRAME, |sim, req: FrameInput| async move {
        let t = sim.tenant(req.tenant.as_deref())?;
        // Another person may go on watching, a chat may not.
        if let Some(session) = calling_session() {
            let key = t.key(&req.udid);
            sim.controls.may_call(&key, Some(&session), None)?;
        }
        let bridge = sim
            .bridges
            .find(&t.name, &req.udid)
            .ok_or("not watched; call ios-simulator::watch first")?;
        let (device_width, device_height) = bridge.size();
        let latest = bridge.latest();
        let fresh = latest
            .as_ref()
            .filter(|f| req.since_seq.is_none_or(|s| f.seq > s));
        Ok(FrameOutput {
            frame: fresh.map(|f| f.data.clone()),
            width: latest.as_ref().map_or(0, |f| f.width),
            height: latest.as_ref().map_or(0, |f| f.height),
            device_width,
            device_height,
            seq: latest.as_ref().map_or(0, |f| f.seq),
            timestamp: latest.as_ref().map_or(now_ms(), |f| f.timestamp),
        })
    });
}
