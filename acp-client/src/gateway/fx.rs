//! fx lists one connection at a time. Probe each gateway connection in a
//! temporary profile, and use one only for a turn that picked its model.
//! The ordinary fx process keeps its own sign-ins, sessions and settings.

mod settings;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Handed, Model, Offer, PROVIDER, Speaks, WORD};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::options::OptionValue;
use crate::probe::{ProbeTimings, probe, temp_folder};

type Env = BTreeMap<String, String>;

pub(crate) fn picked(model: &str) -> Option<&str> {
    model.strip_prefix(PROVIDER)?.strip_prefix('/')
}

pub(crate) fn selected(cache: &AgentCache, id: &str) -> bool {
    let provider = cache.listed("provider").and_then(|(_, current)| current);
    provider == Some(OptionValue::Text(PROVIDER.into()))
        && cache.model().and_then(|m| m.current).as_deref() == Some(id)
}

impl Offer {
    /// The profile names the variable. Only the process gets its value.
    async fn start_fx(
        self: &Arc<Self>,
        env: &mut Env,
        speaks: Speaks,
        id: Option<&str>,
    ) -> Result<Option<(Handed, Vec<Model>)>, String> {
        let offer = self.clone();
        let own = env.clone();
        let Some((folder, models)) = tokio::task::spawn_blocking(move || {
            let list = settings::connection(&own, offer.relay.url(), &offer.models, speaks)?;
            let Some(list) = list else {
                return Ok::<_, String>(None);
            };
            let folder = temp_folder().map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| e.to_string())?;
            }
            std::fs::write(folder.path().join("settings.json"), list.text)
                .map_err(|e| e.to_string())?;
            Ok(Some((folder, list.models)))
        })
        .await
        .map_err(|_| "fx's settings could not be prepared.")??
        else {
            return Ok(None);
        };
        let model = match id {
            Some(id) => models.iter().find(|m| m.id == id),
            None => models.first(),
        }
        .ok_or("The model no longer fits in fx's settings.")?;
        let path = folder
            .path()
            .to_str()
            .ok_or("fx's folder has no UTF-8 name.")?;
        let pass = self.relay.pass()?;
        env.insert("FX_HOME".into(), path.into());
        env.insert("FX_PROVIDER".into(), PROVIDER.into());
        env.insert("FX_MODEL".into(), model.id.clone());
        env.insert(WORD.into(), pass.word.clone());
        Ok(Some((super::handed(pass, Some(folder), &models), models)))
    }

    pub(crate) async fn to_fx(self: &Arc<Self>, env: &mut Env, id: &str) -> Result<Handed, String> {
        let missing = "The gateway no longer offers this model to fx.";
        let model = self.models.iter().find(|m| m.id == id).ok_or(missing)?;
        self.start_fx(env, model.speaks, Some(id))
            .await?
            .map(|(handed, _)| handed)
            .ok_or_else(|| missing.into())
    }

    pub(crate) async fn probe_fx(
        self: &Arc<Self>,
        entry: &AgentEntry,
        path: Option<&str>,
        timings: &ProbeTimings,
    ) -> Vec<Model> {
        let mut listed = Vec::new();
        for speaks in [Speaks::Chat, Speaks::Responses, Speaks::Messages] {
            if !self.models.iter().any(|m| m.speaks == speaks) {
                continue;
            }
            let mut env = entry.env.clone();
            let (_handed, models) = match self.start_fx(&mut env, speaks, None).await {
                Ok(Some(given)) => given,
                Ok(None) => continue,
                Err(why) => {
                    tracing::warn!(%why, "fx starts without the gateway's models");
                    break;
                }
            };
            let cache = probe(entry, &env, Default::default(), None, &[], path, timings).await;
            if cache.status != ProbeStatus::Ready || !selected(&cache, &env["FX_MODEL"]) {
                tracing::warn!(?speaks, "fx did not take the gateway connection");
                continue;
            }
            let took = cache.model().map(|m| m.values).unwrap_or_default();
            let offered = models.len();
            let before = listed.len();
            listed.extend(
                models
                    .into_iter()
                    .filter(|m| took.iter().any(|(id, _)| id == &m.id)),
            );
            let omitted = offered - (listed.len() - before);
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
            "display_name": format!("Gateway · {}", model.name),
            "context_window": model.window, "supports_vision": model.sees,
            "supports_thinking": !efforts.is_empty(),
            "supports_thinking_off": model.efforts.iter().any(|e| e == "none"),
            "reasoning_efforts": efforts, "option_descriptors": descriptors,
        }));
    }
}
