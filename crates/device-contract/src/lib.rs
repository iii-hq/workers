//! What an app offers of the device it runs on, as functions any chat,
//! schedule or worker can call: ids, wire types and the ability each belongs
//! to; no SDK and no transport. The README says how a device joins an engine.
//!
//! `schemas/` holds the same as JSON, for the apps that aren't written in Rust,
//! and `fixtures/` cases that every app reads the same way.
//!
//! A request may hold fields nobody here knows, and they are left alone: the
//! engine adds `_caller_worker_id` to every call.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use Refusal::{AppNotInFront, DeviceLocked, LinkNotAllowed, NotAvailable, PermissionMissing};

pub const LOCATION_CURRENT: &str = "location::current";
pub const LOCATION_CHANGED: &str = "location::on-changed";
pub const CAMERA_CAPTURE: &str = "camera::capture";
pub const NOTIFICATION_SHOW: &str = "notification::show";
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
    Camera,
    Notifications,
    Apps,
}

impl Ability {
    pub const ALL: [Ability; 5] = [
        Ability::Location,
        Ability::Movement,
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
    /// Whether others may observe its calls. Not where the answer is
    /// something of the person's that they gave to one caller.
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

pub const FUNCTIONS: [FunctionSpec; 5] = [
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
        id: CAMERA_CAPTURE,
        ability: Ability::Camera,
        title: "Take a photo",
        description: "Takes one photo with this device's camera and returns it. The device shows that its camera is in use.",
        private: false,
        observable: false,
        refusals: &[PermissionMissing, DeviceLocked, AppNotInFront, NotAvailable],
        request: schema::<CaptureRequest>,
        response: schema::<Photo>,
    },
    FunctionSpec {
        id: NOTIFICATION_SHOW,
        ability: Ability::Notifications,
        title: "Show a notification",
        description: "Shows a notification on this device. It says that the notification was handed to the system, not that anybody read it.",
        private: false,
        observable: true,
        refusals: &[],
        request: schema::<NotificationRequest>,
        response: schema::<Shown>,
    },
    FunctionSpec {
        id: APPS_OPEN,
        ability: Ability::Apps,
        title: "Open an app or a link",
        description: "Opens an app or a web link on this device, in front of whatever is shown there. It opens nothing else and does nothing in it.",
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
pub struct LocationRequest {
    /// Take a measurement no older than this, in milliseconds. Left out, the
    /// device measures now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Location {
    /// Degrees north, WGS 84.
    #[schemars(range(min = -90.0, max = 90.0))]
    pub latitude: f64,
    /// Degrees east, WGS 84.
    #[schemars(range(min = -180.0, max = 180.0))]
    pub longitude: f64,
    /// The device is within so many meters of this point, as far as it knows.
    pub accuracy_m: f64,
    /// When it was measured, in Unix milliseconds.
    pub measured_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Camera {
    /// The one that looks away from the person, or the only one there is.
    #[default]
    Back,
    Front,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureRequest {
    #[serde(default)]
    pub camera: Camera,
}

/// As `computer::screenshot` answers, so that an agent sees the picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Photo {
    /// One block: the photo.
    #[schemars(length(min = 1, max = 1))]
    pub content: Vec<PhotoBlock>,
    pub details: PhotoDetails,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhotoBlock {
    Image {
        /// Always `image/jpeg`.
        mime: String,
        /// The JPEG in base64, upright, and without where it was taken. At
        /// most 200000 characters.
        #[schemars(length(max = 200_000))]
        data: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PhotoDetails {
    /// In pixels, as sent.
    pub width: u32,
    pub height: u32,
    /// When it was taken, in Unix milliseconds.
    pub taken_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NotificationRequest {
    #[schemars(length(min = 1, max = 100))]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 1000))]
    pub body: Option<String>,
    /// Opened when the person taps the notification: an `https` address, or
    /// one of the app's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shown {
    /// False when the person has notifications of the app off.
    pub shown: bool,
}

/// One of the two.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpenRequest {
    /// The app's own id on this system: a package on Android, a bundle id on
    /// a Mac. An iPhone or iPad opens no app by its id and answers
    /// `NOT_AVAILABLE`: use a web link the app answers to.
    App(String),
    /// An `http` or `https` link, opened as if the person had tapped it. Any
    /// other is refused with `LINK_NOT_ALLOWED`: a link of an app's own can
    /// make it send, buy or delete without another tap.
    Url(String),
}

impl<'de> Deserialize<'de> for OpenRequest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            app: Option<String>,
            url: Option<String>,
        }
        let Fields { app, url } = Fields::deserialize(deserializer)?;
        match (app, url) {
            (Some(app), None) => Ok(Self::App(app)),
            (None, Some(url)) => Ok(Self::Url(url)),
            _ => Err(serde::de::Error::custom("give `app` or `url`, one of them")),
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

/// `http://` or `https://`, a host, and nothing a system could read differently.
fn is_web_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    let host = rest.starts_with(|c: char| c.is_alphanumeric() || c == '[');
    web && host && !url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\')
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
    /// This device or its system has no such thing: a computer without a
    /// camera.
    NotAvailable,
}
