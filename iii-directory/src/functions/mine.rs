//! `directory::mine::list`: what in this iii belongs to the person rather than
//! to a project or to this machine: their standing instructions, memories,
//! skills, agent profiles, settings and the names of their secrets.
//!
//! It answers with names and places, never with contents, and reads only.
//! Settings are the ones on [`SETTINGS`] and no others.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{mine_look, mine_take};
use crate::config::{SharedConfig, SkillsConfig};
use crate::fs_source;

pub const LIST_FN: &str = "directory::mine::list";
/// What these take and give is the person's own, and the password of their
/// file: these five leave none of it in the engine's traces. What they ask
/// another worker, `memory` for one, that worker records as it always does.
pub const UNTRACED: [&str; 5] = [
    LIST_FN,
    mine_look::SAVE_FN,
    mine_look::LOOK_FN,
    mine_take::TAKE_FN,
    mine_take::BACK_FN,
];
const TIMEOUT_MS: u64 = 5_000;
/// The rule `memory` writes by itself from what was said in chats.
pub(super) const LEARNED: &str = "learned";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct MineListInput {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A standing instruction the person wrote.
    Instruction,
    /// Standing instructions `memory` took from chats by itself.
    LearnedInstructions,
    /// The memories every chat reads, as one item with their number.
    Memories,
    Skill,
    Agent,
    Setting,
    /// A secret's name.
    Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MineItem {
    /// What `directory::mine::save` takes.
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// The worker that keeps it.
    pub worker: String,
    /// What a setting does, in a few words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The `configuration` entry a setting stands in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// Milliseconds since epoch, where it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

/// A worker that was asked and did not answer: what it keeps is not on the
/// list, which does not mean that there is nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Unread {
    pub worker: String,
    /// `not_installed`, or `failed`.
    pub reason: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MineListOutput {
    pub items: Vec<MineItem>,
    pub unread: Vec<Unread>,
    /// The last setup file taken over here, while it can be taken back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub way_back: Option<mine_take::WayBack>,
}

/// What a listed setting may hold. Nothing that names a place, a program or
/// an address has a kind here.
#[derive(Debug, Clone, Copy)]
pub(super) enum Holds {
    YesOrNo,
    Number(u64, u64),
    /// The name of a model, `provider::model`.
    Model,
}

/// A setting that is the person's taste and means the same on every machine.
pub(super) struct Setting {
    /// Its worker's own name. The worker's `configuration` entry can have
    /// another one, and there is one for each instance.
    pub entry: &'static str,
    /// JSON pointer.
    pub at: &'static str,
    pub holds: Holds,
    description: &'static str,
}

const fn setting(
    entry: &'static str,
    at: &'static str,
    holds: Holds,
    description: &'static str,
) -> Setting {
    Setting {
        entry,
        at,
        holds,
        description,
    }
}

/// All of them. A worker's new setting is not on the list until it is added
/// here. Those of one entry stand together.
pub(super) const SETTINGS: &[Setting] = &[
    setting(
        "harness",
        "/co_author",
        Holds::YesOrNo,
        "Commits name the agent as co-author",
    ),
    setting(
        "harness",
        "/chat/default_model/model",
        Holds::Model,
        "Model of a new chat",
    ),
    setting(
        "memory",
        "/inject_rules",
        Holds::YesOrNo,
        "Chats get the standing instructions",
    ),
    setting(
        "memory",
        "/inject_memories",
        Holds::YesOrNo,
        "Chats get fitting memories",
    ),
    setting(
        "iii-directory",
        "/inject_hint",
        Holds::YesOrNo,
        "Chats are told how to find functions",
    ),
    setting(
        "browser",
        "/screenshot_quality",
        Holds::Number(1, 100),
        "Quality of the browser's screenshots",
    ),
    setting(
        "computer",
        "/screenshot_quality",
        Holds::Number(1, 100),
        "Quality of the desktop's screenshots",
    ),
    setting(
        "code-runner",
        "/inject_guidance",
        Holds::YesOrNo,
        "Chats are told about running code",
    ),
    setting(
        "sandbox-code-runner",
        "/inject_guidance",
        Holds::YesOrNo,
        "Chats are told about running code in a sandbox",
    ),
    setting(
        "web",
        "/inject_guidance",
        Holds::YesOrNo,
        "Chats are told about reading web pages",
    ),
    setting(
        "fp",
        "/inject_guidance",
        Holds::YesOrNo,
        "Chats are told about joining calls",
    ),
    setting(
        "workflow",
        "/inject_guidance",
        Holds::YesOrNo,
        "Chats are told about workflows",
    ),
    setting(
        "codex",
        "/iii_context",
        Holds::YesOrNo,
        "Codex is told about iii",
    ),
    setting(
        "devin",
        "/iii_context",
        Holds::YesOrNo,
        "Devin is told about iii",
    ),
];

impl Holds {
    pub fn fits(self, value: &Value) -> bool {
        match self {
            Holds::YesOrNo => value.is_boolean(),
            Holds::Number(least, most) => {
                value.as_u64().is_some_and(|n| (least..=most).contains(&n))
            }
            Holds::Model => value.as_str().is_some_and(is_model_name),
        }
    }
}

/// `provider::model`, as the router names one.
fn is_model_name(name: &str) -> bool {
    let plain = |part: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || "._-/:@".contains(c);
        !part.is_empty() && part.chars().all(ok) && !part.contains("//")
    };
    name.len() <= 200
        && name
            .split_once("::")
            .is_some_and(|(provider, model)| plain(provider) && plain(model))
}

/// Asks another worker. A trait so that tests can answer.
#[async_trait]
pub(super) trait Ask: Send + Sync {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str>;
}

pub(super) struct Engine(pub Arc<IIIClient>);

#[async_trait]
impl Ask for Engine {
    /// The error is one of the two words of [`Unread::reason`].
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str> {
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        let answer = match function_id.starts_with("configuration::") {
            true => self.0.call(request.namespace("default")).await,
            false => self.0.call(request).await,
        };
        answer.map_err(|e| match &e {
            Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND" => {
                "not_installed"
            }
            _ => "failed",
        })
    }
}

