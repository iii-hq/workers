//! The models of a gateway the person has, for agents that take an address of
//! their own. An agent knows such a model by its name at best: it guesses the
//! window and the efforts, and a long chat breaks. So the worker reads what the
//! gateway says of each model and hands the agent the finished list, for one
//! process, never in the person's files. The agent asks them through
//! `relay.rs` and never gets the key.
//!
//! CLIProxyAPI says it in three lists of `GET /v1/models`, by who asks: the one
//! for Codex (`?client_version=…`) has the window, the longest answer, what a
//! model reads, its usual effort and `visibility: hide` for one that is not for
//! chatting; the one for Grok's shell has the efforts a model really takes; the
//! one for Claude Code says whose a model is. They are joined by id. A gateway
//! without the first two gives no models: their windows would be a guess.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, HeaderValue, USER_AGENT};
use serde_json::Value;
use tempfile::TempDir;

use crate::cache::AgentCache;

mod cline;
mod copilot;
mod fast_agent;
mod files;
#[cfg(feature = "test-fixtures")]
#[doc(hidden)]
pub mod fixture;
pub(crate) mod fx;
mod gemini;
mod goose;
mod kilo;
mod kimi;
mod omp;
pub(crate) mod opencode;
pub(crate) mod pi;
pub(crate) mod profile;
mod qwen;
mod relay;
mod vibe;

use relay::{Pass, Relay};

const WAIT: Duration = Duration::from_secs(5);
/// How long an answer counts before the next start asks again.
const FRESH: Duration = Duration::from_secs(600);
/// How long a gateway that did not answer is left alone.
const AGAIN: Duration = Duration::from_secs(30);
/// The list for Codex has each model's instructions (1.2 MB for 93 models).
const MOST: usize = 16 * 1024 * 1024;
/// The Codex whose list is asked for.
const CODEX: &str = "?client_version=0.180.0";
const GROK: &str = "grok-shell/0.1.0 (iii acp-client)";
const OURS: &str = "iii-acp-client";

/// What stands in front of a name CLIProxyAPI wrote backwards, so that Claude
/// Code takes it for one of Anthropic's.
const BACKWARDS: &str = "-dd-";

/// An agent's own instructions and tools fill a smaller one.
const SMALLEST: u64 = 32_000;

/// From the least to the most.
const LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The variable OpenCode finds its word for the relay in. It is not the key.
pub(crate) const WORD: &str = "III_GATEWAY_WORD";
/// The provider's id in an agent's own list: `iii-gateway/gpt-6.3-astra`.
pub(crate) const PROVIDER: &str = "iii-gateway";

/// Where it is. The key itself never stands in the settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Gateway {
    /// Without `/v1` and without a slash at the end.
    pub url: String,
    /// The variable of the worker's environment with the key.
    pub key_env: String,
}

/// The way of asking a model is best known by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Speaks {
    Messages,
    Responses,
    Chat,
}

/// A model for chatting, with all an agent has to know.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Model {
    pub id: String,
    pub name: String,
    pub window: u64,
    pub longest: Option<u64>,
    /// It reads pictures.
    pub sees: bool,
    /// Those it takes, from the least to the most; none for one without.
    pub efforts: Vec<String>,
    /// The one it runs at when nobody picks one. Some models think with all
    /// they have when none is named.
    pub usual: Option<String>,
    pub speaks: Speaks,
    /// It comes through Google's Antigravity, which answered none of pi's
    /// requests (1.10.0).
    pub antigravity: bool,
}

impl Model {
    /// The room an agent keeps free for the answer. Some models name their
    /// whole window as the longest one, which would leave none for the chat.
    fn room(&self) -> Option<u64> {
        let longest = self.longest?;
        Some(match longest > self.window / 2 {
            true => self.window / 4,
            false => longest,
        })
    }
}

/// What an agent's process is given: the models, and where they are asked.
pub(crate) struct Offer {
    gateway: Gateway,
    key: String,
    models: Vec<Model>,
    asked: Instant,
    relay: Arc<Relay>,
}

