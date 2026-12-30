//! What a person can set about notices for all their devices, and the phone
//! function whoever runs the engine names. Kept in the harness's chat entry
//! ([`crate::config::ChatEntry`]).

use chrono::{DateTime, Timelike};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::WorkerConfig;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;

/// [`crate::config::ChatEntry::notices`]. Read leniently: a key a later
/// harness adds is ignored.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
pub struct NoticesConfig {
    /// The function that brings a notice to the person's phone, by its id:
    /// called with `{ op, id, revision, kind, session_id, count?, items? }`, it
    /// writes the words itself. The harness calls whatever function is named
    /// here, with a conversation's id: name only one that was made for it.
    /// Unset: there is no phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_function: Option<String>,
    /// What goes to the phone. Read and written by devices through
    /// `harness::chat-settings::get|set`, as `quiet_hours`.
    #[serde(default)]
    pub phone: PhoneChoice,
    /// The hours in which only what needs the person goes to the phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
}

impl NoticesConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What the chat entry holds. Quiet hours nobody can read are none, here
    /// and for the devices that ask, and the log says what is wrong with them:
    /// kept, they would stand in the settings and hold nothing back. Of an entry
    /// read as it was written (`raw`), a `${NAME}` in them is not judged: what
    /// stands there is only known once it is filled in.
    pub(crate) fn from_stored(stored: &Value, raw: bool) -> Result<Self, serde_json::Error> {
        let mut stored = stored.clone();
        let hours = stored
            .as_object_mut()
            .and_then(|notices| notices.remove("quiet_hours"))
            .filter(|hours| !hours.is_null());
        let mut config: Self = serde_json::from_value(stored)?;
        if raw
            && let Some(hours) = &hours
            && hours.to_string().contains("${")
        {
            config.quiet_hours = serde_json::from_value(hours.clone()).ok();
            return Ok(config);
        }
        match hours.as_ref().map(QuietHours::from_stored).transpose() {
            Ok(hours) => config.quiet_hours = hours,
            Err(problem) => {
                tracing::warn!(%problem, "unreadable notices.quiet_hours in the harness chat entry; there are none until they are set again");
            }
        }
        Ok(config)
    }
}

/// What goes to the phone.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PhoneChoice {
    #[default]
    Off,
    /// What waits on the person, a turn that failed, a limit reached.
    NeedsYou,
    /// That, and turns that are done.
    All,
}

const TIME: &str = "a time of day, HH:MM in 24 hours";
const ZONE: &str = "an IANA time zone, like Europe/Lisbon";

/// From one time of day to another, over midnight when `to` is the earlier.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct QuietHours {
    /// `HH:MM`, 24 hours.
    pub from: String,
    /// `HH:MM`, 24 hours; not quiet any more at this minute.
    pub to: String,
    /// The time zone both are in, by its IANA name, e.g. `Europe/Lisbon`.
    pub time_zone: String,
}

impl QuietHours {
    /// `Err` names the field and what belongs there.
    pub(crate) fn from_stored(stored: &Value) -> Result<Self, String> {
        let part = |field: &str, wanted: &str| match stored.get(field).and_then(Value::as_str) {
            Some(text) => Ok(text.to_owned()),
            None => Err(format!("`{field}` has to be {wanted}")),
        };
        let hours = Self {
            from: part("from", TIME)?,
            to: part("to", TIME)?,
            time_zone: part("time_zone", ZONE)?,
        };
        hours.read().map(|_| hours)
    }

