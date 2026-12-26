//! `<ns>::harness::models`: the models of the Chat's picker, as Claude Code
//! itself reports them (`models/ask.rs`), each with its own efforts, and the
//! person's own (`harness.models` in `config.yaml`).
//!
//! The picker never waits for a slow Claude Code: the last good answer is
//! served at once and refreshed behind it, one run at a time. The first run
//! starts with the worker; a list asked for within a second of it waits for
//! that second at most.
//! Without an answer (no `claude`, or one too old to say) it is the fixed
//! list of `catalog.rs`.

mod ask;
pub(crate) mod effort;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::watch;

use crate::cli::catalog;
use crate::cli::config::{Config, PROVIDER, clean_env};
use crate::cli::js;

/// How long Claude Code gets to answer.
const LIMIT: Duration = Duration::from_secs(20);
/// How long an answer is served without asking again.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// How long after a run that failed the next one may start.
const RETRY: Duration = Duration::from_secs(60);
/// How long after the first run started a list still waits for its answer
/// (it takes half a second).
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// A model of the picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Listed {
    /// What `claude --model` takes.
    pub id: String,
    pub name: String,
    /// Empty: it has none to choose.
    pub efforts: Vec<String>,
}

/// What Claude Code said.
#[derive(Debug, Default, PartialEq)]
struct Answer {
    models: Vec<Listed>,
    /// `opus` and the like, with the id each stands for.
    aliases: HashMap<String, String>,
    /// The model it runs when the settings name none.
    default: Option<String>,
}

/// The names Claude Code has for the newest model of each family.
const FAMILIES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

/// An id as the picker lists it: `[1m]` goes when the model has that window
/// anyway, so it is the id conversations and settings already have. On any
/// other model it asks for that window, and stays.
fn listed_id(id: &str) -> String {
    let id = js::trim(id);
    let same = |bare: &String| {
        !id.ends_with("[1m]") || catalog::known_window(bare) == Some(catalog::WINDOW)
    };
    catalog::model_id(id)
        .filter(same)
        .unwrap_or_else(|| id.to_string())
}

