//! fx and Goose show one provider at a time. Each gateway profile has its
//! own list, with the same provider and model checked again before a prompt.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Handed, Model, Offer, PROVIDER, Speaks, WORD, fx, goose};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::habits::Habits;
use crate::options::OptionValue;
use crate::probe::{ProbeTimings, probe};

type Env = BTreeMap<String, String>;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Kind {
    Fx,
    Goose,
}

impl Kind {
    pub(crate) fn of(entry: &AgentEntry) -> Option<Self> {
        if Habits::fx_acp(entry) {
            Some(Self::Fx)
        } else if Habits::of(entry).is_goose() && entry.args == ["acp"] {
            Some(Self::Goose)
        } else {
            None
        }
    }

    fn provider(self, speaks: Speaks) -> &'static str {
        match self {
            Self::Fx => fx::provider(speaks),
            Self::Goose => goose::provider(speaks),
        }
    }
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
    /// All chats of this entry share the profile. The starting pair and word
    /// come from each process's own environment.
    async fn start_profile(
        self: &Arc<Self>,
        kind: Kind,
        env: &mut Env,
        home: PathBuf,
        pick: Pick<'_>,
    ) -> Result<Option<(Handed, Vec<Model>)>, String> {
        let path = home
            .to_str()
            .ok_or("The gateway folder has no UTF-8 name.")?
            .to_string();
        let offer = self.clone();
        let own = env.clone();
        let models = tokio::task::spawn_blocking(move || {
            let prepare = match kind {
                Kind::Fx => fx::prepare,
                Kind::Goose => goose::prepare,
            };
            prepare(&home, &own, offer.relay.url(), &offer.models)
        })
        .await
        .map_err(|_| "The gateway settings could not be prepared.")??;
        let Some(model) = models.iter().find(|m| match pick {
            Pick::Connection(speaks) => m.speaks == speaks,
            Pick::Model(id) => m.id == id,
        }) else {
            return Ok(None);
        };
        let pass = self.relay.pass()?;
        let provider = kind.provider(model.speaks);
        match kind {
            Kind::Fx => {
                env.insert("FX_PERMISSION_MODE".into(), "ask".into());
                env.insert("FX_HOME".into(), path);
                env.insert("FX_PROVIDER".into(), provider.into());
                env.insert("FX_MODEL".into(), model.id.clone());
            }
            Kind::Goose => goose::launch(env, path, provider, &model.id),
        }
        env.insert(WORD.into(), pass.word.clone());
        let mut handed = super::handed(pass, None, &[]);
        handed.windows = models.iter().map(|m| (m.id.clone(), m.window)).collect();
        handed.profile_providers = models
            .iter()
            .map(|m| (m.id.clone(), kind.provider(m.speaks)))
            .collect();
        Ok(Some((handed, models)))
    }

    pub(crate) async fn to_profile(
        self: &Arc<Self>,
        kind: Kind,
        env: &mut Env,
        home: PathBuf,
        id: &str,
    ) -> Result<Handed, String> {
        self.start_profile(kind, env, home, Pick::Model(id))
            .await
            .inspect_err(|why| tracing::warn!(%why, "The agent left the gateway model out"))?
            .map(|(handed, _)| handed)
            .ok_or_else(|| "The gateway no longer offers this model.".into())
    }

    pub(crate) async fn probe_profile(
        self: &Arc<Self>,
        kind: Kind,
        entry: &AgentEntry,
        home: PathBuf,
        path: Option<&str>,
        timings: &ProbeTimings,
    ) -> Vec<Model> {
        let probe_dir = match kind {
            Kind::Fx => None,
            Kind::Goose => match tempfile::tempdir() {
                Ok(dir) => Some(dir),
                Err(error) => {
                    tracing::warn!(%error, "Goose could not get a temporary profile");
                    return Vec::new();
                }
            },
        };
        let home = probe_dir
            .as_ref()
            .map(|dir| dir.path().to_path_buf())
            .unwrap_or(home);
        let mut listed = Vec::new();
        for speaks in [Speaks::Chat, Speaks::Responses, Speaks::Messages] {
            if !self.models.iter().any(|m| m.speaks == speaks) {
                continue;
            }
            let mut env = entry.env.clone();
            let (_handed, models) = match self
                .start_profile(kind, &mut env, home.clone(), Pick::Connection(speaks))
                .await
            {
                Ok(Some(given)) => given,
                Ok(None) => continue,
                Err(why) => {
                    tracing::warn!(%why, "The agent starts without the gateway's models");
                    return Vec::new();
                }
            };
            let cache = probe(entry, &env, Default::default(), None, &[], path, timings).await;
            let first = models
                .iter()
                .find(|m| m.speaks == speaks)
                .expect("the selected provider has a model");
            if cache.status != ProbeStatus::Ready
                || !selected(&cache, kind.provider(speaks), &first.id)
            {
                tracing::warn!(?speaks, "The agent did not take the gateway connection");
                continue;
            }
            let took = cache.model().map(|m| m.values).unwrap_or_default();
            let mut omitted = 0;
            for mut model in models.into_iter().filter(|m| m.speaks == speaks) {
                if took.iter().any(|(id, _)| id == &model.id) {
                    if kind == Kind::Goose {
                        let levels = cache.in_model(&model.id).effort();
                        model.efforts.retain(|level| {
                            levels
                                .as_ref()
                                .is_some_and(|e| e.values.iter().any(|(v, _)| v == level))
                        });
                    }
                    listed.push(model);
                } else {
                    omitted += 1;
                }
            }
            if omitted > 0 {
                tracing::warn!(
                    omitted,
                    ?speaks,
                    "The agent did not list all the gateway's models"
                );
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
    let manual = if Habits::fx_acp(entry) {
        " (Manual only)"
    } else {
        ""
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
            "display_name": format!("Gateway · {}{manual}", model.name),
            "context_window": model.window, "supports_vision": model.sees,
            "supports_thinking": !efforts.is_empty(),
            "supports_thinking_off": model.efforts.iter().any(|e| e == "none"),
            "reasoning_efforts": efforts, "option_descriptors": descriptors,
        }));
    }
}
