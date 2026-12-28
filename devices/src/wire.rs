//! What goes into the `devices::*` functions and comes out, and `catalog()`,
//! which lists them for the tests.

use iii_sdk::InputStream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::leases::{Coming, Held, Owner, Stage};
use crate::models::Model;
use crate::typed;

// ── what goes in and out ────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NoInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

/// Where devices come from.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    /// `simlock`: a Simlock pool.
    pub kind: String,
    /// So many devices this server may have there at once.
    pub max_devices: u32,
    /// Why it can't be used as it is in the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChatInfo {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeviceInfo {
    /// What the other functions call `device`.
    pub id: String,
    /// The id of the source it is from.
    pub source: String,
    /// `ios` or `android`.
    pub platform: String,
    pub model: String,
    pub version: String,
    /// The chat it was opened for. Only that chat's agent may use it; without
    /// one, a person opened it for any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ComingInfo {
    /// What it is called once it is there, too.
    pub id: String,
    pub source: String,
    pub platform: String,
    pub model: String,
    /// `asking`, `queued`, `preparing` or `failed`.
    pub stage: String,
    /// The place in the pool's line, while queued.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
    /// Why it didn't come.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub sources: Vec<SourceInfo>,
    pub devices: Vec<DeviceInfo>,
    /// Asked for and not there yet, or why they didn't come.
    pub coming: Vec<ComingInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModelsInput {
    /// Only this source's: its id from `devices::list`.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelInfo {
    pub source: String,
    pub platform: String,
    pub model: String,
    pub version: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceProblem {
    pub source: String,
    pub why: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelsOutput {
    pub models: Vec<ModelInfo>,
    /// Sources that couldn't be asked.
    pub problems: Vec<SourceProblem>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenInput {
    /// A model from `devices::models`, such as `iPhone 17 Pro`.
    pub model: String,
    /// Omit for the first source that has the model.
    #[serde(default)]
    pub source: Option<String>,
    /// Seconds to wait for it, at most 25 (the default). 0 answers at once.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// One of the two.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenOutput {
    /// It is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceInfo>,
    /// It is on its way: look for it in `devices::list`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coming: Option<ComingInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeviceInput {
    /// Its id from `devices::list`.
    pub device: String,
}

/// All of it is shown to the person who is asked, and has to be as
/// `devices::list` tells it.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseAnyInput {
    pub device: String,
    /// Its model, such as `iPhone 17 Pro`.
    pub model: String,
    /// The name of the chat that opened it, `another chat` when that has none,
    /// or `a person`.
    pub opened_by: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ShotDetails {
    pub model: String,
    /// The screen in pixels: what gestures are given in.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ShotOutput {
    /// `[{type:image,…}, {type:text,…}]`.
    pub content: Value,
    pub details: ShotDetails,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GestureInput {
    pub device: String,
    /// `tap`, `double_tap`, `long_press` or `swipe`.
    pub kind: String,
    /// Where it starts, in screenshot pixels from the top left.
    pub x: f64,
    pub y: f64,
    /// Where a swipe ends.
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    /// Of a swipe or a long press. Defaults: 300 / 800 ms.
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ButtonInput {
    pub device: String,
    /// `home`, `lock`, `recents` or, on Android, `back`.
    pub button: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeInput {
    pub device: String,
    /// Text for the focused field. Letters no US keyboard has are pasted on
    /// iOS, and refused on Android.
    #[serde(deserialize_with = "typed::text")]
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyInput {
    pub device: String,
    /// One key or a chord: `["enter"]`, `["cmd", "a"]`.
    #[serde(deserialize_with = "typed::keys")]
    pub keys: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppInput {
    pub device: String,
    /// Bundle id or package, such as `com.apple.mobilesafari`.
    pub app: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UrlInput {
    pub device: String,
    /// `https://…`, or an app's own scheme.
    pub url: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TouchInput {
    pub device: String,
    /// `down`, `move` or `up`.
    pub phase: String,
    /// Where, as a part of the screen's width and height: 0 to 1.
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WatchOutput {
    /// Frames as Simlock sends them: a length of 4 bytes that counts the tag, a
    /// tag, and what belongs to it.
    pub picture: InputStream,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SourceInput {
    pub source: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceTestOutput {
    pub ok: bool,
    /// How many models it can lend.
    pub models: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

// ── the list of functions ───────────────────────────────────────────────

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
    LIST = "devices::list",
        "List the simulators and emulators this server has open on other computers, whose chat uses each, and those on their way.",
        NoInput => ListOutput;
    MODELS = "devices::models",
        "List the iPhones, iPads and Android devices that can be opened with devices::open. Asks every source, so it can take a few seconds.",
        ModelsInput => ModelsOutput;
    OPEN = "devices::open",
        "Open a fresh simulator or emulator on another computer. It belongs to this chat until it is given back with devices::close; then it is deleted with all that is on it. Unused, it goes back after a while. When it isn't there yet, the answer says how far it is: look again with devices::list.",
        OpenInput => OpenOutput;
    CLOSE = "devices::close",
        "Give back a device this chat opened: it is deleted with all that is on it. Also stops waiting for one on its way, and puts away why one didn't come. Any other device takes devices::close-any. `ok` is false when there is no such device.",
        DeviceInput => Ack;
    CLOSE_ANY = "devices::close-any",
        "Give back any device, also one a person or another chat opened: it is deleted with all that is on it. Needs a person's approval unless their settings allow it, and what you say here is what they read, so say truly which one it is; the worker refuses anything else.",
        CloseAnyInput => Ack;
    SCREENSHOT = "devices::screenshot",
        "Take a screenshot of an open device. Its pixels are what devices::gesture takes.",
        DeviceInput => ShotOutput;
    GESTURE = "devices::gesture",
        "Touch an open device's screen: tap, double_tap, long_press or swipe, in screenshot pixels from the top left.",
        GestureInput => Ack;
    BUTTON = "devices::button",
        "Press a button of an open device: home, lock, recents or, on Android, back.",
        ButtonInput => Ack;
    TYPE = "devices::type",
        "Type text into the focused field of an open device.",
        TypeInput => Ack;
    KEY = "devices::key",
        "Press a key or a chord on an open device's keyboard: enter, backspace, tab, arrows, or [\"cmd\", \"a\"].",
        KeyInput => Ack;
    APP_LAUNCH = "devices::apps::launch",
        "Start an app that is on an open device, by its bundle id or package.",
        AppInput => Ack;
    APP_TERMINATE = "devices::apps::terminate",
        "Stop an app on an open device, by its bundle id or package.",
        AppInput => Ack;
    OPEN_URL = "devices::open-url",
        "Open an address on an open device, in its browser or the app that owns the scheme.",
        UrlInput => Ack;
    TOUCH = "devices::touch",
        "Internal: one finger going down, moving or going up, for the live view. Agents use devices::gesture.",
        TouchInput => Ack;
    WATCH = "devices::watch",
        "Internal: the live picture of an open device as a stream of frames, for as long as it is read. Agents use devices::screenshot.",
        DeviceInput => WatchOutput;
    SOURCE_TEST = "devices::sources::test",
        "For a person in the settings: whether a source answers, and a pool takes its token.",
        SourceInput => SourceTestOutput;
}

// ── in words ────────────────────────────────────────────────────────────

fn chat_info(owner: Option<Owner>) -> Option<ChatInfo> {
    owner.map(|o| ChatInfo {
        id: o.id,
        name: o.name,
    })
}

pub(crate) fn device_info((id, held): (String, Held)) -> DeviceInfo {
    DeviceInfo {
        id,
        source: held.pool,
        platform: held.lease.platform,
        model: held.lease.device,
        version: held.lease.os,
        chat: chat_info(held.owner),
    }
}

pub(crate) fn coming_info((id, coming): (String, Coming)) -> ComingInfo {
    let (stage, place, why) = match coming.stage {
        Stage::Asking => ("asking", None, None),
        Stage::Queued(place) => ("queued", place, None),
        Stage::Preparing => ("preparing", None, None),
        Stage::Failed(why) => ("failed", None, Some(why)),
    };
    ComingInfo {
        id,
        source: coming.pool,
        platform: coming.model.platform.as_str().to_string(),
        model: coming.model.name,
        stage: stage.to_string(),
        place,
        why,
        chat: chat_info(coming.owner),
    }
}

pub(crate) fn model_info(source: &str, model: Model) -> ModelInfo {
    ModelInfo {
        source: source.to_string(),
        platform: model.platform.as_str().to_string(),
        model: model.name,
        version: model.version,
    }
}
