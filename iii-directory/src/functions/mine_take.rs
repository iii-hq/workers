//! `directory::mine::take` and `::back`: what the person ticked from a setup
//! file becomes theirs here, and the way back.
//!
//! It writes exactly what [`look`](super::mine_look::look) showed, or nothing.
//! Each place is written only while it still holds what was shown. Nothing is
//! deleted because a file does not have it, nothing is installed or started,
//! and no text goes to a model.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use opentelemetry::trace::TraceContextExt;
use opentelemetry::{Context, KeyValue};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::mine::{Ask, Engine, LEARNED, entry_of};
use super::mine_file::{Item, SkillFile};
use super::mine_look::{LookInput, Looked, everything, look, silent};
use crate::config::{SharedConfig, SkillsConfig};
use crate::kits::claude::{remove_file, replace_file};

pub const TAKE_FN: &str = "directory::mine::take";
pub const BACK_FN: &str = "directory::mine::back";
const CHANGED: &str = "was changed here in the meantime, so it stays as it is";

#[derive(Deserialize, JsonSchema)]
pub struct TakeInput {
    /// The file, in base64.
    pub file: String,
    pub password: String,
    /// The `id`s of the rows the person ticked.
    pub ids: Vec<String>,
    /// The `sum` of the `directory::mine::look` the person saw.
    pub sum: String,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct TakeOutput {
    /// How many items were written.
    pub taken: usize,
    /// What was not, and why, in one sentence each.
    pub left: Vec<String>,
    /// What `directory::mine::back` takes to undo it. None when nothing was
    /// written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub way_back: Option<String>,
}

/// That the last file can be taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WayBack {
    pub id: String,
    /// When it was taken over, in milliseconds since epoch.
    pub at: u64,
}

/// Whether there is something to take back on this machine.
pub fn way_back() -> Option<WayBack> {
    let kept = fs::read(before_file()).ok()?;
    let Taken { id, at, items } = serde_json::from_slice(&kept).ok()?;
    (!items.is_empty()).then_some(WayBack { id, at })
}

