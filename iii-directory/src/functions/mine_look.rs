//! `directory::mine::save` and `::look`: the person's setup into a file, and
//! what a file would change here. Neither writes anything on this machine.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use age::secrecy::SecretString;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::mine::{Ask, Engine, Holds, SETTINGS, rows, settings_here};
use super::mine_file::{
    Item, LARGEST_ITEM, SkillFile, is_hidden, is_plain_path, line_with_secret, open, seal,
};
use crate::config::{SharedConfig, SkillsConfig};
use crate::fs_source;

pub const SAVE_FN: &str = "directory::mine::save";
pub const LOOK_FN: &str = "directory::mine::look";
/// What `memory` answers at most at once.
const PAGE: usize = 500;
const MEMORY: &str = "memory";
const MOST_SKILL_FILES: usize = 200;

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// The ids of what comes along, as `directory::mine::list` names them.
    pub ids: Vec<String>,
    /// Settings the console keeps in the browser, which no worker can read.
    #[serde(default)]
    pub browser_settings: BTreeMap<String, String>,
    /// At least 12 characters. Kept nowhere: without it the file is worthless.
    pub password: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SaveOutput {
    /// The encrypted file, in base64.
    pub file: String,
    pub items: usize,
    /// What did not come along, and why, in one sentence each.
    pub left_out: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct LookInput {
    /// The file, in base64.
    pub file: String,
    pub password: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LookOutput {
    /// Milliseconds since epoch.
    pub made_at: u64,
    pub rows: Vec<Row>,
    /// What is in the file and can't be taken, and why, in one sentence each.
    pub left_out: Vec<String>,
    /// Stands for this answer, whole: `directory::mine::take` wants it back and
    /// writes nothing when the file or what is here differs by then.
    pub sum: String,
}

/// One item of a file beside what is here.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Row {
    pub id: String,
    pub kind: &'static str,
    pub name: String,
    pub state: State,
    /// Its texts in the file, whole, by their place in a skill's folder.
    pub theirs: BTreeMap<String, String>,
    /// The same here. Empty when there is none.
    pub here: BTreeMap<String, String>,
    /// Characters that can't be seen, or that turn the reading direction.
    pub hidden_characters: bool,
    /// Files of a skill that are programs. Nothing runs by itself, but an
    /// agent with the skill can start them.
    pub programs: Vec<String>,
    /// Whether the page may tick it by itself.
    pub harmless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    New,
    Same,
    /// Something else is here under this name.
    Differs,
    /// A secret by name only: there is nothing to take.
    OnlyNamed,
}

pub fn register(iii: &Arc<IIIClient>, cfg: &SharedConfig) {
    let refused = |why: String| Error::Handler(why);
    let metadata = || json!({ "internal": true, "trace_hidden": true });
    let (engine, live) = (Arc::new(Engine(iii.clone())), cfg.clone());
    iii.register_function(
        SAVE_FN,
        RegisterFunction::new_async(move |Quiet(input): Quiet<SaveInput>| {
            let (engine, cfg) = (engine.clone(), live.clone());
            async move {
                let now = chrono::Utc::now().timestamp_millis().unsigned_abs();
                save(engine.as_ref(), &cfg.load(), input, now)
                    .await
                    .map_err(refused)
            }
        })
        .description(
            "For the person's own page: what they ticked on \"My setup\", in a file encrypted \
             with their password. `left_out` names what did not come along, such as a text that \
             looks as if it held a key. The password is kept nowhere.",
        )
        .observable(false)
        .metadata(metadata()),
    );
    let (engine, live) = (Arc::new(Engine(iii.clone())), cfg.clone());
    iii.register_function(
        LOOK_FN,
        RegisterFunction::new_async(move |Quiet(input): Quiet<LookInput>| {
            let (engine, cfg) = (engine.clone(), live.clone());
            async move {
                let looked = look(engine.as_ref(), &cfg.load(), input).await;
                looked.map(|looked| looked.output).map_err(refused)
            }
        })
        .description(
            "For the person's own page: what a file of `directory::mine::save` would change here, \
             each item whole, beside what is here now. Writes nothing.",
        )
        .observable(false)
        .metadata(metadata()),
    );
}

/// Everything of the person's on this machine, whole. The second part names
/// what could not be read, in one sentence each.
pub async fn everything(ask: &dyn Ask, cfg: &SkillsConfig) -> (Vec<Item>, Vec<String>) {
    let (mut items, mut missed) = from_memory(ask).await;
    let (settings, unread) = settings_here(ask).await;
    items.extend(settings.into_iter().map(|found| Item::Setting {
        worker: found.worker.to_string(),
        name: found.name,
        value: found.value,
    }));
    missed.extend(
        unread
            .iter()
            .map(|u| format!("{} did not answer.", u.worker)),
    );
    match super::mine::secret_names(ask).await {
        Ok(names) => items.extend(names.into_iter().map(|name| Item::Secret { name })),
        Err("not_installed") => {}
        // No reason to stop a look: nothing is compared with them.
        Err(_) => missed.push("The names of your secrets can't be read.".into()),
    }
    let (agents, skills) = (
        cfg.resolved_agents_roots(),
        cfg.resolved_agents_skills_roots(),
    );
    let read = move || {
        let (mut items, mut missed) = (Vec::new(), Vec::new());
        for root in skills.iter().skip(1) {
            for skill in fs_source::scan_agents_skills(root).0 {
                let name = skill.id.trim_end_matches("/index").to_string();
                let folder = skill.abs_path.parent().unwrap_or(root);
                match skill_files(folder) {
                    Ok(files) => items.push(Item::Skill { name, files }),
                    Err(why) => missed.push(format!("The skill {name} {why}.")),
                }
            }
        }
        for root in agents.iter().skip(1) {
            for agent in fs_source::scan_agents(root).0 {
                match text_of(&agent.abs_path) {
                    Ok(text) => items.push(Item::Agent {
                        name: agent.name,
                        text,
                    }),
                    Err(why) => missed.push(format!("The agent {} {why}.", agent.name)),
                }
            }
        }
        (items, missed)
    };
    match tokio::task::spawn_blocking(read).await {
        Ok((found, why)) => {
            items.extend(found);
            missed.extend(why);
        }
        Err(_) => missed.push("The skills and agents could not be read.".into()),
    }
    // Two instances of a worker have the same settings: the first one counts.
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.id()));
    (items, missed)
}

