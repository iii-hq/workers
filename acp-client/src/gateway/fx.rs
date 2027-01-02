//! fx lists one connection at a time. Probe each in the entry's gateway
//! profile. A chat that changes connection keeps its session there.
//! The ordinary fx process keeps its own sign-ins, sessions and settings.

mod profile;
mod settings;

use std::collections::BTreeMap;
use std::path::Path;

use super::{Model, Speaks};
use crate::config::AgentEntry;

pub(crate) const MANUAL: &str =
    "To use a gateway model with fx, set the chat to Manual and fx to ask.";
type Env = BTreeMap<String, String>;

/// A running process may have started before the latest settings change.
pub(crate) async fn check_reuse(entry: &AgentEntry) -> Result<(), String> {
    let env = entry.env.clone();
    tokio::task::spawn_blocking(move || settings::check(&env))
        .await
        .map_err(|_| "fx's settings could not be read.")?
        .inspect_err(|why| tracing::warn!(%why, "fx left the gateway model out"))
}

pub(super) fn provider(speaks: Speaks) -> &'static str {
    settings::name(speaks)
}

pub(super) fn prepare(
    home: &Path,
    env: &Env,
    url: &str,
    models: &[Model],
) -> Result<Vec<Model>, String> {
    let list = settings::build(env, url, models)?;
    profile::write(home, env, &list.text).map_err(|e| e.to_string())?;
    Ok(list.models)
}
