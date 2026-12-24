//! What a model is given: words and pictures.

use schemars::JsonSchema;
use serde::Serialize;

/// A piece of what a model is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Block {
    /// "text" or "image".
    #[serde(rename = "type")]
    pub kind: BlockKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// base64.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    Image,
}

impl Block {
    pub fn text(text: String) -> Self {
        Self {
            kind: BlockKind::Text,
            text: Some(text),
            mime: None,
            data: None,
        }
    }

    pub fn image(mime: &str, data: String) -> Self {
        Self {
            kind: BlockKind::Image,
            text: None,
            mime: Some(mime.to_string()),
            data: Some(data),
        }
    }
}