/// Claude Code's rows as the picker's: each model once, under its own id and
/// not a family's name, without `default`, which only points at one. `None`
/// when no model is left.
fn read(rows: &[Value]) -> Option<Answer> {
    let text = |row: &Value, key: &str| js::trim(row[key].as_str().unwrap_or_default()).to_string();
    let is_family = |value: &str| FAMILIES.contains(&catalog::bare(value));
    // A family's model can have a row of its own, with a name to show.
    let labels: HashMap<String, String> = rows
        .iter()
        .map(|row| (text(row, "value"), text(row, "displayName")))
        .filter(|(value, label)| !label.is_empty() && !is_family(value))
        .collect();
    let mut answer = Answer::default();
    let mut seen = HashSet::new();
    for row in rows {
        let value = text(row, "value");
        let resolved = listed_id(&text(row, "resolvedModel"));
        if value == "default" {
            answer.default = Some(resolved).filter(|id| !id.is_empty());
            continue;
        }
        if value.is_empty() {
            continue;
        }
        let family = is_family(&value);
        let id = match (family, resolved.is_empty()) {
            (true, false) => resolved.clone(),
            // An older Claude Code does not say which model it is: the
            // family's name runs it.
            (true, true) => value.clone(),
            _ => listed_id(&value),
        };
        if family {
            answer.aliases.insert(value.clone(), id.clone());
        }
        let ids = [&id, &resolved].map(|id| id.to_ascii_lowercase());
        if ids.iter().any(|id| !id.is_empty() && seen.contains(id)) {
            continue;
        }
        seen.extend(ids);
        // "Opus 5.6 · For complex work…": the row itself is called "Opus".
        let described = text(row, "description");
        let versioned = described
            .split_once(" · ")
            .map(|(name, _)| name.to_string())
            .filter(|name| family && name.starts_with(&text(row, "displayName")));
        let name = catalog::known_name(&id)
            .or_else(|| labels.get(&id).or_else(|| labels.get(&value)).cloned())
            .or(versioned)
            .unwrap_or_else(|| id.clone());
        let efforts = if row["supportsEffort"] == true {
            js::array(row.get("supportedEffortLevels"))
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        answer.models.push(Listed { id, name, efforts });
    }
    (!answer.models.is_empty()).then_some(answer)
}

// ---------------------------------------------------------------------------
// The answer kept

#[derive(Default, Clone)]
struct State {
    answer: Option<Arc<Answer>>,
    /// Runs that answered or gave up.
    runs: u64,
}

/// What is kept of one config folder and `claude`.
#[derive(Default)]
struct Kept {
    state: watch::Sender<State>,
    pending: bool,
    started: Option<Instant>,
    /// Not to be asked again before.
    next: Option<Instant>,
}

type Key = (PathBuf, PathBuf);

static KEPT: LazyLock<Mutex<HashMap<Key, Kept>>> = LazyLock::new(Default::default);

fn key(config: &Config) -> Key {
    (config.config_dir.clone(), config.claude_bin.clone())
}

fn with_kept<T>(key: &Key, f: impl FnOnce(&mut Kept) -> T) -> T {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    f(kept.entry(key.clone()).or_default())
}

/// What a run ended with; a failed one keeps the last good answer.
fn keep(key: &Key, answer: Option<Answer>) {
    with_kept(key, |k| {
        let fresh = if answer.is_some() { FRESH } else { RETRY };
        k.next = Some(Instant::now() + fresh);
        k.state.send_modify(|s| {
            s.runs += 1;
            if let Some(answer) = answer {
                s.answer = Some(Arc::new(answer));
            }
        });
    });
}

/// The run in progress; however it ends, another may start then.
struct Run(Key);

impl Drop for Run {
    fn drop(&mut self) {
        with_kept(&self.0, |k| k.pending = false);
    }
}

/// Asks Claude Code again behind the answer kept, when that is old and no
/// run is in progress. Needs a runtime.
pub fn refresh(config: &Config) {
    let key = key(config);
    let start = with_kept(&key, |k| {
        let due = !k.pending && k.next.is_none_or(|next| next <= Instant::now());
        if due {
            k.pending = true;
            k.started = Some(Instant::now());
        }
        due
    });
    if start {
        tokio::spawn(run(Run(key), config.clone()));
    }
}

async fn run(run: Run, config: Config) {
    let key = &run.0;
    let env = clean_env(&config);
    let gateway = ask::gateway(&catalog::settings(&config.config_dir), &env);
    let first = with_kept(key, |k| k.state.borrow().answer.is_none());
    // The gateway's models come in the run after the one that found them, so
    // the first answer is followed by a second.
    let runs = if first && gateway.is_some() { 2 } else { 1 };
    for _ in 0..runs {
        let asked = ask::ask(&config.claude_bin, &env, gateway.as_ref(), LIMIT).await;
        let (answer, running) = match asked {
            Some((rows, running)) => (read(&rows), Some(running)),
            None => (None, None),
        };
        let failed = answer.is_none();
        keep(key, answer);
        if let Some(running) = running {
            let more = gateway.as_ref().map_or(Duration::ZERO, |g| g.takes);
            running.end_after(more).await;
        }
        if failed {
            tracing::warn!(claude = %config.claude_bin.display(), "Claude Code did not list its models; the picker keeps the last list, or the fixed one");
            return;
        }
    }
}

/// The last good answer, if any. Never asks.
fn kept(config: &Config) -> Option<Arc<Answer>> {
    with_kept(&key(config), |k| k.state.borrow().answer.clone())
}

// ---------------------------------------------------------------------------
// The list

/// The person's own models over `listed`: one with the id of a listed model
/// takes its place, and what it leaves out stays as listed; the others come
/// after them.
fn with_own(mut listed: Vec<Listed>, config: &Config, answer: Option<&Answer>) -> Vec<Listed> {
    for own in &config.models {
        let id = &answer
            .and_then(|a| a.aliases.get(&own.id).cloned())
            .unwrap_or_else(|| listed_id(&own.id));
        let at = listed.iter().position(|m| m.id.eq_ignore_ascii_case(id));
        let there = at.map(|at| listed[at].clone());
        let name = own
            .display_name
            .clone()
            .or_else(|| there.as_ref().map(|m| m.name.clone()))
            .or_else(|| catalog::known_name(id))
            .unwrap_or_else(|| id.clone());
        // Nobody said: what Claude Code takes, as it does for such a model.
        let efforts = own
            .efforts
            .clone()
            .or_else(|| there.map(|m| m.efforts))
            .unwrap_or_else(|| effort::LEVELS.map(str::to_string).to_vec());
        let model = Listed {
            id: id.clone(),
            name,
            efforts,
        };
        match at {
            Some(at) => listed[at] = model,
            None => listed.push(model),
        }
    }
    listed
}

/// What Claude Code or the person said of the model `id`; the fixed list
/// says nothing (it is not Claude Code's word on what a model takes).
pub(crate) fn described(config: &Config, id: &str) -> Option<Listed> {
    let answer = kept(config);
    let listed = answer.as_ref().map_or_else(Vec::new, |a| a.models.clone());
    with_own(listed, config, answer.as_deref())
        .into_iter()
        .find(|m| m.id.eq_ignore_ascii_case(id))
}

/// The id `claude --model` gets for a name from a turn or the settings: a
/// listed one as it is, a family's name as the model it stands for now.
pub(crate) fn id_for(config: &Config, name: &str) -> Option<String> {
    let name = js::trim(name);
    if let Some(model) = described(config, name) {
        return Some(model.id);
    }
    // Nothing but a suffix is no name.
    catalog::model_id(name)?;
    let family = |a: Arc<Answer>| {
        let stands_for = a.aliases.get(name);
        stands_for
            .or_else(|| a.aliases.get(catalog::bare(name)))
            .cloned()
    };
    kept(config)
        .and_then(family)
        .or_else(|| Some(listed_id(name)))
}

/// The name shown for `id`.
pub(crate) fn name(config: &Config, id: &str) -> String {
    described(config, id)
        .map(|m| m.name)
        .or_else(|| catalog::known_name(id))
        .unwrap_or_else(|| id.to_string())
}

/// `<ns>::harness::models`: one provider row, with the person's default
/// model and effort, and the models.
pub async fn model_list(config: &Config) -> Value {
    refresh(config);
    let (mut state, started) = with_kept(&key(config), |k| (k.state.subscribe(), k.started));
    let unanswered = {
        let now = state.borrow();
        now.answer.is_none() && now.runs == 0
    };
    if unanswered {
        let left = started.map_or(Duration::ZERO, |at| FIRST_WAIT.saturating_sub(at.elapsed()));
        let _ = tokio::time::timeout(left, state.wait_for(|s| s.runs > 0)).await;
    }
    rows(config, kept(config).as_deref())
}

fn rows(config: &Config, answer: Option<&Answer>) -> Value {
    let settings = catalog::settings(&config.config_dir);
    let mut reported = answer.map_or_else(Vec::new, |a| a.models.clone());
    // Claude Code leaves out models it still runs (Opus 5.5 once 5.6 is there).
    // Where the settings say which ones may run, its list is the whole of it.
    let whole = answer.is_none() || !catalog::names_models(&settings);
    if whole {
        let missing = |m: &Listed| !reported.iter().any(|r| r.id.eq_ignore_ascii_case(&m.id));
        let missing: Vec<Listed> = catalog::fixed().into_iter().filter(missing).collect();
        reported.extend(missing);
    }
    let listed = with_own(reported, config, answer);
    // One that may not run here is no default, though the settings or Claude
    // Code itself name it.
    let is_listed = |id: &String| listed.iter().any(|m| m.id == *id);
    let default_model = settings
        .get("model")
        .and_then(Value::as_str)
        .filter(|name| js::trim(name) != "default")
        .and_then(|name| id_for(config, name))
        .filter(|id| whole || is_listed(id))
        .or_else(|| answer?.default.clone().filter(is_listed))
        .or_else(|| listed.first().map(|m| m.id.clone()))
        .unwrap_or_default();
    let default_effort = settings
        .get("modelSettings")
        .and_then(|m| m.get(&default_model))
        .and_then(|m| m.get("effortLevel"))
        .and_then(Value::as_str)
        .filter(|effort| {
            listed
                .iter()
                .any(|m| m.id == default_model && m.efforts.iter().any(|e| e == effort))
        });
    let mut provider = json!({
        "id": PROVIDER,
        "display_name": "Claude Code",
        "default_model": default_model,
        "icon_svg": include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.svg")),
    });
    if let Some(effort) = default_effort {
        provider["default_thinking_level"] = effort.into();
    }
    let models: Vec<Value> = listed.iter().map(|m| row(&settings, m)).collect();
    json!({ "providers": [provider], "models": models })
}

fn row(settings: &Value, model: &Listed) -> Value {
    let mut row = json!({
        "id": model.id,
        "provider": PROVIDER,
        "display_name": model.name,
        "supports_thinking": !model.efforts.is_empty(),
        "supports_thinking_off": false,
    });
    if !model.efforts.is_empty() {
        let efforts = model.efforts.iter().map(|e| json!({ "effort": e }));
        row["reasoning_efforts"] = efforts.collect();
    }
    // Left out where nobody said: the Chat shows no limit then, not a wrong one.
    if let Some(window) = catalog::window_in(settings, &model.id) {
        row["context_window"] = window.into();
    }
    if catalog::known_window(catalog::bare(&model.id)).is_some() {
        row["supports_vision"] = true.into();
    }
    row
}

#[cfg(test)]
pub(crate) mod tests;
