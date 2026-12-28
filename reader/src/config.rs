//! The two settings.
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONFIG_ID: &str = "reader";
pub const CONFIG_NAME: &str = "Reader";
pub const CONFIG_DESCRIPTION: &str =
    "How large a file the page reader behind web::fetch reads, and how long it keeps a text.";

/// Base64 makes a file a third longer, and one message of the engine holds 64 MiB.
const MOST_DOWNLOAD_BYTES: u64 = 40 * 1024 * 1024;
pub const MOST_KEEP_MINUTES: u64 = 24 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The largest file to read, in bytes. The `max_response_bytes` of the `web` worker counts too: the smaller one
    /// decides.
    #[schemars(range(min = 1, max = 41943040))]
    pub max_download_bytes: u64,
    /// How long a text is kept in memory for its next windows, in minutes.
    #[schemars(range(min = 1, max = 1440))]
    pub keep_minutes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_download_bytes: 20 * 1024 * 1024,
            keep_minutes: 10,
        }
    }
}

impl Settings {
    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("the schema serializes")
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("the settings serialize")
    }

    pub fn parse(value: &Value) -> Result<Self, String> {
        let settings = Self::deserialize(value)
            .map_err(|_| "the reader settings don't match their schema".to_owned())?;
        if !(1..=MOST_DOWNLOAD_BYTES).contains(&settings.max_download_bytes) {
            return Err(format!(
                "max_download_bytes has to be from 1 to {MOST_DOWNLOAD_BYTES}"
            ));
        }
        if !(1..=MOST_KEEP_MINUTES).contains(&settings.keep_minutes) {
            return Err(format!(
                "keep_minutes has to be from 1 to {MOST_KEEP_MINUTES}"
            ));
        }
        Ok(settings)
    }

    pub fn keep(&self) -> Duration {
        Duration::from_secs(self.keep_minutes * 60)
    }
}

/// The settings in use. Each read takes them once, at its start.
#[derive(Default)]
pub struct Live(RwLock<Settings>);

impl Live {
    pub fn get(&self) -> Settings {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set(&self, settings: Settings) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = settings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_left_out_has_its_default() {
        assert_eq!(Settings::parse(&json!({})), Ok(Settings::default()));
        let short = Settings::parse(&json!({ "keep_minutes": 1 })).unwrap();
        assert_eq!(short.keep(), Duration::from_secs(60));
        assert_eq!(
            short.max_download_bytes,
            Settings::default().max_download_bytes
        );
    }

    #[test]
    fn settings_that_do_not_hold_are_refused() {
        for wrong in [
            json!({ "keep_minutes": 0 }),
            json!({ "keep_minutes": 1441 }),
            json!({ "max_download_bytes": 0 }),
            json!({ "max_download_bytes": MOST_DOWNLOAD_BYTES + 1 }),
            json!({ "stealth": true }),
        ] {
            assert!(Settings::parse(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_schema_names_the_two_settings_and_their_limits() {
        let schema = Settings::schema();
        let properties = schema["properties"].as_object().unwrap();
        assert_eq!(properties.len(), 2);
        let most = |name: &str| schema["properties"][name]["maximum"].as_f64();
        assert_eq!(most("max_download_bytes"), Some(MOST_DOWNLOAD_BYTES as f64));
        assert_eq!(most("keep_minutes"), Some(MOST_KEEP_MINUTES as f64));
        assert_eq!(
            Settings::parse(&Settings::default().to_json()),
            Ok(Settings::default())
        );
    }
}
