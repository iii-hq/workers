//! `browser::appearance`: whether a tab's pages are told light or dark.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::appearance::Appearance;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppearanceInput {
    pub session_id: String,
    /// `light`, `dark`, or `system` for what the browser itself says.
    pub appearance: Appearance,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AppearanceOutput {
    pub ok: bool,
    /// What the tab is set to now.
    pub appearance: Appearance,
}
