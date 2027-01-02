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

pub(super) static PROFILE: super::profile::Kind = super::profile::Kind {
    name: "fx",
    matches: crate::habits::Habits::fx_acp,
    root: |options| options.fx_profiles.clone(),
    prepare,
    launch,
    provider: Some(provider),
    temporary_probe: false,
    check_efforts: false,
    mode_env: None,
    suffix: " (Manual only)",
};

fn launch(env: &mut Env, path: String, model: &Model, _: &str) {
    env.insert("FX_PERMISSION_MODE".into(), "ask".into());
    env.insert("FX_HOME".into(), path);
    env.insert("FX_PROVIDER".into(), provider(model.speaks).into());
    env.insert("FX_MODEL".into(), model.id.clone());
}

fn provider(speaks: Speaks) -> &'static str {
    settings::name(speaks)
}

fn prepare(
    home: &Path,
    env: &Env,
    url: &str,
    models: &[Model],
) -> Result<Vec<Model>, String> {
    let list = settings::build(env, url, models)?;
    profile::write(home, env, &list.text).map_err(|e| e.to_string())?;
    Ok(list.models)
}
