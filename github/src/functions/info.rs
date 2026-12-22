//! `github::info`: what this worker holds to, for a caller that must know
//! before it lets an agent call the others.

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const INFO_ID: &str = "github::info";
pub const INFO_DESC: &str = "Say which version of the github worker runs and whether it checks the repository of a call. Runs no gh.";

/// Takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct InfoRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct InfoResponse {
    /// The worker's version.
    pub version: String,
    /// True: every function that takes a repository refuses one that names a
    /// host, unless a person listed that host in `allowed_hosts` of the
    /// configuration, so no text in such a call chooses the server. A worker
    /// that has no `github::info` passes any host on to gh. It does not cover
    /// `github::exec` and `github::api`, which reach any host.
    pub repo_boundary: bool,
}

pub(crate) fn register(iii: &IIIClient) {
    iii.register_function(
        INFO_ID,
        RegisterFunction::new(|_: InfoRequest| {
            Ok::<_, Error>(InfoResponse {
                version: env!("CARGO_PKG_VERSION").to_string(),
                repo_boundary: true,
            })
        })
        .description(INFO_DESC),
    );
}
