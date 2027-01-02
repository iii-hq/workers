//! What goes into the `devices::*` functions and comes out, and `catalog()`,
//! which lists them for the tests.

use iii_sdk::InputStream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::allowed::Phone;
use crate::config::{MachineConfig, Settings};
use crate::leases::{Coming, Held, Owner, Stage};
use crate::models::Model;
use crate::source::{Closing, PlatformThere, Shows};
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
    /// `simlock`: a Simlock pool. `ssh`: a machine over SSH. `expo`: Expo's cloud
    /// simulators, which cost money.
    pub kind: String,
    /// So many devices this server may have there at once.
    pub max_devices: usize,
    /// Minutes a device stays open there at most, where there is such a limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_minutes: Option<u32>,
    /// US cents one costs for each minute, by the settings, where it costs money.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cents_per_minute: Option<u32>,
    /// Something of ours is there, and it can't be reached now. It is looked for.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reconnecting: bool,
    /// One that isn't listed here any more may still be running and cost money.
    /// It is looked for until that is settled.
    pub may_still_cost: bool,
    /// It can't be told any more what was started there in a day: nothing starts
    /// until a person starts the count again, on the Devices page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub count_lost: bool,
    /// Minutes that all sources costing money may take together in 24 hours. Only
    /// a command at this worker's computer changes it, `devices allow`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes_a_day: Option<u32>,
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
    /// Its id among that source's models, where it has devices of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub there: Option<String>,
    /// `ios` or `android`.
    pub platform: String,
    pub model: String,
    pub version: String,
    /// What closing it does: `deleted` with all that is on it, `shut_down`,
    /// `left_running` as it was before, or `given_back`, a real phone.
    pub closing: Closing,
    /// Its machine can't be reached now. It is looked for, and comes back by
    /// itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reconnecting: bool,
    /// Where its live picture comes from: `frames` through `devices::watch`, or
    /// `webrtc` straight to the browser.
    pub picture: Shows,
    /// When its source ends it by itself, at the latest: milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends_ms: Option<u64>,
    /// A real phone: since when it is allowed at this worker's computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_since_ms: Option<u64>,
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
    /// Which one it is, where the source has its own devices. `devices::open`
    /// takes it instead of the model's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// It runs already, and goes on running when it is closed here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub running: bool,
    /// A real phone of a pool: only a person opens it, by its `id`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
    /// Since when it is allowed at this computer: milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_since_ms: Option<u64>,
    /// Allowed until somebody says no there, not only while it is used and
    /// plugged in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stays_allowed: bool,
    /// What opening it costs, in words, where it costs money.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<String>,
    /// Why it can't be opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// A real phone that isn't allowed: what somebody types at this worker's
    /// computer to allow it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_with: Option<String>,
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
    /// A model from `devices::models`, such as `iPhone 17 Pro`, or its id there.
    pub model: String,
    /// Omit for the first source that has the model and costs nothing.
    #[serde(default)]
    pub source: Option<String>,
    /// A person knows that this one costs money, and wants it. Needs `source`,
    /// and does nothing for an agent.
    #[serde(default)]
    pub pay: bool,
    /// Seconds to wait for it, at most 25 (the default). 0 answers at once.
    #[serde(default)]
    pub wait: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SourceInput {
    /// Its id from `devices::list`.
    pub source: String,
}

/// All of it is shown to the person who is asked, and has to be as the settings
/// have it: nothing else may stand there.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenPaidInput {
    /// Its id from `devices::models`.
    pub source: String,
    /// Its model there, such as `iPhone (Expo Simulator)`.
    pub model: String,
    /// The model's `cost` from `devices::models`, word for word.
    pub cost: String,
    /// Ask for more than this one: so many minutes in all, for this chat, today.
    /// Later ones then take `devices::open`, without a question about the money.
    /// Leave it out unless the work needs several.
    #[serde(default)]
    pub chat_minutes: Option<u32>,
    /// With `chat_minutes`: what they cost at most, such as `$6.00`.
    #[serde(default)]
    pub chat_cost: Option<String>,
    /// Seconds to wait for it, at most 25 (the default). 0 answers at once.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// An input together with all of what came: the gate compares it with what the
