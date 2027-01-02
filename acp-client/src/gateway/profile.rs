//! A separate profile for the gateway. Probe once for a single list, or
//! once per connection for agents that show only the active provider.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod cleanup;
pub(crate) use cleanup::forget;
mod picker;
mod pinned;
pub(crate) use picker::append;
pub(crate) use pinned::Fixed;
pub(super) use pinned::Pinned;
#[cfg(test)]
pub(super) use pinned::example;
use sha2::{Digest, Sha256};

use super::{Handed, Model, Offer, PROVIDER, Speaks, WORD, copilot, fast_agent, fx, goose, omp};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::manager::ManagerOptions;
use crate::options::OptionValue;
use crate::probe::{ProbeTimings, probe};

pub(super) type Env = BTreeMap<String, String>;

type Launch = fn(&mut Env, String, &Model, &str);
type Prepare = fn(&Path, &Env, &str, &[Model]) -> Result<Vec<Model>, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asking {
    pub(crate) mode: &'static str,
    /// Alternatives at least as strict, only when the person picked one.
    pub(crate) stricter: &'static [&'static str],
    pub(crate) args: &'static [&'static str],
    pub(crate) variable: Option<&'static str>,
    pub(crate) disable: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Confirm(Asking),
    Manual,
    Full,
    Any,
}

pub(crate) fn program(entry: &AgentEntry, name: &str) -> bool {
    let Some(command) = Path::new(&entry.command)
        .file_name()
        .and_then(|s| s.to_str())
    else {
        return false;
    };
    command
        .strip_suffix(".exe")
        .or_else(|| command.strip_suffix(".cmd"))
        .unwrap_or(command)
        == name
}

pub(crate) struct Kind {
    pub(crate) name: &'static str,
    pub(super) matches: fn(&AgentEntry) -> bool,
    pub(super) prepare: Prepare,
    pub(super) launch: Launch,
    pub(super) acp_id: fn(&Model) -> String,
    /// None when the agent lists all models together.
    pub(super) provider: Option<fn(Speaks) -> &'static str>,
    /// An independent profile can open without a provider in the ordinary one.
    /// Split these choices if an agent needs only one of them.
    pub(crate) temporary_probe: bool,
    pub(super) check_efforts: bool,
    pub(crate) mode_env: Option<&'static str>,
    pub(crate) access: Access,
    /// Start a new process with this chat's settings on a model change.
    pub(super) per_chat: bool,
    pub(super) gemini: bool,
}

const PROFILES: &[&Kind] = &[
    &super::qwen::PROFILE,
    &super::kimi::PROFILE,
    &super::vibe::PROFILE,
    &super::gemini::PROFILE,
    &super::cline::PROFILE,
    &fx::PROFILE,
    &goose::PROFILE,
];
const PINNED: &[&Pinned] = &[&copilot::START, &omp::START, &fast_agent::START];

fn profiles() -> impl Iterator<Item = &'static Kind> {
    PROFILES
        .iter()
        .copied()
        .chain(PINNED.iter().map(|p| p.kind))
}

impl Kind {
    pub(super) const fn isolated(
        name: &'static str,
        matches: fn(&AgentEntry) -> bool,
        prepare: Prepare,
        launch: Launch,
    ) -> Self {
        Self {
            name,
            matches,
            prepare,
            launch,
            acp_id: |m| m.id.clone(),
            provider: None,
            temporary_probe: true,
            check_efforts: true,
            mode_env: None,
            access: Access::Full,
            per_chat: true,
            gemini: false,
        }
    }

    pub(crate) fn of(entry: &AgentEntry) -> Option<&'static Self> {
        profiles().find(|kind| (kind.matches)(entry))
    }

    pub(crate) fn asking(entry: &AgentEntry) -> Option<Asking> {
        match Self::of(entry)?.access {
            Access::Confirm(ask) => Some(ask),
            _ => None,
        }
    }

    fn root(&self, options: &ManagerOptions) -> PathBuf {
        options
            .gateway_profiles
            .clone()
            .unwrap_or_else(|| iii_worker_paths::resolve_path("data/acp-client"))
            .join(self.name)
    }

    pub(crate) fn home(&self, options: &ManagerOptions, entry: &AgentEntry) -> PathBuf {
        self.root(options).join(&entry.key)
    }

    pub(crate) fn chat_home(
        &self,
        options: &ManagerOptions,
        entry: &AgentEntry,
        chat: &str,
    ) -> PathBuf {
        let root = self.home(options, entry);
        if self.per_chat {
            root.join(chat_folder(chat))
        } else {
            root
        }
    }

    fn provider(&self, speaks: Speaks) -> Option<&'static str> {
        self.provider.map(|name| name(speaks))
    }
}

fn chat_folder(chat: &str) -> String {
    format!("{:x}", Sha256::digest(chat.as_bytes()))
}