pub fn register(iii: &Arc<IIIClient>, cfg: &SharedConfig) {
    mine_look::register(iii, cfg);
    mine_take::register(iii, cfg);
    let (engine, cfg) = (Arc::new(Engine(iii.clone())), cfg.clone());
    iii.register_function(
        LIST_FN,
        RegisterFunction::new_async(move |_: MineListInput| {
            let (engine, cfg) = (engine.clone(), cfg.clone());
            async move {
                let listed = list(engine.as_ref(), &cfg.load()).await;
                Ok::<_, Error>(MineListOutput {
                    way_back: mine_take::way_back(),
                    ..listed
                })
            }
        })
        .description(
            "For the person's own page: what in this iii is theirs and not a project's or this \
             machine's. Names and places of their standing instructions, memories, skills, agent \
             profiles, listed settings and secrets, no contents. `unread` names the workers that \
             did not answer.",
        )
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
}

pub(super) async fn list(ask: &dyn Ask, cfg: &SkillsConfig) -> MineListOutput {
    let (memory, settings, secrets, files) = tokio::join!(
        from_memory(ask),
        from_settings(ask),
        from_secrets(ask),
        from_folders(cfg),
    );
    let mut items = Vec::new();
    let mut unread = Vec::new();
    for (found, missed) in [memory, files, settings, secrets] {
        items.extend(found);
        unread.extend(missed);
    }
    MineListOutput {
        items,
        unread,
        way_back: None,
    }
}

type Found = (Vec<MineItem>, Vec<Unread>);

fn item(kind: Kind, name: &str, worker: &str) -> MineItem {
    // As `mine_file::Item::id` has them, but all memories are one.
    let id = match kind {
        Kind::Instruction => format!("instruction:{name}"),
        Kind::LearnedInstructions => "learned_instructions".into(),
        Kind::Memories => "memories".into(),
        Kind::Skill => format!("skill:{name}"),
        Kind::Agent => format!("agent:{name}"),
        Kind::Setting => format!("setting:{worker}:{name}"),
        Kind::Secret => format!("secret:{name}"),
    };
    MineItem {
        id,
        kind,
        name: name.to_string(),
        worker: worker.to_string(),
        description: None,
        entry: None,
        count: None,
        updated_at: None,
    }
}

fn unread(worker: &str, reason: &str) -> Vec<Unread> {
    vec![Unread {
        worker: worker.to_string(),
        reason: reason.to_string(),
    }]
}

/// The list a worker answered with. An answer without it is none: taken for an
/// empty one, it would say that the person has nothing there.
pub(super) fn rows<'a>(answer: &'a Value, name: &str) -> Result<&'a [Value], &'static str> {
    answer[name].as_array().map(Vec::as_slice).ok_or("failed")
}