/// What one start of an agent was given; its files and its word go with this.
pub(crate) struct Handed {
    pass: Pass,
    pub(crate) fixed: Option<profile::Fixed>,
    _folder: Option<TempDir>,
    /// By the names the agent lists the models under.
    windows: Vec<(String, u64)>,
    /// The connections this profile read at startup, by bare model id.
    pub(crate) profile_providers: BTreeMap<String, profile::Selection>,
}

impl Handed {
    /// One process serves one chat. Its next process gets a fresh word.
    pub(crate) fn limit(&self) -> Option<String> {
        self.pass.limit.borrow().clone()
    }

    pub(crate) async fn wait_for_limit(&self) -> Option<String> {
        let mut limit = self.pass.limit.clone();
        let message = limit.wait_for(Option::is_some).await.ok()?;
        message.clone()
    }

    /// Tells `cache` the windows of the models the agent took.
    pub(crate) fn tell_windows(&self, cache: &mut AgentCache) {
        let took = cache.model().map(|m| m.values).unwrap_or_default();
        let took = |id: &str| took.iter().any(|(value, _)| value == id);
        let windows = self.windows.iter().filter(|(id, _)| took(id)).cloned();
        let windows: Vec<_> = windows.collect();
        cache.learn_windows(windows);
    }
}

/// The last one, and its turn to be asked again.
#[derive(Default)]
pub(crate) struct Offers {
    last: tokio::sync::Mutex<Last>,
    /// Not behind `last`, which a gateway that hangs holds for a while.
    relay: std::sync::Mutex<Option<Arc<Relay>>>,
}

#[derive(Default)]
struct Last {
    offer: Option<Arc<Offer>>,
    /// The gateway and key that got no answer, and until when it is left alone.
    failed: Option<(Gateway, String, Instant)>,
}

impl Offers {
    /// What the gateway offers now. One that does not answer keeps its last
    /// answer; without one its models are not offered, and the log says why.
    /// `set` is the one in the settings, read in turn: whoever waited here with
    /// an older one would ask that.
    pub(crate) async fn of(&self, set: impl Fn() -> Option<Gateway>) -> Option<Arc<Offer>> {
        let mut last = self.last.lock().await;
        let Some(gateway) = set() else {
            *last = Last::default();
            return None;
        };
        let key = key(&gateway);
        let known = (last.offer.clone()).filter(|offer| offer.is_of(&gateway, &key));
        if let Some(offer) = known.clone().filter(|offer| offer.asked.elapsed() < FRESH) {
            return Some(offer);
        }
        // Those who waited for one that failed don't each wait for their own.
        let failed = (last.failed.as_ref()).filter(|(at, with, _)| *at == gateway && *with == key);
        if failed.is_some_and(|(_, _, until)| Instant::now() < *until) {
            return known;
        }
        let told = failed.is_some();
        match self.ask(&gateway, &key, &set).await {
            Ok(offer) => (last.offer, last.failed) = (Some(offer), None),
            Err(why) => {
                // It is asked again and again: said once.
                match told {
                    true => tracing::debug!(%why, "the gateway's models could still not be read"),
                    false => tracing::warn!(%why, "the gateway's models could not be read"),
                }
                last.offer = known;
                last.failed = Some((gateway, key, Instant::now() + AGAIN));
            }
        }
        last.offer.clone()
    }

    /// As `of`, also right after it failed.
    pub(crate) async fn again(&self, set: impl Fn() -> Option<Gateway>) -> Option<Arc<Offer>> {
        if let Some((_, _, until)) = &mut self.last.lock().await.failed {
            *until = Instant::now();
        }
        self.of(set).await
    }

    /// The settings name another gateway, or none: from now on what runs asks
    /// that one, also while the one before is still being read.
    pub(crate) fn moved(&self, set: impl Fn() -> Option<Gateway>) {
        let relay = self.relay.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(relay) = relay {
            relay.point(|| way(&set));
        }
    }

    async fn ask(
        &self,
        gateway: &Gateway,
        key: &str,
        set: &impl Fn() -> Option<Gateway>,
    ) -> Result<Arc<Offer>, String> {
        if key.is_empty() {
            let name = &gateway.key_env;
            return Err(format!("The worker's environment has no {name}."));
        }
        let models = models(gateway, key).await?;
        let there = self.relay.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let relay = match there {
            Some(relay) => relay,
            None => {
                let relay = Arc::new(Relay::start().await?);
                let mut there = self.relay.lock().unwrap_or_else(|e| e.into_inner());
                there.insert(relay).clone()
            }
        };
        relay.point(|| way(set));
        Ok(Arc::new(Offer {
            gateway: gateway.clone(),
            key: key.to_string(),
            models,
            asked: Instant::now(),
            relay,
        }))
    }
}

