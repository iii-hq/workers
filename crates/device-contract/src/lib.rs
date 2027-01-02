//! What an app offers of the device it runs on, as functions any chat,
//! schedule or worker can call: ids, wire types and the ability each belongs
//! to; no SDK and no transport. The README says how a device joins an engine.
//!
//! `schemas/` holds the same as JSON, for the apps that aren't written in Rust,
//! and `fixtures/` cases that every app reads the same way.
//!
//! A request may hold fields nobody here knows, and they are left alone: the
//! engine adds `_caller_worker_id` to the calls workers make.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::{Value, json};

mod camera;
mod upload;

pub use camera::*;
pub use upload::*;

use Refusal::{
    AppNotInFront, DeviceLocked, LinkNotAllowed, NobodyThere, NotAllowedYet, NotAvailable,
    PermissionMissing, TooMany, UploadNotAllowed, WaitsForPerson,
};

pub const LOCATION_CURRENT: &str = "location::current";
pub const LOCATION_CHANGED: &str = "location::on-changed";
pub const PRESENCE_CURRENT: &str = "presence::current";
pub const PRESENCE_CHANGED: &str = "presence::on-changed";
pub const CAMERA_LIST: &str = "camera::list";
pub const CAMERA_CAPTURE: &str = "camera::capture";
pub const NOTIFICATION_SHOW: &str = "notification::show";
pub const NOTIFICATION_WITHDRAW: &str = "notification::withdraw";
pub const APPS_OPEN: &str = "apps::open";

/// The most a photo's base64 takes, in characters. The harness gives an agent
/// results of up to 256 KiB: the app lowers the quality, then the size, until
/// the photo fits.
pub const MAX_PHOTO_BASE64: usize = 200_000;

/// What a person switches on for a device, one by one. The functions of an
/// ability that is off are not registered, so they are not there to be called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ability {
    /// Where the device is when somebody asks.
    Location,
    /// Being told each time it moves, which is more than answering once.
    Movement,
    Presence,
    Camera,
    Notifications,
    Apps,
}

impl Ability {
    pub const ALL: [Ability; 6] = [
        Ability::Location,
        Ability::Movement,
        Ability::Presence,
        Ability::Camera,
        Ability::Notifications,
        Ability::Apps,
    ];
}

/// How one function is registered.
pub struct FunctionSpec {
    pub id: &'static str,
    pub ability: Ability,
    /// What a person calls it (`metadata.title`).
    pub title: &'static str,
    pub description: &'static str,
    /// An event: only the app calls it, and others observe it.
    pub private: bool,
    /// Whether others may observe its calls. Not where the answer or the words
    /// are something of the person's, for one reader.
    pub observable: bool,
    /// The codes its error can have.
    pub refusals: &'static [Refusal],
    pub request: fn() -> Value,
    pub response: fn() -> Value,
}

fn schema<T: JsonSchema>() -> Value {
    // As iii-sdk writes the schemas of a registration.
    let root = schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>();
    serde_json::to_value(root).unwrap_or(Value::Null)
}