/// The bank every chat reads. What a project's own bank has is the project's.
async fn from_memory(ask: &dyn Ask) -> Found {
    let banks = match ask.ask("memory::bank::list", json!({})).await {
        Ok(banks) => banks,
        Err(reason) => return (Vec::new(), unread("memory", reason)),
    };
    let (Some(shared), Ok(all)) = (banks["default_bank"].as_str(), rows(&banks, "banks")) else {
        return (Vec::new(), unread("memory", "failed"));
    };
    let mut items = Vec::new();
    let bank = all.iter().find(|bank| bank["name"] == shared);
    let count = bank.and_then(|bank| bank["memories"].as_u64()).unwrap_or(0);
    if count > 0 {
        items.push(MineItem {
            count: Some(count),
            ..item(Kind::Memories, shared, "memory")
        });
    }
    // Without the bank there are no rules, and asking could make it.
    if bank.is_none() {
        return (items, Vec::new());
    }
    let rules = match ask
        .ask("memory::rule::list", json!({ "bank": shared }))
        .await
    {
        Ok(rules) => rules,
        Err(reason) => return (items, unread("memory", reason)),
    };
    let rules = match rows(&rules, "rules") {
        Ok(rules) => rules,
        Err(reason) => return (items, unread("memory", reason)),
    };
    for rule in rules {
        let Some(name) = rule["name"].as_str() else {
            continue;
        };
        let kind = match name {
            LEARNED => Kind::LearnedInstructions,
            _ => Kind::Instruction,
        };
        items.push(MineItem {
            updated_at: rule["updated_at"].as_u64(),
            ..item(kind, name, "memory")
        });
    }
    (items, Vec::new())
}

async fn from_settings(ask: &dyn Ask) -> Found {
    let (settings, missed) = settings_here(ask).await;
    let as_item = |found: SettingHere| MineItem {
        description: Some(found.description.to_string()),
        entry: Some(found.entry),
        ..item(Kind::Setting, &found.name, found.worker)
    };
    (settings.into_iter().map(as_item).collect(), missed)
}

/// A listed setting that somebody changed.
pub(super) struct SettingHere {
    pub worker: &'static str,
    /// The `configuration` entry it stands in.
    pub entry: String,
    pub name: String,
    pub value: Value,
    description: &'static str,
}

/// The configuration entries of the workers with a listed setting, as the
/// console finds a worker's settings page.
async fn entries(ask: &dyn Ask) -> Result<Vec<(&'static [Setting], Value)>, &'static str> {
    let all = ask.ask("configuration::list", json!({})).await?;
    let all = rows(&all, "configurations")?;
    let mut found = Vec::new();
    for listed in SETTINGS.chunk_by(|a, b| a.entry == b.entry) {
        let worker = listed[0].entry;
        let of_worker = |entry: &&Value| {
            entry["id"] == worker || entry["metadata"]["ui_form"].as_str() == Some(worker)
        };
        found.extend(
            all.iter()
                .filter(of_worker)
                .map(|entry| (listed, entry.clone())),
        );
    }
    Ok(found)
}

/// Where a listed setting of `worker` stands: the id of its entry, the first
/// one as in [`settings_here`], and its default there.
pub(super) async fn entry_of(
    ask: &dyn Ask,
    worker: &str,
    name: &str,
) -> Result<(String, Option<Value>), &'static str> {
    let entries = entries(ask).await?;
    let of_worker = |(listed, _): &&(&[Setting], Value)| listed[0].entry == worker;
    let (_, entry) = entries.iter().find(of_worker).ok_or("not_installed")?;
    let id = entry["id"].as_str().ok_or("failed")?.to_string();
    let at = format!("/{}", name.replace('.', "/"));
    Ok((id, default_at(&entry["schema"], &at).cloned()))
}

pub(super) async fn workers_with_settings(ask: &dyn Ask) -> HashSet<String> {
    let entries = entries(ask).await.unwrap_or_default();
    entries
        .iter()
        .map(|(listed, _)| listed[0].entry.to_string())
        .collect()
}