fn way(set: impl Fn() -> Option<Gateway>) -> Option<(Gateway, String)> {
    let gateway = set()?;
    let key = key(&gateway);
    (!key.is_empty()).then_some((gateway, key))
}

fn key(gateway: &Gateway) -> String {
    std::env::var(&gateway.key_env).unwrap_or_default()
}

impl Offer {
    fn is_of(&self, gateway: &Gateway, key: &str) -> bool {
        self.gateway == *gateway && self.key == key
    }

    /// Adds the models to what OpenCode 2 starts with.
    pub(crate) fn to_opencode(&self, env: &mut BTreeMap<String, String>) -> Result<Handed, String> {
        let settings = env.get(crate::opencode::SETTINGS).map(String::as_str);
        let settings = opencode::with_models(settings, self.relay.url(), &self.models)?;
        self.inline(env, crate::opencode::SETTINGS, settings, &self.models)
    }

    pub(crate) fn to_kilo(&self, env: &mut BTreeMap<String, String>) -> Result<Handed, String> {
        let key = crate::opencode::KILO_SETTINGS;
        let models: Vec<_> = self
            .models
            .iter()
            .filter(|m| m.room().is_some())
            .cloned()
            .collect();
        if models.len() != self.models.len() {
            tracing::warn!(
                omitted = self.models.len() - models.len(),
                "Kilo needs a longest answer for each gateway model"
            );
        }
        let settings =
            kilo::with_models(env.get(key).map(String::as_str), self.relay.url(), &models)?;
        self.inline(env, key, settings, &models)
    }

    fn inline(
        &self,
        env: &mut BTreeMap<String, String>,
        key: &str,
        settings: String,
        models: &[Model],
    ) -> Result<Handed, String> {
        if settings.len() > crate::opencode::MOST {
            return Err("the gateway has too many models to hand over".into());
        }
        let pass = self.relay.pass()?;
        env.insert(key.into(), settings);
        env.insert(WORD.into(), pass.word.clone());
        Ok(handed(pass, None, models))
    }

    /// Adds the models to what pi starts with.
    pub(crate) fn to_pi(&self, env: &mut BTreeMap<String, String>) -> Result<Handed, String> {
        let pass = self.relay.pass()?;
        let models: Vec<Model> = pi::takes(&self.models).cloned().collect();
        let list = pi::file(self.relay.url(), &pass.word, &models);
        let folder = pi::prepare(env, &list).map_err(|e| e.to_string())?;
        Ok(handed(pass, Some(folder), &models))
    }
}

fn handed(pass: Pass, folder: Option<TempDir>, models: &[Model]) -> Handed {
    let window = |model: &Model| (format!("{PROVIDER}/{}", model.id), model.window);
    Handed {
        pass,
        fixed: None,
        _folder: folder,
        windows: models.iter().map(window).collect(),
        profile_providers: BTreeMap::new(),
    }
}

/// The name the gateway itself has for the model it lists as `id`.
fn own_name(id: &str) -> String {
    match id.split_once(BACKWARDS) {
        Some((front, name)) if front.starts_with("claude-") && !name.is_empty() => {
            name.chars().rev().collect()
        }
        _ => id.to_string(),
    }
}