fn before_file() -> PathBuf {
    PathBuf::from(iii_worker_paths::default_path("data/my-setup-before.json"))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BackInput {
    /// The `way_back` the person saw: a later file is not undone by mistake.
    pub id: String,
}

/// What the last file changed, on this machine only.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Taken {
    id: String,
    at: u64,
    items: Vec<Change>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Change {
    /// What was here. None: nothing was.
    before: Option<Item>,
    after: Item,
    /// A memory that was made for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<String>,
}

/// Where things of the person's are written.
struct Places {
    skills: PathBuf,
    agents: PathBuf,
    /// The way back.
    before: PathBuf,
}

impl Places {
    fn of(cfg: &SkillsConfig) -> Option<Self> {
        // One root only: the project's folder and the person's are the same,
        // and what is the project's is not written.
        Some(Self {
            skills: cfg.resolved_agents_skills_roots().into_iter().nth(1)?,
            agents: cfg.resolved_agents_roots().into_iter().nth(1)?,
            before: before_file(),
        })
    }
}

pub fn register(iii: &Arc<IIIClient>, cfg: &SharedConfig) {
    // Not hidden in the traces: they change what every agent is told.
    let metadata = || json!({ "internal": true });
    // One at a time: both write the same places and the same way back.
    let one = Arc::new(tokio::sync::Mutex::new(()));
    let (engine, live, lock) = (Arc::new(Engine(iii.clone())), cfg.clone(), one.clone());
    iii.register_function(
        TAKE_FN,
        RegisterFunction::new_async(move |Quiet(input): Quiet<TakeInput>| {
            let (engine, cfg, lock) = (engine.clone(), live.clone(), lock.clone());
            async move {
                let _one = lock.lock().await;
                let cfg = cfg.load();
                let places = Places::of(&cfg).ok_or_else(no_places)?;
                let taken = take(engine.as_ref(), &cfg, &places, input, chrono::Utc::now()).await;
                taken.map_err(Error::Handler)
            }
        })
        .description(
            "For the person's own page: writes what they ticked from a setup file. `sum` is the \
             one of the `directory::mine::look` they saw: when the file or what is here differs \
             by now, nothing is written. `directory::mine::back` takes it back.",
        )
        .observable(false)
        .metadata(metadata()),
    );
    let (engine, live) = (Arc::new(Engine(iii.clone())), cfg.clone());
    iii.register_function(
        BACK_FN,
        RegisterFunction::new_async(move |input: BackInput| {
            let (engine, cfg, lock) = (engine.clone(), live.clone(), one.clone());
            async move {
                let _one = lock.lock().await;
                let cfg = cfg.load();
                let places = Places::of(&cfg).ok_or_else(no_places)?;
                back(engine.as_ref(), &cfg, &places, &input.id)
                    .await
                    .map_err(Error::Handler)
            }
        })
        .description(
            "For the person's own page: takes back what the last `directory::mine::take` wrote, \
             and deletes what it brought anew. What was changed since stays, and `left` names it.",
        )
        .observable(false)
        .metadata(metadata()),
    );
}

fn no_places() -> Error {
    Error::Handler(
        "The folders for your own skills and agents are the project's here, so nothing can be \
         taken over."
            .into(),
    )
}

async fn take(
    ask: &dyn Ask,
    cfg: &SkillsConfig,
    places: &Places,
    input: TakeInput,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<TakeOutput, String> {
    let file = LookInput {
        file: input.file,
        password: input.password,
    };
    let Looked {
        items,
        here,
        output,
    } = look(ask, cfg, file).await?;
    if output.sum != input.sum {
        return Err("Something has changed since you looked. Look at the file again.".into());
    }
    let ticked: HashSet<_> = input.ids.iter().map(String::as_str).collect();
    let today = now.format("%Y-%m-%d").to_string();
    let mut taken = Taken {
        id: uuid::Uuid::new_v4().to_string(),
        at: now.timestamp_millis().unsigned_abs(),
        items: Vec::new(),
    };
    let (mut done, mut left, mut not_done) = (0, Vec::new(), Vec::new());
    for item in items {
        let id = item.id();
        let before = here.get(&id).cloned();
        // The page sets the browser's settings itself, and of a secret there is
        // only the name.
        let is_ours = !matches!(item, Item::BrowserSetting { .. } | Item::Secret { .. });
        if !ticked.contains(id.as_str()) || !is_ours || before.as_ref() == Some(&item) {
            continue;
        }
        // On the disk before the change is: a worker that is stopped in between
        // can take back what it did, and finds the rest unchanged.
        taken.items.push(Change {
            before,
            after: item,
            memory: None,
        });
        keep(&places.before, &taken)?;
        let change = taken.items.last_mut().expect("just pushed");
        match write(
            ask,
            places,
            change.before.as_ref(),
            Some(&change.after),
            &today,
        )
        .await
        {
            Ok(memory) => {
                change.memory = memory;
                done += 1;
            }
            Err(why) => {
                left.push(format!("{} {why}.", change.after.named()));
                not_done.push(change.after.clone());
                // A skill can have some of its files by now: the way back keeps it.
                if !matches!(change.after, Item::Skill { .. }) {
                    taken.items.pop();
                }
            }
        }
        keep(&places.before, &taken)?;
    }
    on_record(
        // A skill that was written in part is among both.
        taken.items.iter().map(|change| &change.after),
        &not_done,
    );
    let way_back = (!taken.items.is_empty()).then_some(taken.id);
    Ok(TakeOutput {
        taken: done,
        left,
        way_back,
    })
}

async fn back(
    ask: &dyn Ask,
    cfg: &SkillsConfig,
    places: &Places,
    id: &str,
) -> Result<TakeOutput, String> {
    let kept = fs::read(&places.before).map_err(|_| "There is nothing to take back.")?;
    let mut taken: Taken =
        serde_json::from_slice(&kept).map_err(|_| "What was here before can't be read.")?;
    if taken.id != id {
        return Err("Another file was taken over since. Open this page again.".into());
    }
    let (now, unread) = everything(ask, cfg).await;
    if let Some(why) = silent(&unread) {
        // What it keeps would look gone, and its way back would be lost.
        return Err(why);
    }
    let now: BTreeMap<_, _> = now.into_iter().map(|item| (item.id(), item)).collect();
    let mut output = TakeOutput::default();
    let (mut undone, mut not_undone) = (Vec::new(), Vec::new());
    // The last one first.
    while let Some(change) = taken.items.last().cloned() {
        let place = change.after.id();
        let done = match (&change.after, &change.memory) {
            (Item::Memory { text }, Some(memory)) => forget(ask, memory, text).await,
            // It was there already, under the same words.
            (Item::Memory { .. }, None) => Ok(()),
            (Item::Skill { .. }, _) => skill_back(places, &change),
            _ if now.get(&place) == change.before.as_ref() => Ok(()),
            _ if now.get(&place) != Some(&change.after) => Err(CHANGED.to_string()),
            _ => {
                let (from, to) = (Some(&change.after), change.before.as_ref());
                write(ask, places, from, to, "").await.map(|_| ())
            }
        };
        match done {
            Ok(()) => {
                output.taken += 1;
                undone.push(change.after);
            }
            Err(why) => {
                output.left.push(format!("{} {why}.", change.after.named()));
                not_undone.push(change.after);
            }
        }
        taken.items.pop();
        keep(&places.before, &taken)?;
    }
    on_record(&undone, &not_undone);
    let _ = fs::remove_file(&places.before);
    Ok(output)
}

/// Leaves in the trace of the call which items changed and which did not.
fn on_record<'a>(
    changed: impl IntoIterator<Item = &'a Item>,
    left: impl IntoIterator<Item = &'a Item>,
) {
    let context = Context::current();
    let on_call = |key, items| context.span().set_attribute(KeyValue::new(key, items));
    on_call("iii_directory.mine.changed", kinds_and_names(changed));
    on_call("iii_directory.mine.left", kinds_and_names(left));
}

/// Never a text: of memories, which have no name, only how many.
fn kinds_and_names<'a>(items: impl IntoIterator<Item = &'a Item>) -> String {
    let (memories, others): (Vec<_>, Vec<_>) = items
        .into_iter()
        .partition(|item| matches!(item, Item::Memory { .. }));
    let mut names: Vec<_> = others.into_iter().map(Item::id).collect();
    if !memories.is_empty() {
        names.push(format!("memories: {}", memories.len()));
    }
    names.join(", ")
}