pub const FUNCTIONS: [FunctionSpec; 9] = [
    FunctionSpec {
        id: LOCATION_CURRENT,
        ability: Ability::Location,
        title: "Get the location",
        description: "Where this device is now, with how exact that is and when it was measured.",
        private: false,
        observable: false,
        refusals: &[PermissionMissing, AppNotInFront, NotAvailable],
        request: schema::<LocationRequest>,
        response: schema::<Location>,
    },
    FunctionSpec {
        id: LOCATION_CHANGED,
        ability: Ability::Movement,
        title: "The device moved",
        description: "Called by the app when this device has moved noticeably. Observe it; only the app calls it.",
        private: true,
        observable: true,
        refusals: &[],
        request: schema::<Location>,
        response: schema::<Location>,
    },
    FunctionSpec {
        id: PRESENCE_CURRENT,
        ability: Ability::Presence,
        title: "Is somebody here?",
        description: "Whether somebody is at this device and since when.",
        private: false,
        observable: false,
        refusals: &[PermissionMissing, NotAvailable],
        request: schema::<NoArguments>,
        response: schema::<Presence>,
    },
    FunctionSpec {
        id: PRESENCE_CHANGED,
        ability: Ability::Presence,
        title: "Presence changed",
        description: "Called once by the app at each change of presence. Only the app calls it.",
        private: true,
        observable: true,
        refusals: &[],
        request: schema::<Presence>,
        response: schema::<Presence>,
    },
    FunctionSpec {
        id: CAMERA_LIST,
        ability: Ability::Camera,
        title: "List the cameras",
        description: "The cameras in the order set on this device, including those disconnected.",
        private: false,
        observable: false,
        refusals: &[PermissionMissing, AppNotInFront, NotAvailable],
        request: schema::<NoArguments>,
        response: schema::<Cameras>,
    },
    FunctionSpec {
        id: CAMERA_CAPTURE,
        ability: Ability::Camera,
        title: "Take a photo",
        description: "Tries the cameras in order and returns one picture or uploads its original. The device shows that its camera is in use.",
        private: false,
        observable: false,
        refusals: &[
            PermissionMissing,
            DeviceLocked,
            AppNotInFront,
            NotAvailable,
            NobodyThere,
            UploadNotAllowed,
            NotAllowedYet,
            WaitsForPerson,
        ],
        request: schema::<CaptureRequest>,
        response: schema::<Capture>,
    },
    FunctionSpec {
        id: NOTIFICATION_SHOW,
        ability: Ability::Notifications,
        title: "Show a notification",
        description: "Shows a notification on this device. It says that the system took it, not that anybody saw it. Call it again with the same id and revision when the answer was lost: it never rings twice.",
        private: false,
        observable: false,
        refusals: &[TooMany],
        request: schema::<NotificationRequest>,
        response: schema::<Shown>,
    },
    FunctionSpec {
        id: NOTIFICATION_WITHDRAW,
        ability: Ability::Notifications,
        title: "Take a notification back",
        description: "Takes a notification off this device, by the id it was shown with.",
        private: false,
        observable: true,
        refusals: &[],
        request: schema::<WithdrawRequest>,
        response: schema::<Withdrawn>,
    },
    FunctionSpec {
        id: APPS_OPEN,
        ability: Ability::Apps,
        title: "Open an app or a link",
        description: "Opens an app or a web link on this device, in front of whatever is shown there. What it opens may act by itself, as when the person opens it.",
        private: false,
        observable: true,
        refusals: &[DeviceLocked, AppNotInFront, LinkNotAllowed, NotAvailable],
        request: schema::<OpenRequest>,
        response: schema::<Opened>,
    },
];

/// The exact ids a device with these abilities registers. Whoever lets devices
/// in admits this list for a device's token, by id and never by pattern,
/// beside the targets of the app's own observers.
pub fn registers(abilities: &[Ability]) -> Vec<&'static str> {
    FUNCTIONS
        .iter()
        .filter(|function| abilities.contains(&function.ability))
        .map(|function| function.id)
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoArguments {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Presence {
    /// A person gave input in the last five minutes, the screen is unlocked
    /// and a display is on. A closed lid alone says nothing.
    pub here: bool,
    /// When `here` last changed, in Unix milliseconds.
    pub since_ms: i64,
    /// False when the device can't tell a person's input from an agent's.
    pub verified: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LocationRequest {
    /// Take a measurement no older than this, in milliseconds. Left out, the
    /// device measures now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Location {
    /// Degrees north, WGS 84.
    #[serde(deserialize_with = "latitude")]
    #[schemars(range(min = -90.0, max = 90.0))]
    pub latitude: f64,
    /// Degrees east, WGS 84.
    #[serde(deserialize_with = "longitude")]
    #[schemars(range(min = -180.0, max = 180.0))]
    pub longitude: f64,
    /// The device is within so many meters of this point, as far as it knows.
    #[serde(deserialize_with = "accuracy")]
    #[schemars(range(min = 0.0))]
    pub accuracy_m: f64,
    /// When it was measured, in Unix milliseconds.
    pub measured_at_ms: i64,
}

fn between<E: Error>(name: &str, number: f64, min: f64, max: f64) -> Result<f64, E> {
    if (min..=max).contains(&number) {
        Ok(number)
    } else {
        Err(E::custom(format!("`{name}` is out of its range")))
    }
}

fn latitude<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    between("latitude", f64::deserialize(deserializer)?, -90.0, 90.0)
}

fn longitude<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    between("longitude", f64::deserialize(deserializer)?, -180.0, 180.0)
}