async fn from_memory(ask: &dyn Ask) -> (Vec<Item>, Vec<String>) {
    let silent = || vec!["memory did not answer.".to_string()];
    let banks = match ask.ask("memory::bank::list", json!({})).await {
        Ok(banks) => banks,
        Err("not_installed") => return Default::default(),
        Err(_) => return (Vec::new(), silent()),
    };
    let (Some(shared), Ok(all)) = (banks["default_bank"].as_str(), rows(&banks, "banks")) else {
        return (Vec::new(), silent());
    };
    // Asking for one that is not there could make it.
    if !all.iter().any(|bank| bank["name"] == shared) {
        return Default::default();
    }
    let (mut items, mut missed) = (Vec::new(), Vec::new());
    let rules = ask
        .ask("memory::rule::list", json!({ "bank": shared }))
        .await;
    match rules
        .as_ref()
        .map_err(|e| *e)
        .and_then(|r| rows(r, "rules"))
    {
        Ok(rules) => {
            for rule in rules {
                let (Some(name), Some(text)) = (rule["name"].as_str(), rule["content"].as_str())
                else {
                    continue;
                };
                let text = text.to_string();
                items.push(match name {
                    super::mine::LEARNED => Item::LearnedInstructions { text },
                    _ => Item::Instruction {
                        name: name.into(),
                        text,
                    },
                });
            }
        }
        Err(_) => missed.extend(silent()),
    }
    for page in 0.. {
        let request = json!({ "bank": shared, "limit": PAGE, "offset": page * PAGE });
        let Ok(answer) = ask.ask("memory::list", request).await else {
            missed.extend(silent());
            break;
        };
        let Ok(memories) = rows(&answer, "memories") else {
            missed.extend(silent());
            break;
        };
        let texts = memories.iter().filter_map(|memory| memory["text"].as_str());
        items.extend(texts.map(|text| Item::Memory { text: text.into() }));
        if memories.len() < PAGE {
            break;
        }
    }
    (items, missed)
}