/// Makes `from`, which is here now, into `to`. Neither has to be there. The
/// error goes on after the item's name. Gives the id of a new memory.
async fn write(
    ask: &dyn Ask,
    places: &Places,
    from: Option<&Item>,
    to: Option<&Item>,
    today: &str,
) -> Result<Option<String>, String> {
    let Some(item) = to.or(from) else {
        return Ok(None);
    };
    let text = |item: Option<&Item>| {
        let texts = item.map(Item::texts).unwrap_or_default();
        texts.first().map(|(_, text)| text.to_string())
    };
    match item {
        Item::Instruction { .. } | Item::LearnedInstructions { .. } => {
            let name = match item {
                Item::Instruction { name, .. } => name,
                _ => LEARNED,
            };
            // Empty: `memory` deletes it, or wants that there is none.
            let (expected, content) =
                (text(from).unwrap_or_default(), text(to).unwrap_or_default());
            let rule = json!({
                "bank": bank(ask).await?, "name": name, "content": content, "expected": expected,
            });
            ask.ask("memory::rule::set", rule)
                .await
                .map_err(|_| refused("memory"))?;
        }
        Item::Memory { text } => {
            let memory = json!({
                "bank": bank(ask).await?, "text": text, "tags": [format!("from-file-{today}")],
            });
            let saved = ask
                .ask("memory::save", memory)
                .await
                .map_err(|_| refused("memory"))?;
            let made = saved["created"].as_bool() == Some(true);
            let id = saved["memory"]["id"].as_str().filter(|_| made);
            return Ok(id.map(str::to_string));
        }
        Item::Setting { worker, name, .. } => {
            let value = |item: Option<&Item>| match item {
                Some(Item::Setting { value, .. }) => Some(value.clone()),
                _ => None,
            };
            set(ask, worker, name, value(from), value(to)).await?;
        }
        Item::Skill { name, files } => {
            let here = match from {
                Some(Item::Skill { files, .. }) => files.as_slice(),
                _ => &[],
            };
            for file in files {
                let old = here.iter().find(|old| old.path == file.path);
                let (old, new) = (old.map(|old| old.text.as_str()), Some(file.text.as_str()));
                put(
                    &places.skills,
                    &places.skills.join(name).join(&file.path),
                    old,
                    new,
                )?;
            }
        }
        Item::Agent { name, .. } => {
            let place = places.agents.join(format!("{name}.md"));
            put(
                &places.agents,
                &place,
                text(from).as_deref(),
                text(to).as_deref(),
            )?;
        }
        Item::BrowserSetting { .. } | Item::Secret { .. } => {}
    }
    Ok(None)
}

fn refused(worker: &str) -> String {
    format!("was refused by {worker}, or {CHANGED}")
}

/// One file, only while it holds `old`; none stands for no file.
fn put(root: &Path, place: &Path, old: Option<&str>, new: Option<&str>) -> Result<(), String> {
    if old == new {
        return Ok(());
    }
    // The error of these names paths of this machine, which is fine: the person
    // sits at it.
    let sha = old.map(|text| format!("{:x}", Sha256::digest(text)));
    let failed = |why: String| format!("could not be written: {why}");
    match (new, sha) {
        (Some(new), sha) => {
            match replace_file(root, place, new.as_bytes(), sha.as_deref()).map_err(failed)? {
                true => Ok(()),
                false => Err(CHANGED.into()),
            }
        }
        (None, _) => {
            if fs::read_to_string(place).ok().as_deref() != old {
                return Err(CHANGED.into());
            }
            remove_file(root, place).map_err(failed)
        }
    }
}