fn accuracy<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    between("accuracy_m", f64::deserialize(deserializer)?, 0.0, f64::MAX)
}

/// The most a whole number is in JSON for every language: 2^53 - 1.
pub const MAX_REVISION: u64 = 9_007_199_254_740_991;

/// Words for the person, and which of them replace which. No link, no picture
/// and no sound: a tap opens iii.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NotificationRequest {
    /// The caller's name for this notification, the same each time it calls
    /// about it: a repeat never rings twice. One that nobody else would hit,
    /// such as a random one: any caller can replace or withdraw by it.
    #[serde(deserialize_with = "id")]
    #[schemars(length(min = 1, max = 128))]
    pub id: String,
    /// Rises when the words change. A higher one replaces what this `id`
    /// shows; the same or a lower one shows and rings nothing.
    #[serde(default, deserialize_with = "revision")]
    #[schemars(range(min = 0, max = 9_007_199_254_740_991.0))]
    pub revision: u64,
    #[serde(deserialize_with = "title")]
    #[schemars(length(min = 1, max = 100))]
    pub title: String,
    #[serde(
        default,
        deserialize_with = "body",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(length(max = 1000))]
    pub body: Option<String>,
    /// Show it without a sound, as when only the words changed.
    #[serde(default)]
    pub silent: bool,
    /// The chat it is about. A tap opens it in iii, and iii alone when the app
    /// can't find it.
    #[serde(
        default,
        deserialize_with = "session_id",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(length(min = 1, max = 128))]
    pub session_id: Option<String>,
}

/// `text` when it has so many characters.
fn sized<E: Error>(name: &str, text: String, min: usize, max: usize) -> Result<String, E> {
    if (min..=max).contains(&text.chars().count()) {
        Ok(text)
    } else {
        Err(E::custom(format!("`{name}` has {min} to {max} characters")))
    }
}

fn id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    sized("id", String::deserialize(deserializer)?, 1, 128)
}

fn title<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    sized("title", String::deserialize(deserializer)?, 1, 100)
}

fn body<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let body = Option::<String>::deserialize(deserializer)?;
    body.map(|body| sized("body", body, 0, 1000)).transpose()
}

fn session_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let chat = Option::<String>::deserialize(deserializer)?;
    chat.map(|chat| sized("session_id", chat, 1, 128))
        .transpose()
}

fn within<E: Error>(revision: u64) -> Result<u64, E> {
    if revision <= MAX_REVISION {
        Ok(revision)
    } else {
        Err(E::custom("`revision` is at most 2^53 - 1"))
    }
}

fn revision<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    within(u64::deserialize(deserializer)?)
}

fn last_revision<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    Option::<u64>::deserialize(deserializer)?
        .map(within)
        .transpose()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shown {
    /// The system took these words or newer ones of this `id`, now or at an
    /// earlier call. It doesn't say that anybody saw them. False when the
    /// person has notifications of the app off.
    pub shown: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WithdrawRequest {
    /// As in `notification::show`.
    #[serde(deserialize_with = "id")]
    #[schemars(length(min = 1, max = 128))]
    pub id: String,
    /// It is over up to this revision, also when the app hasn't seen it yet: a
    /// `show` that comes later rings only with a higher one. Left out, no
    /// revision of this `id` rings any more.
    #[serde(
        default,
        deserialize_with = "last_revision",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0, max = 9_007_199_254_740_991.0))]
    pub revision: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Withdrawn {
    /// False when there was nothing to take off: it hadn't come yet, or the
    /// person had put it away. That is no error, and it counts all the same.
    pub withdrawn: bool,
}

/// One of the two.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenRequest {
    /// The app's own id on this system: a package on Android, a bundle id on
    /// a Mac.
    App(String),
    /// A web link ([`is_web_link`]).
    Url(String),
}

/// By hand: the derived one refuses every field but the one it names, and with
/// it what the engine adds.
impl JsonSchema for OpenRequest {
    fn schema_name() -> String {
        "OpenRequest".into()
    }