/// What the gateway offers for chatting. `Err` is for the person, without the
/// address or the key.
pub(crate) async fn models(gateway: &Gateway, key: &str) -> Result<Vec<Model>, String> {
    let mut bearer = HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| "The gateway's key has characters a key can't have.".to_string())?;
    bearer.set_sensitive(true);
    // Past any proxy and to that address alone, for the key goes along.
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(WAIT)
        .build()
        .map_err(|_| "The gateway could not be asked.".to_string())?;
    let ask = |query: &str, agent: &'static str| {
        client
            .get(format!("{}/v1/models{query}", gateway.url))
            .header(AUTHORIZATION, bearer.clone())
            .header(USER_AGENT, agent)
    };
    let claude = ask("?limit=1000", OURS).header("anthropic-version", "2023-06-01");
    let (codex, grok, claude) = tokio::join!(
        list(ask(CODEX, OURS), "models"),
        list(ask("", GROK), "data"),
        list(claude, "data")
    );
    // Only the last one says whose a model is, hence how it is asked and who may.
    let models = read(&codex?, &grok?, &claude?);
    match models.is_empty() {
        true => Err("The gateway does not say what its models take.".into()),
        false => Ok(models),
    }
}

async fn list(ask: reqwest::RequestBuilder, rows: &str) -> Result<Vec<Value>, String> {
    let gone = |_| "The gateway did not answer.".to_string();
    let mut answer = ask.send().await.map_err(gone)?;
    let status = answer.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err("The gateway did not take the key.".into());
    }
    if !status.is_success() {
        return Err(format!("The gateway answered with {}.", status.as_u16()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(gone)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MOST {
            return Err("The gateway's list is too long.".into());
        }
    }
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    Ok(answer[rows].as_array().cloned().unwrap_or_default())
}

/// OpenCode puts a file or a variable in the place of `{file:…}` and `{env:…}`
/// anywhere in its settings. No model is called that by accident.
fn plain(name: &str) -> bool {
    !name.contains(['{', '}'])
}

/// The lists as one, in the order of the one for Codex.
fn read(codex: &[Value], grok: &[Value], claude: &[Value]) -> Vec<Model> {
    let by = |rows: &'_ [Value]| -> HashMap<String, Value> {
        let named = rows
            .iter()
            .filter_map(|row| Some((row["id"].as_str()?, row)));
        named.map(|(id, row)| (own_name(id), row.clone())).collect()
    };
    let (grok, claude) = (by(grok), by(claude));
    let model = |row: &Value| {
        let id = row["slug"]
            .as_str()
            .filter(|id| row["visibility"] != "hide" && plain(id))?;
        // One the other list lacks has efforts nobody vouches for: none then.
        let own = grok.get(id).unwrap_or(&Value::Null);
        let shown = claude.get(id).unwrap_or(&Value::Null);
        let window = [own, row]
            .iter()
            .find_map(|row| row["context_window"].as_u64());
        let takes = |level: &&str| {
            let mut all = own["reasoning_efforts"].as_array().into_iter().flatten();
            all.any(|effort| effort["value"] == **level)
        };
        let efforts: Vec<String> = LEVELS
            .iter()
            .filter(|l| takes(l))
            .map(|l| l.to_string())
            .collect();
        let usual = row["default_reasoning_level"].as_str().map(str::to_string);
        let mut reads = row["input_modalities"].as_array().into_iter().flatten();
        let name = [&shown["display_name"], &row["display_name"]];
        let maker = [own, shown].iter().find_map(|row| row["owned_by"].as_str());
        Some(Model {
            id: id.to_string(),
            name: name
                .iter()
                .find_map(|name| name.as_str().filter(|name| plain(name)))
                .unwrap_or(id)
                .to_string(),
            window: window.filter(|window| *window >= SMALLEST)?,
            longest: row["max_tokens"].as_u64().filter(|most| *most > 0),
            sees: reads.any(|kind| kind == "image"),
            usual: usual
                .filter(|usual| efforts.contains(usual))
                .or_else(|| efforts.first().cloned()),
            efforts,
            antigravity: maker == Some("antigravity"),
            speaks: match maker {
                Some("anthropic") => Speaks::Messages,
                Some("openai" | "xai") => Speaks::Responses,
                _ => Speaks::Chat,
            },
        })
    };
    let mut models: Vec<Model> = codex.iter().filter_map(model).collect();
    // Some have one name for two models. The id tells them apart, and nothing in
    // brackets behind the name: a list may cut that off.
    let names: Vec<String> = models.iter().map(|model| model.name.clone()).collect();
    for model in &mut models {
        if names.iter().filter(|name| **name == model.name).count() > 1 && model.name != model.id {
            model.name = model.id.clone();
        }
    }
    models
}

#[cfg(test)]
mod tests;
