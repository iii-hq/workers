//! The lines of a pull request's diff as a page has them, the same for every
//! service (docs/sops/items-for-pages.md).

use schemars::JsonSchema;
use serde::Serialize;

/// A line of a diff, or several. An added one has `new_line`, a removed one
/// `old_line`, one that is only shown for context both.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct On {
    /// The file, by the name it has now.
    pub path: String,
    /// Its name before, when it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// The line in the file before the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_line: Option<u64>,
    /// The line in the file after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_line: Option<u64>,
    /// The first line, when there are several: `old_line` or `new_line` is
    /// then the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_old_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_new_line: Option<u64>,
    /// True of a thread whose lines are gone: these are then the ones it was
    /// written on, and nothing new can be written there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outdated: Option<bool>,
    /// The newest commit when this was read.
    pub head_sha: String,
    /// Which diff these lines are of, where the commit alone does not say it: a
    /// pull request that goes into another branch has other old lines. Opaque:
    /// it goes back as it came.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
