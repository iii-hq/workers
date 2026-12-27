//! The engine's settings for the canvases.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::Book;
use crate::config::Config;
use crate::error::Res;
use crate::worker::Worker;

/// What is missing stays as it is.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsRequest {
    /// Days the screens of old rounds can be seen and brought back: 1 to 3650.
    #[serde(default)]
    pub keep_days: Option<u32>,
    #[serde(default)]
    pub fetch_google_fonts: Option<bool>,
    /// A full path on the engine's machine. "" for none.
    #[serde(default)]
    pub exports_folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SettingsResponse {
    pub keep_days: u32,
    pub fetch_google_fonts: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exports_folder: Option<String>,
    /// Where the canvases are on the engine's machine.
    pub folder: String,
}

async fn settings(worker: Arc<Worker>, ask: SettingsRequest) -> Res<SettingsResponse> {
    let now = worker.settings();
    let new = Config {
        keep_days: ask.keep_days.unwrap_or(now.keep_days),
        fetch_google_fonts: ask.fetch_google_fonts.unwrap_or(now.fetch_google_fonts),
        exports_folder: match ask.exports_folder {
            Some(folder) => Some(folder.trim().to_string()),
            None => now.exports_folder.clone(),
        },
        data_dir: now.data_dir.clone(),
    }
    .checked()?;
    let (old, all) = (now.to_json(), new.to_json());
    let changed: Map<String, Value> = all
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, value)| old[name.as_str()] != **value)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if !changed.is_empty() {
        worker.keeper.save(&changed).await?;
        worker.set(new.clone());
    }
    Ok(SettingsResponse {
        folder: worker.store.folder().display().to_string(),
        keep_days: new.keep_days,
        fetch_google_fonts: new.fetch_google_fonts,
        exports_folder: new.exports_folder,
    })
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::settings",
        "See or change Canvas's settings",
        "The engine's settings for every canvas; with none given it only reads them. A person decides these.",
        settings,
    );
}