/// Those that are not as the worker has them by itself. A worker that never
/// ran here has no entry, and no settings.
pub(super) async fn settings_here(ask: &dyn Ask) -> (Vec<SettingHere>, Vec<Unread>) {
    let entries = match entries(ask).await {
        Ok(entries) => entries,
        Err(reason) => return (Vec::new(), unread("configuration", reason)),
    };
    let (mut settings, mut missed) = (Vec::new(), Vec::new());
    for (listed, entry) in entries {
        let worker = listed[0].entry;
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        let value = match ask.ask("configuration::get", json!({ "id": id })).await {
            Ok(answer) => answer["value"].clone(),
            Err(reason) => {
                missed.extend(unread(worker, reason));
                continue;
            }
        };
        for s in listed {
            let set = value.pointer(s.at).filter(|v| s.holds.fits(v));
            if let Some(set) = set.filter(|v| Some(*v) != default_at(&entry["schema"], s.at)) {
                settings.push(SettingHere {
                    worker,
                    entry: id.to_string(),
                    name: s.at.trim_start_matches('/').replace('/', "."),
                    value: set.clone(),
                    description: s.description,
                });
            }
        }
    }
    (settings, missed)
}

/// What a JSON schema gives as the default of the value at `at`, a JSON
/// pointer: its own, or the one in the default of an object around it.
fn default_at<'a>(schema: &'a Value, at: &str) -> Option<&'a Value> {
    let named = |part: &'a Value| {
        let name = part["$ref"]
            .as_str()
            .and_then(|name| name.strip_prefix('#'));
        name.map_or(Some(part), |name| schema.pointer(name))
    };
    let (mut part, mut default) = (schema, schema.get("default"));
    for step in at.split('/').skip(1) {
        // One that can be left out is "this or null".
        let either = ["anyOf", "allOf"]
            .iter()
            .filter_map(|key| part[key].as_array());
        let mut forms = std::iter::once(part)
            .chain(either.flatten())
            .filter_map(named);
        part = forms.find_map(|form| form["properties"].get(step))?;
        default = part
            .get("default")
            .or(default.and_then(|all| all.get(step)));
    }
    default
}

/// Names of what the person put into the vault: not what a worker keeps there
/// for itself, and not the environment of this machine.
async fn from_secrets(ask: &dyn Ask) -> Found {
    match secret_names(ask).await {
        Ok(names) => {
            let items = names.iter().map(|name| item(Kind::Secret, name, "secrets"));
            (items.collect(), Vec::new())
        }
        Err(reason) => (Vec::new(), unread("secrets", reason)),
    }
}

pub(super) async fn secret_names(ask: &dyn Ask) -> Result<Vec<String>, &'static str> {
    let answer = ask.ask("secrets::list", json!({})).await?;
    let secrets = rows(&answer, "secrets")?.iter();
    let theirs = secrets.filter(|secret| {
        let in_vault = secret["ref"]
            .as_str()
            .is_some_and(|r| r.starts_with("secret://"));
        in_vault && secret.get("created_by").is_none_or(Value::is_null)
    });
    let names = theirs.filter_map(|secret| secret["name"].as_str());
    Ok(names.map(str::to_string).collect())
}

/// The folders in the person's home, which every project on this machine sees.
/// When a setting points one at the project's folder, it is the project's.
async fn from_folders(cfg: &SkillsConfig) -> Found {
    let (agents, skills) = (
        cfg.resolved_agents_roots(),
        cfg.resolved_agents_skills_roots(),
    );
    let scan = move || {
        let mut items = Vec::new();
        for root in skills.iter().skip(1) {
            for skill in fs_source::scan_agents_skills(root).0 {
                let name = skill.id.trim_end_matches("/index");
                items.push(from_file(Kind::Skill, name, &skill.abs_path));
            }
        }
        for root in agents.iter().skip(1) {
            for agent in fs_source::scan_agents(root).0 {
                items.push(from_file(Kind::Agent, &agent.name, &agent.abs_path));
            }
        }
        items
    };
    match tokio::task::spawn_blocking(scan).await {
        Ok(items) => (items, Vec::new()),
        Err(_) => (Vec::new(), unread("iii-directory", "failed")),
    }
}

fn from_file(kind: Kind, name: &str, path: &Path) -> MineItem {
    let modified = path.metadata().and_then(|meta| meta.modified()).ok();
    let since = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    MineItem {
        updated_at: since.and_then(|since| u64::try_from(since.as_millis()).ok()),
        ..item(kind, name, "iii-directory")
    }
}

#[cfg(test)]
#[path = "mine_tests.rs"]
mod tests;