/// person allowed.
pub(crate) struct Whole<T> {
    pub all: Value,
    pub input: T,
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for Whole<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let all = Value::deserialize(deserializer)?;
        let mut said = all.clone();
        if let Some(said) = said.as_object_mut() {
            // The engine's own.
            said.remove("_caller_worker_id");
        }
        let input = serde_json::from_value(said).map_err(serde::de::Error::custom)?;
        Ok(Self { all, input })
    }
}

impl<T: JsonSchema> JsonSchema for Whole<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }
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
    /// What closing does to it: `deleted`, `shut_down` or `left_running`.
    #[serde(default)]
    pub closing: Option<Closing>,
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
    /// Of a swipe or a long press, at most 10000. Defaults: 300 / 800 ms.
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

#[derive(Debug, Serialize, JsonSchema)]
pub struct UrlOutput {
    pub ok: bool,
    /// What to know about the address that was opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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

/// A server that helps a browser to reach the picture, as browsers take it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IceServer {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WebRtcSettings {
    pub ice_servers: Vec<IceServer>,
    /// `all` or `relay`.
    pub ice_transport_policy: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OfferInput {
    pub device: String,
    /// A random UUID for this one look at it.
    pub session: String,
    /// The browser's offer, with all its candidates.
    pub sdp: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OfferOutput {
    /// The simulator's answer.
    pub sdp: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewerInput {
    pub device: String,
    /// The one from `devices::webrtc::offer`.
    pub session: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AccountInfo {
    pub name: String,
    /// At most 100.
    pub projects: Vec<ProjectInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AccountOutput {
    pub signed_in_as: String,
    pub accounts: Vec<AccountInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SourceTestInput {
    /// A saved one, by its id.
    #[serde(default)]
    pub source: Option<String>,
    /// Or a machine as it would be saved.
    #[serde(default)]
    pub ssh: Option<MachineConfig>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AccountInput {
    /// A saved Expo source, by its id.
    #[serde(default)]
    pub source: Option<String>,
    /// Or where the token is that isn't in the settings yet: `secret://NAME`.
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceTestOutput {
    pub ok: bool,
    /// How many models a pool can lend.
    pub models: usize,
    /// What a machine has, and what is missing. Looking puts nothing on it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<PlatformThere>,
    /// Whose the token is, at Expo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_in_as: Option<String>,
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
        /// The ids of all of it.
        pub const IDS: &[&str] = &[$( $id ),*];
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
        "Open a simulator or emulator on another computer. It belongs to this chat until it is given back with devices::close. Its `closing` says what becomes of it then: a fresh one from a pool is deleted with all that is on it, one of a machine is shut down, or left running if it ran before. Unused, it goes back after a while. When it isn't there yet, the answer says how far it is: look again with devices::list. One with a `cost` takes devices::open-paid.",
        OpenInput => OpenOutput;
    OPEN_PAID = "devices::open-paid",
        "Open a simulator that costs money (`cost` in devices::models). The person is asked first, and what you say here is what they read; the worker refuses anything but the true cost. Close it as soon as you are done: every minute is charged.",
        OpenPaidInput => OpenOutput;
    CLOSE = "devices::close",
        "Give back a device this chat opened. What becomes of it is its `closing` in devices::list: a pool's is deleted with all that is on it. Also stops waiting for one on its way, and puts away why one didn't come. Any other device takes devices::close-any. `ok` is false when there is no such device.",
        DeviceInput => Ack;
    CLOSE_ANY = "devices::close-any",
        "Give back any device, also one a person or another chat opened. What becomes of it is its `closing` in devices::list: a pool's is deleted with all that is on it. Needs a person's approval unless their settings allow it, and what you say here is what they read, so say truly which one it is; the worker refuses anything else.",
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
        "Open an address on an open device, in its browser or the app that owns the scheme. `localhost` there is not this server: use an address that device reaches.",
        UrlInput => UrlOutput;
    TOUCH = "devices::touch",
        "Internal: one finger going down, moving or going up, for the live view. Agents use devices::gesture.",
        TouchInput => Ack;
    WATCH = "devices::watch",
        "Internal: the live picture of an open device as a stream of frames, for as long as it is read. Agents use devices::screenshot.",
        DeviceInput => WatchOutput;
    WEBRTC_SETTINGS = "devices::webrtc::settings",
        "Internal: how a browser reaches the live picture of a device whose `picture` is webrtc. Agents use devices::screenshot.",
        DeviceInput => WebRtcSettings;
    WEBRTC_OFFER = "devices::webrtc::offer",
        "Internal: take a browser's offer to a device whose `picture` is webrtc, and bring back the answer. Agents use devices::screenshot.",
        OfferInput => OfferOutput;
    WEBRTC_CLOSE = "devices::webrtc::close",
        "Internal: a browser that made an offer looks no more.",
        ViewerInput => Ack;
    SOURCE_TEST = "devices::sources::test",
        "For a person in the settings: whether a source answers and takes its token, and what a machine has. Starts and installs nothing.",
        SourceTestInput => SourceTestOutput;
    EXPO_ACCOUNT = "devices::expo::account",
        "For a person in the settings: whose an Expo access token is, and the projects its simulators can run under. Starts nothing.",
        AccountInput => AccountOutput;
    EXPO_COUNT_AGAIN = "devices::expo::count-again",
        "For a person on the Devices page who looked at expo.dev: count again what a day costs, from what is still known, once that can't be told any more. Changes nothing otherwise.",
        SourceInput => Ack;
}

// ── in words ────────────────────────────────────────────────────────────

fn chat_info(owner: Option<Owner>) -> Option<ChatInfo> {
    owner.map(|o| ChatInfo {
        id: o.id,
        name: o.name,
    })
}

pub(crate) fn source_info(
    (source, fine): (Settings, Result<(), String>),
    may_still_cost: bool,
    count_lost: bool,
    reconnecting: bool,
    minutes_a_day: Option<u32>,
) -> SourceInfo {
    SourceInfo {
        minutes_a_day: minutes_a_day.filter(|_| source.costs()),
        id: source.id().to_string(),
        name: source.name().to_string(),
        kind: source.kind().to_string(),
        max_devices: source.limits().at_once,
        max_minutes: source.max_minutes(),
        cents_per_minute: source.cents_per_minute(),
        reconnecting,
        may_still_cost,
        count_lost,
        problem: fine.err(),
    }
}

pub(crate) fn device_info((id, held): (String, Held)) -> DeviceInfo {
    DeviceInfo {
        closing: held.client.closing(&id, &held.lease.id),
        reconnecting: held.client.is_reconnecting(),
        picture: held.client.shows(),
        ends_ms: held.ends_ms(),
        allowed_since_ms: None,
        there: held.client.there(&held.lease.id),
        id,
        source: held.source,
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
        source: coming.source,
        platform: coming.model.platform.as_str().to_string(),
        model: coming.model.name,
        stage: stage.to_string(),
        place,
        why,
        chat: chat_info(coming.owner),
    }
}

pub(crate) fn model_info(
    source: &str,
    model: Model,
    cost: Option<String>,
    allowed: Option<Phone>,
    allow_with: Option<String>,
) -> ModelInfo {
    ModelInfo {
        source: source.to_string(),
        platform: model.platform.as_str().to_string(),
        model: model.name,
        version: model.version,
        id: model.id,
        running: model.running,
        phone: model.phone,
        allowed_since_ms: allowed.as_ref().map(|phone| phone.since_ms),
        stays_allowed: allowed.is_some_and(|phone| phone.stays),
        cost,
        unavailable: model.closed_to_us,
        allow_with,
    }
}
