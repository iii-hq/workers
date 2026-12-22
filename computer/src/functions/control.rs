//! `computer::control::take` / `release`: a person's lease on a desktop (see
//! `crate::session::control`). Internal plumbing of the app's live view; both
//! carry the token, so neither can be observed.

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::Emitter;
use crate::session::Session;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TakeInput {
    pub session_id: String,
    /// The token of the lease to renew; omit to take control.
    #[serde(default)]
    pub token: Option<String>,
    /// How long the lease lasts without a renewal, in ms (default 60000,
    /// clamped to 5000-120000).
    #[serde(default)]
    pub lease_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TakeOutput {
    /// Pass it as `control_token` to act, and here to renew.
    pub token: String,
    /// When the lease lapses unless renewed (ms since the epoch).
    pub until_ms: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseInput {
    pub session_id: String,
    pub token: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseOutput {
    pub ok: bool,
    /// False when the token held no live lease: nothing was released.
    pub was_held: bool,
}

pub(crate) async fn take(
    session: &Arc<Session>,
    emitter: &Arc<Emitter>,
    req: TakeInput,
) -> Result<TakeOutput, Error> {
    let grant = session
        .take_control(emitter, req.token.as_deref(), req.lease_ms)
        .await?;
    Ok(TakeOutput {
        token: grant.token,
        until_ms: grant.until_ms,
        width: grant.screen.width,
        height: grant.screen.height,
    })
}
