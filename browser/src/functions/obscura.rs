//! `browser::obscura::install`: put the pinned Obscura release in the
//! worker's cache. The install itself lives in [`crate::obscura`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ObscuraInstallInput {
    /// Download again even when the pinned version is already installed.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ObscuraInstallStatus {
    /// Downloaded, checked against its pinned digest, and unpacked now.
    Installed,
    /// Nothing to do: the pinned version was already in the cache.
    AlreadyInstalled,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ObscuraInstallOutput {
    pub status: ObscuraInstallStatus,
    /// The installed binary.
    pub path: String,
    /// Its `--version` line, e.g. `obscura 0.2.8`.
    pub version: String,
}