    fn json_schema(_: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        let schema = json!({
            "description": "One of the two.",
            "type": "object",
            "properties": {
                "app": {
                    "description": "The app's own id on this system: a package on Android, a bundle id on a Mac. An iPhone or iPad opens no app by its id and answers `NOT_AVAILABLE`: use a web link the app answers to.",
                    "type": "string",
                    "pattern": APP_ID,
                },
                "url": {
                    "description": "An `http` or `https` link, opened as if the person had tapped it. Any other is refused with `LINK_NOT_ALLOWED`: a link of an app's own can make it send, buy or delete without another tap.",
                    "type": "string",
                },
            },
            "oneOf": [{ "required": ["app"] }, { "required": ["url"] }],
        });
        serde_json::from_value(schema).unwrap_or(schemars::schema::Schema::Bool(true))
    }
}

/// What an app's id is made of, as a pattern.
const APP_ID: &str = "^[A-Za-z0-9._-]{1,255}$";

fn is_app_id(app: &str) -> bool {
    (1..=255).contains(&app.len())
        && app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A text that is there: `null` isn't one.
fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

impl<'de> Deserialize<'de> for OpenRequest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            #[serde(default, deserialize_with = "text")]
            app: Option<String>,
            #[serde(default, deserialize_with = "text")]
            url: Option<String>,
        }
        let Fields { app, url } = Fields::deserialize(deserializer)?;
        match (app, url) {
            (Some(app), None) if is_app_id(&app) => Ok(Self::App(app)),
            (Some(_), None) => Err(D::Error::custom("`app` is not the id of an app")),
            (None, Some(url)) => Ok(Self::Url(url)),
            _ => Err(D::Error::custom("give `app` or `url`, one of them")),
        }
    }
}

impl OpenRequest {
    /// Why this is not opened on any device.
    pub fn refusal(&self) -> Option<Refusal> {
        match self {
            Self::Url(url) if !is_web_link(url) => Some(LinkNotAllowed),
            _ => None,
        }
    }
}

/// `http://` or `https://`, then a host with or without a port. No name or
/// password before the host, which would hide the real one, and nowhere a
/// space, a backslash, or a character nobody sees.
pub fn is_web_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    web && is_host(&rest[..end]) && !url.contains(|c: char| c == '\\' || is_unseen(c))
}

fn is_host(host: &str) -> bool {
    let is_port =
        |port: &str| (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit());
    if let Some(v6) = host.strip_prefix('[') {
        let Some((address, port)) = v6.split_once(']') else {
            return false;
        };
        return address.parse::<std::net::Ipv6Addr>().is_ok()
            && (port.is_empty() || port.strip_prefix(':').is_some_and(is_port));
    }
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let plain =
        |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
    !name.is_empty()
        && !name.starts_with(['.', '-'])
        && name.chars().all(plain)
        && port.is_none_or(is_port)
}

/// Spaces, control characters, and those that show nothing or turn the
/// direction of what follows.
fn is_unseen(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Opened {
    /// False when nothing on the device opens it.
    pub opened: bool,
}

/// Why a device didn't do it, as the error's `code`. The message says it in
/// words, with what the person can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Refusal {
    /// The system asks the person first, and they haven't said yes.
    PermissionMissing,
    /// It can't be done while the device is locked. Nobody unlocks it from
    /// here.
    DeviceLocked,
    /// The system allows it only while the person has the app in front of
    /// them.
    AppNotInFront,
    /// The link isn't a web link. Whoever asked can give one, and the person
    /// can open the other themselves.
    LinkNotAllowed,
    /// The app rang as often as it does in a minute. The same call may ring
    /// later.
    TooMany,
    /// No picture fit and at least one check found nobody.
    NobodyThere,
    /// The person hasn't allowed uploads to this origin.
    UploadNotAllowed,
    /// Give `retry_after_ms` for a timed limit. Without it a person must
    /// allow the photo on the device first. See [`CaptureDelay`].
    NotAllowedYet,
    /// The device took a picture but sent nothing. Don't ask again.
    WaitsForPerson,
    /// The device couldn't do it. A PUT whose answer was lost may have
    /// succeeded. Check the key with `storage::headObject` before asking again.
    NotAvailable,
}
