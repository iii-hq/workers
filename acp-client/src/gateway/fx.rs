//! fx lists one connection at a time. Probe each in the entry's gateway
//! profile. A chat that changes connection keeps its session there.
//! The ordinary fx process keeps its own sign-ins, sessions and settings.

mod profile;
mod settings;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Handed, Model, Offer, PROVIDER, Speaks, WORD};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::options::OptionValue;
use crate::probe::{ProbeTimings, probe};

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

pub(crate) fn picked(model: &str) -> Option<&str> {
    model.strip_prefix(PROVIDER)?.strip_prefix('/')
}

pub(crate) fn selected(cache: &AgentCache, provider: &str, id: &str) -> bool {
    let now = cache.listed("provider").and_then(|(_, current)| current);
    now == Some(OptionValue::Text(provider.into()))
        && cache.model().and_then(|m| m.current).as_deref() == Some(id)
}

#[derive(Clone, Copy)]
enum Pick<'a> {
    Connection(Speaks),
    Model(&'a str),
}

impl Offer {
    /// All chats of this entry share the file. The starting pair and word
    /// come from each process's own environment.
    async fn start_fx(
        self: &Arc<Self>,
        env: &mut Env,
        home: PathBuf,
        pick: Pick<'_>,
    ) -> Result<Option<(Handed, Vec<Model>)>, String> {
        let path = home
            .to_str()
            .ok_or("fx's folder has no UTF-8 name.")?
            .to_string();
        let offer = self.clone();
        let own = env.clone();
        let models = tokio::task::spawn_blocking(move || {
            let list = settings::build(&own, offer.relay.url(), &offer.models)?;
            profile::write(&home, &own, &list.text).map_err(|e| e.to_string())?;
            Ok::<_, String>(list.models)
        })
        .await
        .map_err(|_| "fx's settings could not be prepared.")??;
        let Some(model) = models.iter().find(|m| match pick {
            Pick::Connection(speaks) => m.speaks == speaks,
            Pick::Model(id) => m.id == id,
        }) else {
            return Ok(None);
        };
        let pass = self.relay.pass()?;
        env.insert("FX_PERMISSION_MODE".into(), "ask".into());
        env.insert("FX_HOME".into(), path);
        env.insert("FX_PROVIDER".into(), settings::name(model.speaks).into());
        env.insert("FX_MODEL".into(), model.id.clone());
        env.insert(WORD.into(), pass.word.clone());
        let mut handed = super::handed(pass, None, &[]);
        handed.fx_providers = models
            .iter()
            .map(|m| (m.id.clone(), settings::name(m.speaks)))
            .collect();
        Ok(Some((handed, models)))
    }

    pub(crate) async fn to_fx(
        self: &Arc<Self>,
        env: &mut Env,
        home: PathBuf,
        id: &str,
    ) -> Result<Handed, String> {
        self.start_fx(env, home, Pick::Model(id))
            .await
            .inspect_err(|why| tracing::warn!(%why, "fx left the gateway model out"))?
            .map(|(handed, _)| handed)
            .ok_or_else(|| "The gateway no longer offers this model to fx.".into())
    }

    pub(crate) async fn probe_fx(
        self: &Arc<Self>,
        entry: &AgentEntry,
        home: PathBuf,
        path: Option<&str>,
        timings: &ProbeTimings,
    ) -> Vec<Model> {
        let mut listed = Vec::new();
        for speaks in [Speaks::Chat, Speaks::Responses, Speaks::Messages] {
            if !self.models.iter().any(|m| m.speaks == speaks) {
                continue;
            }
            let mut env = entry.env.clone();
            let (_handed, models) = match self
                .start_fx(&mut env, home.clone(), Pick::Connection(speaks))
                .await
            {
                Ok(Some(given)) => given,
                Ok(None) => continue,
                Err(why) => {
                    tracing::warn!(%why, "fx starts without the gateway's models");
                    return Vec::new();
                }
            };
            let cache = probe(entry, &env, Default::default(), None, &[], path, timings).await;
            if cache.status != ProbeStatus::Ready
                || !selected(&cache, &env["FX_PROVIDER"], &env["FX_MODEL"])
            {
                tracing::warn!(?speaks, "fx did not take the gateway connection");
                continue;
            }
            let took = cache.model().map(|m| m.values).unwrap_or_default();
            let mut omitted = 0;
            for model in models.into_iter().filter(|m| m.speaks == speaks) {
                if took.iter().any(|(id, _)| id == &model.id) {
                    listed.push(model);
                } else {
                    omitted += 1;
                }
            }
            if omitted > 0 {
                tracing::warn!(omitted, ?speaks, "fx did not list all the gateway's models");
            }
        }
        listed
    }
}

/// The connection is fixed by the model id. Don't offer another provider's
/// settings or the effort of the model in the person's ordinary session.
pub(crate) fn append(list: &mut Value, entry: &AgentEntry, models: &[Model]) {
    let Some(rows) = list["models"].as_array_mut() else {
        return;
    };
    for model in models {
        let id = format!("{PROVIDER}/{}", model.id);
        if rows.iter().any(|row| row["id"] == id) {
            continue;
        }
        let efforts: Vec<_> = model
            .efforts
            .iter()
            .map(|e| json!({"effort":e,"description":e}))
            .collect();
        let mut descriptors = Vec::new();
        if !efforts.is_empty() {
            let choices: Vec<_> = model
                .efforts
                .iter()
                .map(|e| json!({"id":e,"label":e}))
                .collect();
            descriptors.push(json!({
                "id": "effort", "label": "Reasoning Effort", "type": "select",
                "role": "reasoning", "options": choices,
            }));
        }
        rows.push(json!({
            "provider": entry.harness_id(), "id": id,
            "display_name": format!("Gateway · {} (Manual only)", model.name),
            "context_window": model.window, "supports_vision": model.sees,
            "supports_thinking": !efforts.is_empty(),
            "supports_thinking_off": model.efforts.iter().any(|e| e == "none"),
            "reasoning_efforts": efforts, "option_descriptors": descriptors,
        }));
    }
}
