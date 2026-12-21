//! Wire types for the three managed operations. Operational refusals are
//! data so a caller never needs to parse a diagnostic.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Code {
    ManualConflict,
    FingerprintMismatch,
    NotOwner,
    InvalidEntry,
    Unavailable,
}

#[derive(Deserialize, JsonSchema)]
pub struct Put {
    pub server: String,
    pub entry: Value,
    pub fingerprint: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct Remove {
    pub server: String,
    pub fingerprint: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Saved {
    pub server: String,
    pub fingerprint: String,
    pub created: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Removed {
    pub removed: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Row {
    pub server: String,
    pub fingerprint: String,
    pub conflict: bool,
    pub stale: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Template {
    pub prefix: String,
    pub entry: Value,
}

#[derive(Serialize, JsonSchema)]
pub struct List {
    pub templates: Vec<Template>,
    pub servers: Vec<Row>,
}

#[derive(Serialize, JsonSchema)]
pub struct Failure {
    pub code: Code,
}

#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Reply<T> {
    Success(T),
    Failed { error: Failure },
}

impl<T> From<Result<T, Code>> for Reply<T> {
    fn from(value: Result<T, Code>) -> Self {
        match value {
            Ok(value) => Self::Success(value),
            Err(code) => Self::Failed {
                error: Failure { code },
            },
        }
    }
}
