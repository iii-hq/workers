//! `directory::mine::list`: what in this iii belongs to the person rather than
//! to a project or to this machine: their standing instructions, memories,
//! skills, agent profiles, settings and the names of their secrets.
//!
//! It answers with names and places, never with contents, and reads only.
//! Settings are the ones on [`SETTINGS`] and no others.

use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{SharedConfig, SkillsConfig};
use crate::fs_source;

pub const LIST_FN: &str = "directory::mine::list";
const TIMEOUT_MS: u64 = 5_000;
/// The rule `memory` writes by itself from what was said in chats.
const LEARNED: &str = "learned";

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
}

/// What a listed setting may hold. Nothing that names a place, a program or
/// an address has a kind here.
#[derive(Debug, Clone, Copy)]
enum Holds {
    YesOrNo,
    Number(u64, u64),
    /// The name of a model, `provider::model`.
    Model,
}

/// A setting that is the person's taste and means the same on every machine.
struct Setting {
    /// Its worker's own name. The worker's `configuration` entry can have
    /// another one, and there is one for each instance.
    entry: &'static str,
    /// JSON pointer.
    at: &'static str,
    holds: Holds,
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
const SETTINGS: &[Setting] = &[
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
    fn fits(self, value: &Value) -> bool {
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
trait Ask: Send + Sync {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str>;
}

struct Engine(Arc<IIIClient>);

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
    let (engine, cfg) = (Arc::new(Engine(iii.clone())), cfg.clone());
    iii.register_function(
        LIST_FN,
        RegisterFunction::new_async(move |_: MineListInput| {
            let (engine, cfg) = (engine.clone(), cfg.clone());
            async move { Ok::<_, Error>(list(engine.as_ref(), &cfg.load()).await) }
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

async fn list(ask: &dyn Ask, cfg: &SkillsConfig) -> MineListOutput {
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
    MineListOutput { items, unread }
}

type Found = (Vec<MineItem>, Vec<Unread>);

fn item(kind: Kind, name: &str, worker: &str) -> MineItem {
    MineItem {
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

/// The bank every chat reads. What a project's own bank has is the project's.
async fn from_memory(ask: &dyn Ask) -> Found {
    let banks = match ask.ask("memory::bank::list", json!({})).await {
        Ok(banks) => banks,
        Err(reason) => return (Vec::new(), unread("memory", reason)),
    };
    let Some(shared) = banks["default_bank"].as_str() else {
        return (Vec::new(), unread("memory", "failed"));
    };
    let mut items = Vec::new();
    let all = banks["banks"].as_array().into_iter().flatten();
    let bank = all.into_iter().find(|bank| bank["name"] == shared);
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
    for rule in rules["rules"].as_array().into_iter().flatten() {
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

/// Those that are not as the worker has them by itself. A worker that never
/// ran here has no entry, and no settings.
async fn from_settings(ask: &dyn Ask) -> Found {
    let all = match ask.ask("configuration::list", json!({})).await {
        Ok(all) => all,
        Err(reason) => return (Vec::new(), unread("configuration", reason)),
    };
    let Some(all) = all["configurations"].as_array() else {
        return (Vec::new(), unread("configuration", "failed"));
    };
    let (mut items, mut missed) = (Vec::new(), Vec::new());
    for listed in SETTINGS.chunk_by(|a, b| a.entry == b.entry) {
        let worker = listed[0].entry;
        // As the console finds a worker's settings page.
        let of_worker = |entry: &&Value| {
            entry["id"] == worker || entry["metadata"]["ui_form"].as_str() == Some(worker)
        };
        for entry in all.iter().filter(of_worker) {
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
                if set.is_some() && set != default_at(&entry["schema"], s.at) {
                    let name = s.at.trim_start_matches('/').replace('/', ".");
                    items.push(MineItem {
                        description: Some(s.description.to_string()),
                        entry: Some(id.to_string()),
                        ..item(Kind::Setting, &name, worker)
                    });
                }
            }
        }
    }
    (items, missed)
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
    let answer = match ask.ask("secrets::list", json!({})).await {
        Ok(answer) => answer,
        Err(reason) => return (Vec::new(), unread("secrets", reason)),
    };
    let secrets = answer["secrets"].as_array().into_iter().flatten();
    let theirs = secrets.filter(|secret| {
        let in_vault = secret["ref"]
            .as_str()
            .is_some_and(|r| r.starts_with("secret://"));
        in_vault && secret.get("created_by").is_none_or(Value::is_null)
    });
    let names = theirs.filter_map(|secret| secret["name"].as_str());
    let items = names.map(|name| item(Kind::Secret, name, "secrets"));
    (items.collect(), Vec::new())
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