pub(crate) fn gateway_session(fingerprint: &str) -> bool {
    fingerprint
        .split_once("-gateway:")
        .is_some_and(|(name, _)| profiles().any(|p| p.name == name))
}

pub(crate) fn picked(model: &str) -> Option<&str> {
    model.strip_prefix(PROVIDER)?.strip_prefix('/')
}

#[derive(Clone)]
pub(crate) struct Selection {
    pub(crate) acp_id: String,
    pub(crate) provider: Option<&'static str>,
    pub(crate) sees: bool,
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

impl Pick<'_> {
    fn includes(self, model: &Model) -> bool {
        match self {
            Self::Connection(speaks) => speaks.is_none_or(|s| model.speaks == s),
            Self::Model(id) => model.id == id,
        }
    }
}

impl Offer {
    /// A per-chat settings file may name a default model. Put that row first.
    /// The word always goes in the process environment.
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
        if kind.per_chat && !home.is_absolute() {
            return Err("The gateway needs an absolute profile folder.".into());
        }
        let first = self.models.iter().position(|m| pick.includes(m));
        let one_card = matches!(pick, Pick::Model(_));
        let models = tokio::task::spawn_blocking(move || {
            // Probe the list together. A live session gets only its card.
            if kind.supplies_card()
                && one_card
                && let Some(index) = first
            {
                return (kind.prepare)(
                    &home,
                    &own,
                    offer.relay.url(),
                    &offer.models[index..=index],
                );
            }
            if kind.per_chat
                && let Some(index) = first
                && index != 0
            {
                let mut models = offer.models.clone();
                models.swap(0, index);
                return (kind.prepare)(&home, &own, offer.relay.url(), &models);
            }
            (kind.prepare)(&home, &own, offer.relay.url(), &offer.models)
        })
        .await
        .map_err(|_| "The gateway settings could not be prepared.")??;
        let Some(model) = models.iter().find(|m| pick.includes(m)) else {
            return Ok(None);
        };
        let pass = if kind.gemini {
            self.relay.issue(Some(Arc::from(model.id.as_str())))?
        } else {
            self.relay.pass()?
        };
        env.insert(WORD.into(), pass.word.clone());
        let mut handed = super::handed(pass, None, &[]);
        if let Some(pin) = kind.pin() {
            let acp_id = (kind.acp_id)(model);
            handed.fixed = Some(Fixed {
                args: (pin.args)(&path, &acp_id),
                acp_id,
                by_mode: pin.by_mode,
            });
        }
        (kind.launch)(env, path, model, self.relay.url());
        handed.windows = models
            .iter()
            .map(|m| ((kind.acp_id)(m), m.window))
            .collect();
        handed.profile_providers = models
            .iter()
            .filter(|m| !kind.per_chat || m.id == model.id)
            .map(|m| {
                (
                    m.id.clone(),
                    Selection {
                        acp_id: (kind.acp_id)(m),
                        provider: kind.provider(m.speaks),
                        sees: m.sees,
                    },
                )
            })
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
            let pick = Pick::Connection(speaks);
            let includes = |m: &Model| pick.includes(m);
            if !self.models.iter().any(includes) {
                continue;
            }
            let mut env = entry.env.clone();
            let (handed, models) =
                match self.start_profile(kind, &mut env, home.clone(), pick).await {
                    Ok(Some(given)) => given,
                    Ok(None) => continue,
                    Err(why) => {
                        tracing::warn!(%why, "The agent starts without the gateway's models");
                        return Vec::new();
                    }
                };
            let mut launch = entry.clone();
            if let Some(fixed) = &handed.fixed {
                launch.args.extend_from_slice(&fixed.args);
            }
            let cache = probe(&launch, &env, Default::default(), None, &[], path, timings).await;
            let first = models
                .iter()
                .find(|m| includes(m))
                .expect("the selected provider has a model");
            if cache.status != ProbeStatus::Ready
                || !handed.fixed.as_ref().map_or_else(
                    || selected(&cache, kind.provider(first.speaks), &(kind.acp_id)(first)),
                    |fixed| fixed.confirmed(&cache),
                )
            {
                tracing::warn!(?speaks, "The agent did not take the gateway connection");
                continue;
            }
            let took = if handed.fixed.as_ref().is_some_and(|f| f.by_mode) {
                cache.mode()
            } else {
                cache.model()
            };
            let took = took.map(|m| m.values).unwrap_or_default();
            let mut omitted = 0;
            for mut model in models.into_iter().filter(includes) {
                let acp_id = (kind.acp_id)(&model);
                if took.iter().any(|(id, _)| id == &acp_id) {
                    if kind.per_chat {
                        model.sees &= cache.caps.prompt_image;
                    }
                    if kind.check_efforts {
                        let levels = cache.in_model(&acp_id).effort();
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
