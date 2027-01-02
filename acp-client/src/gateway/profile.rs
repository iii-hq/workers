//! A separate profile for the gateway. Probe once for a single list, or
//! once per connection for agents that show only the active provider.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Handed, Model, Offer, PROVIDER, Speaks, WORD, fx, goose};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::manager::ManagerOptions;
use crate::options::OptionValue;
use crate::probe::{ProbeTimings, probe};

type Env = BTreeMap<String, String>;

type Prepare = fn(&Path, &Env, &str, &[Model]) -> Result<Vec<Model>, String>;

pub(crate) struct Kind {
    pub(crate) name: &'static str,
    pub(super) matches: fn(&AgentEntry) -> bool,
    pub(super) prepare: Prepare,
    pub(super) launch: fn(&mut Env, String, &Model, &str),
    /// None when the agent lists all models together.
    pub(super) provider: Option<fn(Speaks) -> &'static str>,
    /// An independent profile can open without a provider in the ordinary one.
    /// Split these choices if an agent needs only one of them.
    pub(crate) temporary_probe: bool,
    pub(super) check_efforts: bool,
    pub(crate) mode_env: Option<&'static str>,
    pub(super) suffix: &'static str,
}

const PROFILES: &[&Kind] = &[&fx::PROFILE, &goose::PROFILE];

impl Kind {
    pub(crate) fn of(entry: &AgentEntry) -> Option<&'static Self> {
        PROFILES.iter().copied().find(|kind| (kind.matches)(entry))
    }

    pub(crate) fn home(&self, options: &ManagerOptions, entry: &AgentEntry) -> PathBuf {
        options
            .gateway_profiles
            .clone()
            .unwrap_or_else(|| iii_worker_paths::resolve_path("data/acp-client"))
            .join(self.name)
            .join(&entry.key)
    }

    fn provider(&self, speaks: Speaks) -> Option<&'static str> {
        self.provider.map(|name| name(speaks))
    }
}

pub(crate) fn gateway_session(fingerprint: &str) -> bool {
    fingerprint
        .split_once("-gateway:")
        .is_some_and(|(name, _)| PROFILES.iter().any(|p| p.name == name))
}

pub(crate) fn picked(model: &str) -> Option<&str> {
    model.strip_prefix(PROVIDER)?.strip_prefix('/')
}

pub(crate) fn selected(cache: &AgentCache, provider: Option<&str>, id: &str) -> bool {
    let now = cache.listed("provider").and_then(|(_, current)| current);
    provider.is_none_or(|p| now == Some(OptionValue::Text(p.into())))
        && cache.model().and_then(|m| m.current).as_deref() == Some(id)
}

#[derive(Clone, Copy)]
enum Pick<'a> {
    Connection(Option<Speaks>),
    Model(&'a str),
}

impl Offer {
    /// All chats of this entry share the profile. The starting pair and word
    /// come from each process's own environment.
    async fn start_profile(
        self: &Arc<Self>,
        kind: &'static Kind,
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
            (kind.prepare)(&home, &own, offer.relay.url(), &offer.models)
        })
        .await
        .map_err(|_| "The gateway settings could not be prepared.")??;
        let Some(model) = models.iter().find(|m| match pick {
            Pick::Connection(speaks) => speaks.is_none_or(|s| m.speaks == s),
            Pick::Model(id) => m.id == id,
        }) else {
            return Ok(None);
        };
        let pass = self.relay.pass()?;
        env.insert(WORD.into(), pass.word.clone());
        (kind.launch)(env, path, model, self.relay.url());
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
        kind: &'static Kind,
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
        kind: &'static Kind,
        entry: &AgentEntry,
        home: PathBuf,
        path: Option<&str>,
        timings: &ProbeTimings,
    ) -> Vec<Model> {
        let probe_dir = if kind.temporary_probe {
            match tempfile::tempdir() {
                Ok(dir) => Some(dir),
                Err(error) => {
                    tracing::warn!(%error, "The agent could not get a temporary profile");
                    return Vec::new();
                }
            }
        } else {
            None
        };
        let home = probe_dir
            .as_ref()
            .map(|dir| dir.path().to_path_buf())
            .unwrap_or(home);
        let mut listed = Vec::new();
        let connections: &[Option<Speaks>] = if kind.provider.is_some() {
            &[
                Some(Speaks::Chat),
                Some(Speaks::Responses),
                Some(Speaks::Messages),
            ]
        } else {
            &[None]
        };
        for &speaks in connections {
            let includes = |m: &Model| speaks.is_none_or(|s| m.speaks == s);
            if !self.models.iter().any(includes) {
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
                .find(|m| includes(m))
                .expect("the selected provider has a model");
            if cache.status != ProbeStatus::Ready
                || !selected(&cache, kind.provider(first.speaks), &first.id)
            {
                tracing::warn!(?speaks, "The agent did not take the gateway connection");
                continue;
            }
            let took = cache.model().map(|m| m.values).unwrap_or_default();
            let mut omitted = 0;
            for mut model in models.into_iter().filter(includes) {
                if took.iter().any(|(id, _)| id == &model.id) {
                    if kind.check_efforts {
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
    let suffix = Kind::of(entry).map_or("", |kind| kind.suffix);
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
            "display_name": format!("Gateway · {}{suffix}", model.name),
            "context_window": model.window, "supports_vision": model.sees,
            "supports_thinking": !efforts.is_empty(),
            "supports_thinking_off": model.efforts.iter().any(|e| e == "none"),
            "reasoning_efforts": efforts, "option_descriptors": descriptors,
        }));
    }
}
