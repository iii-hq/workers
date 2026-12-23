//! The engine's settings for this worker, kept by `configuration`.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Res, bad};

/// What a note from somebody else does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OtherNotes {
    /// It waits for a yes from the person of this engine.
    #[default]
    Ask,
    /// It goes to the agent at once.
    Send,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Whether notes from other people reach the agent at once, or wait for you.
    #[schemars(title = "Notes from other people")]
    pub other_notes: OtherNotes,
    /// How many days the screens of old rounds can be seen and brought back. The last 20 rounds always can.
    #[schemars(title = "Keep old rounds for (days)", range(min = 1, max = 3650))]
    pub keep_days: u32,
    /// Fetch the Google fonts a screen asks for, once, and keep them with the canvas.
    #[schemars(title = "Fetch Google Fonts")]
    pub fetch_google_fonts: bool,
    /// Where canvas::export writes when it isn't told where. A full path on the engine's machine.
    #[schemars(title = "Folder for exports")]
    pub exports_folder: Option<String>,
    /// Where the canvases are kept. Read when the worker starts.
    #[schemars(title = "Folder of the canvases")]
    pub data_dir: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            other_notes: OtherNotes::Ask,
            keep_days: 90,
            fetch_google_fonts: true,
            exports_folder: None,
            data_dir: iii_worker_paths::default_path("data/canvas"),
        }
    }
}

impl Config {
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let config: Self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        config.checked().map_err(|refusal| refusal.message)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("settings are plain JSON")
    }

    pub fn json_schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("a schema is plain JSON")
    }

    pub fn folder(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }

    pub fn checked(mut self) -> Res<Self> {
        if !(1..=3_650).contains(&self.keep_days) {
            return Err(bad("old rounds are kept from 1 to 3650 days"));
        }
        if self.data_dir.trim().is_empty() {
            return Err(bad("the canvases need a folder"));
        }
        self.exports_folder = self
            .exports_folder
            .filter(|folder| !folder.trim().is_empty());
        if let Some(folder) = &self.exports_folder
            && !folder.starts_with("~/")
            && !std::path::Path::new(folder).is_absolute()
        {
            return Err(bad(
                "the folder for exports is a full path, such as /home/ana/screens",
            ));
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_isnt_a_setting_is_refused() {
        assert_eq!(Config::from_json(&json!({})).unwrap(), Config::default());
        let same = Config::from_json(&Config::default().to_json());
        assert_eq!(same.unwrap(), Config::default());
        for no in [
            json!({ "keep_days": 0 }),
            json!({ "keep_days": -1 }),
            json!({ "exports_folder": "screens" }),
            json!({ "data_dir": " " }),
            json!({ "other_notes": "maybe" }),
            json!({ "color": "red" }),
        ] {
            assert!(Config::from_json(&no).is_err(), "{no}");
        }
    }

    #[test]
    fn the_form_has_a_name_for_each_setting() {
        let schema = Config::json_schema();
        for (name, setting) in schema["properties"].as_object().unwrap() {
            assert!(setting["title"].is_string(), "{name}");
            assert!(setting["description"].is_string(), "{name}");
        }
    }
}