/// Each file that still is as it was taken gets its old text, or goes.
fn skill_back(places: &Places, change: &Change) -> Result<(), String> {
    let Item::Skill { name, files } = &change.after else {
        return Ok(());
    };
    let before: &[SkillFile] = match &change.before {
        Some(Item::Skill { files, .. }) => files,
        _ => &[],
    };
    let folder = places.skills.join(name);
    let mut changed = false;
    for file in files {
        let old = before.iter().find(|old| old.path == file.path);
        let (old, place) = (old.map(|old| old.text.as_str()), folder.join(&file.path));
        // One that was not written any more is as before.
        if fs::read_to_string(&place).ok().as_deref() != old {
            changed |= put(&places.skills, &place, Some(&file.text), old).is_err();
        }
        // Folders it brought along; one with something in it stays.
        let mut above = place.parent();
        while let Some(dir) = above.filter(|dir| dir.starts_with(&folder)) {
            if fs::remove_dir(dir).is_err() {
                break;
            }
            above = dir.parent();
        }
    }
    if changed {
        Err("has files that were changed since, and they stay".into())
    } else {
        Ok(())
    }
}

async fn bank(ask: &dyn Ask) -> Result<Value, String> {
    let banks = ask.ask("memory::bank::list", json!({})).await;
    let bank = banks
        .map(|banks| banks["default_bank"].clone())
        .unwrap_or_default();
    bank.is_string()
        .then_some(bank)
        .ok_or_else(|| "needs memory, which did not answer".into())
}

/// Deletes a memory the file brought, only while it has the file's words.
async fn forget(ask: &dyn Ask, id: &str, text: &str) -> Result<(), String> {
    let bank = bank(ask).await?;
    let found = ask
        .ask("memory::get", json!({ "bank": bank, "id": id }))
        .await
        .map_err(|_| refused("memory"))?;
    let memory = &found["memory"];
    if !memory["invalid_at"].is_null() {
        // The person deleted it themselves.
        return Ok(());
    }
    if memory["text"] != text {
        return Err(CHANGED.into());
    }
    // Changed right now: `memory` compares once more, and refuses.
    let seen = json!({ "revision": memory["revision"], "text": text });
    let delete = json!({ "bank": bank, "id": id, "expected_memory": seen });
    let gone = ask.ask("memory::delete", delete).await;
    gone.map(|_| ()).map_err(|_| refused("memory"))
}

/// Changes one field of a worker's settings. `to` none: what the worker does
/// without it.
async fn set(
    ask: &dyn Ask,
    worker: &str,
    name: &str,
    from: Option<Value>,
    to: Option<Value>,
) -> Result<(), String> {
    let silent = |_| "can't be set: the settings did not answer".to_string();
    let (entry, default) = entry_of(ask, worker, name).await.map_err(silent)?;
    let got = ask
        .ask("configuration::get", json!({ "id": entry }))
        .await
        .map_err(silent)?;
    let mut value = got["value"].clone();
    let at: Vec<_> = name.split('.').collect();
    let now = value.pointer(&format!("/{}", at.join("/"))).cloned();
    // Without a changed value here it stands at the default, or at none.
    let unchanged = match &from {
        Some(from) => now.as_ref() == Some(from),
        None => now.is_none() || now.as_ref().is_some_and(Value::is_null) || now == default,
    };
    if !unchanged {
        return Err(CHANGED.into());
    }
    let mut part = &mut value;
    let (last, above) = at.split_last().ok_or("has no name")?;
    for step in above {
        if part.is_null() {
            *part = json!({});
        }
        let fields = part
            .as_object_mut()
            .ok_or("has no place in these settings")?;
        part = fields.entry(step.to_string()).or_insert(Value::Null);
    }
    if part.is_null() {
        *part = json!({});
    }
    let fields = part
        .as_object_mut()
        .ok_or("has no place in these settings")?;
    match to.or(default) {
        Some(to) => fields.insert(last.to_string(), to),
        None => fields.remove(*last),
    };
    let request = json!({ "id": entry, "value": value });
    let set = ask.ask("configuration::set", request).await;
    set.map(|_| ())
        .map_err(|_| format!("was refused by the settings of {worker}"))
}

/// For this user alone: it holds what they wrote.
fn keep(place: &Path, taken: &Taken) -> Result<(), String> {
    use std::io::Write;
    let failed = |_| "The way back could not be saved, so nothing more was changed.".to_string();
    let folder = place.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(failed)?;
    // Made with 0600.
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(failed)?;
    let text = serde_json::to_vec(taken).map_err(|_| failed(std::io::ErrorKind::Other.into()))?;
    file.write_all(&text).map_err(failed)?;
    file.as_file().sync_all().map_err(failed)?;
    file.persist(place).map_err(|e| failed(e.error))?;
    Ok(())
}

#[cfg(test)]
#[path = "mine_take_tests.rs"]
mod tests;