/// Every file of a skill, or why it can't come along, after "The skill x".
fn skill_files(folder: &Path) -> Result<Vec<SkillFile>, String> {
    // Somebody links whole skills in from elsewhere: those are not looked into.
    if folder
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_symlink())
    {
        return Err("is a link to another folder".into());
    }
    let mut files = Vec::new();
    let mut size = 0;
    for entry in walkdir(folder)? {
        let below = entry.strip_prefix(folder).unwrap_or(&entry);
        let path: Vec<_> = below.iter().map(|part| part.to_string_lossy()).collect();
        let path = path.join("/");
        if !is_plain_path(&path) {
            return Err(format!("has a file that can't come along: {path:?}"));
        }
        let text = text_of(&entry).map_err(|why| format!("has a file that {why}: {path:?}"))?;
        size += path.len() + text.len();
        files.push(SkillFile { path, text });
        if size > LARGEST_ITEM || files.len() > MOST_SKILL_FILES {
            return Err("is too large".into());
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn walkdir(folder: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let (mut folders, mut files) = (vec![folder.to_path_buf()], Vec::new());
    while let Some(next) = folders.pop() {
        let entries = fs::read_dir(&next).map_err(|_| "can't be read".to_string())?;
        for entry in entries {
            let entry = entry.map_err(|_| "can't be read".to_string())?;
            // Of the entry itself: a link is none of the two.
            let kind = entry.file_type().map_err(|_| "can't be read".to_string())?;
            // What a Mac's Finder leaves in every folder.
            if entry.file_name() == ".DS_Store" {
                continue;
            }
            match (kind.is_dir(), kind.is_file()) {
                (true, _) => folders.push(entry.path()),
                (_, true) => files.push(entry.path()),
                _ => return Err("has a link in it".into()),
            }
            if folders.len() + files.len() > 4 * MOST_SKILL_FILES {
                return Err("is too large".into());
            }
        }
    }
    Ok(files)
}

fn text_of(file: &Path) -> Result<String, String> {
    let opened = fs::File::open(file).map_err(|_| "can't be read".to_string())?;
    let mut text = Vec::new();
    let read = opened.take(LARGEST_ITEM as u64 + 1).read_to_end(&mut text);
    read.map_err(|_| "can't be read".to_string())?;
    if text.len() > LARGEST_ITEM {
        return Err("is too large".into());
    }
    String::from_utf8(text).map_err(|_| "is no text".into())
}

pub async fn save(
    ask: &dyn Ask,
    cfg: &SkillsConfig,
    input: SaveInput,
    now: u64,
) -> Result<SaveOutput, String> {
    let password = SecretString::from(input.password);
    let wanted: HashSet<_> = input.ids.iter().map(String::as_str).collect();
    let all_memories = wanted.contains("memories");
    let (mut here, mut left_out) = everything(ask, cfg).await;
    here.retain(|item| match item {
        // One tick for all of them: nobody reads through hundreds.
        Item::Memory { .. } => all_memories,
        item => wanted.contains(item.id().as_str()),
    });
    let browser = input.browser_settings.into_iter();
    here.extend(browser.map(|(key, value)| Item::BrowserSetting { key, value }));
    let mut items = Vec::new();
    for item in here {
        let secret = item
            .texts()
            .into_iter()
            .find_map(|(place, text)| line_with_secret(text).map(|line| (place.to_string(), line)));
        match secret {
            // Never the line itself.
            Some((place, line)) => {
                let place = if place.is_empty() {
                    String::new()
                } else {
                    format!(" of {place}")
                };
                left_out.push(format!(
                    "{} looks as if it held a key or a password, in line {line}{place}.",
                    item.named()
                ));
            }
            None => items.push(item),
        }
    }
    if items.is_empty() {
        return Err("Nothing was chosen that can come along.".into());
    }
    let count = items.len();
    let sealed = tokio::task::spawn_blocking(move || seal(&items, now, password)).await;
    let file = sealed.map_err(|_| "The file could not be made.".to_string())??;
    Ok(SaveOutput {
        file: STANDARD.encode(file),
        items: count,
        left_out,
    })
}

/// An opened file and what [`look`] says of it.
pub struct Looked {
    pub items: Vec<Item>,
    pub here: BTreeMap<String, Item>,
    pub output: LookOutput,
}

pub async fn look(ask: &dyn Ask, cfg: &SkillsConfig, input: LookInput) -> Result<Looked, String> {
    let password = SecretString::from(input.password);
    // base64 is a third longer; measured before it is unpacked.
    if input.file.len() > super::mine_file::LARGEST_FILE / 3 * 4 + 4 {
        return Err("This file is too large.".into());
    }
    let file = STANDARD
        .decode(input.file)
        .map_err(|_| "This is not a file.".to_string())?;
    let digest = Sha256::digest(&file);
    let opened = tokio::task::spawn_blocking(move || open(&file, password)).await;
    let mut setup = opened.map_err(|_| "The file could not be opened.".to_string())??;

    let (here, missed) = everything(ask, cfg).await;
    if let Some(why) = silent(&missed) {
        // Everything would look new, and what is here could be written over.
        return Err(why);
    }
    let here: BTreeMap<_, _> = here.into_iter().map(|item| (item.id(), item)).collect();
    let models = models(ask, &setup.items).await;
    let workers = super::mine::workers_with_settings(ask).await;
    let banks = ask.ask("memory::bank::list", json!({})).await;
    let has_memory = !matches!(banks, Err("not_installed"));
    let mut kept = Vec::new();
    for item in std::mem::take(&mut setup.items) {
        let why = misfit(&item, &models, &workers, has_memory).or_else(|| {
            let known = here.contains_key(&item.id());
            (!known).then(|| in_the_way(&item, cfg, &missed)).flatten()
        });
        match why {
            Some(why) => setup.left_out.push(format!("{} {why}.", item.named())),
            None => kept.push(item),
        }
    }
    setup.items = kept;
    let rows: Vec<_> = setup
        .items
        .iter()
        .map(|item| row(item, here.get(&item.id())))
        .collect();
    let mut sum = Sha256::new_with_prefix(digest);
    sum.update(serde_json::to_vec(&rows).map_err(|_| "The file could not be read.")?);
    let output = LookOutput {
        made_at: setup.made_at,
        rows,
        left_out: setup.left_out.clone(),
        sum: format!("{:x}", sum.finalize()),
    };
    Ok(Looked {
        items: setup.items,
        here,
        output,
    })
}

/// A worker that did not answer, out of what [`everything`] missed.
pub fn silent(missed: &[String]) -> Option<String> {
    let why = missed.iter().find(|why| why.ends_with("did not answer."))?;
    Some(format!("{why} Try again when it runs."))
}

/// Why a skill or an agent can't be shown beside what is here, after its name:
/// something has its place already that [`everything`] could not read, and
/// `missed` may say why. Shown as new, its files would go in between.
fn in_the_way(item: &Item, cfg: &SkillsConfig, missed: &[String]) -> Option<String> {
    let own = |roots: Vec<std::path::PathBuf>| roots.into_iter().nth(1);
    let place = match item {
        Item::Skill { name, .. } => own(cfg.resolved_agents_skills_roots())?.join(name),
        Item::Agent { name, .. } => own(cfg.resolved_agents_roots())?.join(format!("{name}.md")),
        _ => return None,
    };
    // Of the place itself: a link that leads nowhere is in the way too.
    if matches!(place.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    let start = format!("{} ", item.named());
    let why = missed.iter().find_map(|why| why.strip_prefix(&start));
    let why = why.map_or("can't be read", |why| why.strip_suffix('.').unwrap_or(why));
    Some(format!("is here already and can't be compared: it {why}"))
}

/// Why a setting of a file is none here, after its name. The list and what each
/// may hold are this iii's own, whatever the file says.
fn misfit(
    item: &Item,
    models: &HashSet<String>,
    workers: &HashSet<String>,
    has_memory: bool,
) -> Option<String> {
    let needs = |worker: &str| Some(format!("needs the worker {worker}, which isn't here"));
    let (worker, name, value) = match item {
        Item::Setting {
            worker,
            name,
            value,
        } => (worker, name, value),
        Item::Instruction { .. } | Item::LearnedInstructions { .. } | Item::Memory { .. }
            if !has_memory =>
        {
            return needs(MEMORY);
        }
        _ => return None,
    };
    let at = format!("/{}", name.replace('.', "/"));
    let listed = SETTINGS.iter().find(|s| s.entry == worker && s.at == at);
    let Some(listed) = listed else {
        return Some("is not a setting that can be taken along".into());
    };
    if !listed.holds.fits(value) {
        return Some("has a value it can't have".into());
    }
    if !workers.contains(worker) {
        return needs(worker);
    }
    let model = value
        .as_str()
        .filter(|_| matches!(listed.holds, Holds::Model));
    model
        .is_some_and(|model| !models.contains(model))
        .then(|| "names a model that isn't here".into())
}

/// The models of this iii, `provider::model`. Asked only when a file has one.
async fn models(ask: &dyn Ask, items: &[Item]) -> HashSet<String> {
    let wanted = |item: &Item| matches!(item, Item::Setting { value, .. } if value.is_string());
    if !items.iter().any(wanted) {
        return HashSet::new();
    }
    let answer = ask
        .ask("router::models::list", json!({}))
        .await
        .unwrap_or(Value::Null);
    let models = answer["models"].as_array().into_iter().flatten();
    let name = |model: &Value| {
        Some(format!(
            "{}::{}",
            model["provider"].as_str()?,
            model["id"].as_str()?
        ))
    };
    models.filter_map(name).collect()
}

fn row(item: &Item, here: Option<&Item>) -> Row {
    let texts = |item: &Item| -> BTreeMap<String, String> {
        match item {
            Item::Setting { value, .. } => BTreeMap::from([(String::new(), value.to_string())]),
            item => {
                let texts = item.texts().into_iter();
                texts
                    .map(|(place, text)| (place.to_string(), text.to_string()))
                    .collect()
            }
        }
    };
    let (kind, name) = item.kind_and_name();
    let theirs = texts(item);
    let here = here.map(texts).unwrap_or_default();
    let state = match item {
        Item::Secret { .. } => State::OnlyNamed,
        // The page compares these itself: no worker sees the browser's.
        _ if here.is_empty() => State::New,
        _ if here == theirs => State::Same,
        _ => State::Differs,
    };
    let mut seen = theirs
        .iter()
        .flat_map(|(place, text)| place.chars().chain(text.chars()));
    let is_program = |(place, text): (&String, &String)| {
        let end = place
            .rsplit_once('.')
            .map(|(_, end)| end.to_ascii_lowercase());
        let plain = matches!(
            end.as_deref(),
            Some("md" | "txt" | "json" | "yaml" | "yml" | "csv")
        );
        (!place.is_empty() && (!plain || text.starts_with("#!"))).then(|| place.clone())
    };
    Row {
        id: item.id(),
        kind,
        name,
        state,
        hidden_characters: seen.any(is_hidden),
        programs: theirs.iter().filter_map(is_program).collect(),
        // What steers agents, or says something about somebody, only by hand.
        harmless: matches!(item, Item::Setting { .. } | Item::BrowserSetting { .. })
            && state != State::Differs,
        theirs,
        here,
    }
}

#[cfg(test)]
#[path = "mine_look_tests.rs"]
mod tests;