    fn read(&self) -> Result<(u32, u32, chrono_tz::Tz), String> {
        let minute = |time: &str| -> Option<u32> {
            let (hours, minutes) = time.split_once(':')?;
            let two_digits =
                |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
            if !two_digits(hours) || !two_digits(minutes) {
                return None;
            }
            let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
            (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
        };
        let time = |field: &str, time: &str| {
            minute(time).ok_or_else(|| format!("`{field}` is {time:?}: it has to be {TIME}"))
        };
        let (from, to) = (time("from", &self.from)?, time("to", &self.to)?);
        let zone = self.time_zone.parse::<chrono_tz::Tz>();
        let zone =
            zone.map_err(|_| format!("`time_zone` is {:?}: it has to be {ZONE}", self.time_zone))?;
        if from == to {
            return Err("`from` and `to` are the same time".into());
        }
        Ok((from, to, zone))
    }

    /// Whether `now` (epoch ms) is in them. Hours nobody can read hold nothing
    /// back.
    pub(crate) fn hold(&self, now: i64) -> bool {
        let Ok((from, to, zone)) = self.read() else {
            return false;
        };
        let Some(utc) = DateTime::from_timestamp_millis(now) else {
            return false;
        };
        let local = utc.with_timezone(&zone);
        let at = local.hour() * 60 + local.minute();
        if from < to {
            (from..to).contains(&at)
        } else {
            at >= from || at < to
        }
    }
}

/// The notices' part of the Chat settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoticesSettings {
    /// What goes to the phone: `off` (the default), `needs-you` or `all`.
    #[serde(default)]
    pub phone: PhoneChoice,
    /// The hours in which only what needs the person goes to the phone.
    #[serde(default)]
    pub quiet_hours: Option<QuietHours>,
    /// A way to a phone is configured and there. False: the choice does
    /// nothing, and a client offers none.
    #[serde(default)]
    pub phone_available: bool,
}

impl NoticesSettings {
    /// `phone_available` is only whether a function is configured; see
    /// [`phone_available`].
    pub(crate) fn of(config: &NoticesConfig) -> Self {
        Self {
            phone: config.phone,
            quiet_hours: config.quiet_hours.clone(),
            phone_available: config.phone_function.is_some(),
        }
    }
}

/// Whether the configured phone function is there, by the catalogue.
pub(crate) fn phone_available(config: &WorkerConfig, catalogue: &FunctionsSnapshot) -> bool {
    config
        .notices
        .phone_function
        .as_deref()
        .is_some_and(|id| !crate::discovery::known_absent(catalogue, id))
}

fn refuse(field: &str, message: &str, value: &Value) -> HarnessError {
    HarnessError::rejected(
        "bad_setting",
        message,
        json!({ "field": field, "value": value }),
    )
}

/// Merge a `notices` patch of `harness::chat-settings::set` into the chat
/// entry: `phone` and `quiet_hours`, `null` resetting either. The phone
/// function is not a device's to choose. Defaults are left out of the entry; a
/// key it does not know stays.
pub(crate) fn merge(chat: &mut Map<String, Value>, patch: &Value) -> Result<(), HarnessError> {
    let changes = patch.as_object().ok_or_else(|| {
        refuse(
            "notices",
            "The notices settings are an object, { phone, quiet_hours }.",
            patch,
        )
    })?;
    let mut notices = chat
        .get("notices")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (field, value) in changes {
        match field.as_str() {
            "phone" => match serde_json::from_value::<Option<PhoneChoice>>(value.clone()) {
                Ok(None | Some(PhoneChoice::Off)) => {
                    notices.remove(field);
                }
                Ok(Some(_)) => {
                    notices.insert(field.clone(), value.clone());
                }
                Err(_) => {
                    return Err(refuse(
                        "notices.phone",
                        "Choose what goes to the phone: off, needs-you or all.",
                        value,
                    ));
                }
            },
            "quiet_hours" if value.is_null() => {
                notices.remove(field);
            }
            "quiet_hours" => {
                let hours = QuietHours::from_stored(value).map_err(|_| {
                    refuse(
                        "notices.quiet_hours",
                        "Quiet hours go from one time (HH:MM) to another, in a time zone \
                         like Europe/Lisbon.",
                        value,
                    )
                })?;
                notices.insert(field.clone(), json!(hours));
            }
            other => {
                return Err(refuse(
                    &format!("notices.{other}"),
                    &format!("Unknown notices setting `{other}`."),
                    value,
                ));
            }
        }
    }
    if notices.is_empty() {
        chat.remove("notices");
    } else {
        chat.insert("notices".into(), Value::Object(notices));
    }
    Ok(())
}
