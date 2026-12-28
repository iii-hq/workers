//! How many agents a project may have at once: the sum of `max_running` of the
//! dispatch rules that name it. `kanban::project::agents` changes it in the
//! worker's configuration, where the rules are.
//!
//! A pace was made by the agents there were ([`speed`]). So whenever the number
//! of a project changes while this worker runs, by that function or by hand,
//! the project keeps when, from how many and to how many ([`note`]).

use std::ops::Range;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{find_project, now};
use crate::config::KanbanConfig;
use crate::days::instant;
use crate::dispatch::{DispatchProject, DispatchRule, normalize, resolve_project, runs, waits};
use crate::functions::{Ctx, refused};
use crate::pace::WINDOW;
use crate::store::{Board, LimitChange, Refused, Ticket, config_snapshot};

/// The code of a refusal: an agent asked for what only a person does.
pub const PERSON_ONLY: &str = "PROJECT_PERSON_ONLY";
const MAX_AGENTS: u32 = 99;
const CONFIG_TIMEOUT_MS: u64 = 10_000;
/// Changes a project keeps at most, the newest: before them, the agents are
/// taken to be the ones the oldest of them began with.
const MAX_CHANGES: usize = 100;

/// A rule's place for a project: the first of its entries that names it.
fn entry_of<'a>(
    board: &Board,
    rule: &'a DispatchRule,
    project_id: &str,
) -> Option<&'a DispatchProject> {
    rule.projects
        .iter()
        .find(|entry| resolve_project(board, &entry.project) == Some(project_id))
}

/// The rules that start agents on a project, each with its place for it. One
/// that only takes the cards an earlier one takes starts none: the dispatch
/// gives each card to the first rule that wants it.
fn starters<'a>(
    board: &Board,
    rules: impl IntoIterator<Item = &'a DispatchRule>,
    project_id: &str,
) -> Vec<(&'a DispatchRule, &'a DispatchProject)> {
    let mut found: Vec<(&DispatchRule, &DispatchProject)> = Vec::new();
    for rule in rules {
        let Some(entry) = entry_of(board, rule, project_id) else {
            continue;
        };
        let covered = |(earlier, _): &(&DispatchRule, _)| {
            let names = [earlier.assignee.as_str(), earlier.agent()];
            names.contains(&rule.assignee.as_str())
                && names.contains(&rule.agent())
                && rule.actors.iter().all(|a| earlier.actors.contains(a))
        };
        if !found.iter().any(covered) {
            found.push((rule, entry));
        }
    }
    found
}

/// The agents a project may have at once; `None` when no rule names it.
pub fn limit_of(board: &Board, rules: &[DispatchRule], project_id: &str) -> Option<u32> {
    starters(board, rules, project_id)
        .into_iter()
        .map(|(_, entry)| entry.max_running)
        .reduce(u32::saturating_add)
}

/* ── who made the pace ────────────────────────────────────────────────── */

/// How many agents there were at once in `days` (epoch ms), as a mean over the
/// time. `changes` are read from `limit`, what there is now, backwards: one that
/// doesn't end where the next begins says that others were missed, and nothing
/// before it is known. Then, as before the first one, the agents are the ones
/// that the oldest change still understood began with: with 2 to 4 kept, 4 to 6
/// missed and 6 to 8 kept, they were 6 until the last one, and not 8, which
/// would take back what its trial promised.
fn mean(changes: &[LimitChange], limit: u32, days: Range<i64>) -> f64 {
    let (mut agents, mut until, mut sum) = (limit, days.end, 0.0);
    for change in changes.iter().rev() {
        let Some(at) = instant(&change.at) else { break };
        if change.to != agents || change.from == 0 {
            break;
        }
        let at = at.timestamp_millis().clamp(days.start, until);
        sum += f64::from(agents) * (until - at) as f64;
        (agents, until) = (change.from, at);
    }
    sum += f64::from(agents) * (until - days.start) as f64;
    sum / (days.end - days.start) as f64
}

/// What a pace made in `days` is multiplied by to say when things land: the
/// agents there are now (`limit`), or as many as are `tried`, over the ones that
/// made it. 1 when no rule starts agents on the project.
pub fn speed(
    changes: &[LimitChange],
    limit: Option<u32>,
    tried: Option<u32>,
    days: Range<i64>,
) -> f64 {
    let Some(limit) = limit else { return 1.0 };
    f64::from(tried.unwrap_or(limit)) / mean(changes, limit, days)
}

/// The projects that may have another number of agents by the rules `next` than
/// by the ones `before`: id, from, to. One that no rule named, or names no
/// more, is not here: nobody knows who worked on it then.
fn moved(board: &Board, before: &[DispatchRule], next: &[DispatchRule]) -> Vec<(String, u32, u32)> {
    let projects = board.projects.keys().filter_map(|id| {
        let from = limit_of(board, before, id)?;
        let to = limit_of(board, next, id)?;
        (from != to).then(|| (id.clone(), from, to))
    });
    projects.collect()
}

/// Keep on each project that `next` gives another number of agents that it
/// changed `at`. What is older than the days of a pace, in any zone, goes.
pub fn note(board: &mut Board, before: &[DispatchRule], next: &[DispatchRule], at: &str) {
    let oldest = instant(at).map(|at| at - chrono::Duration::days(WINDOW + 1));
    for (id, from, to) in moved(board, before, next) {
        let Some(project) = board.projects.get_mut(&id) else {
            continue;
        };
        let kept = &mut project.agents_changes;
        kept.retain(|change| instant(&change.at) >= oldest);
        kept.push(LimitChange {
            at: at.to_string(),
            from,
            to,
            ..LimitChange::default()
        });
        let extra = kept.len().saturating_sub(MAX_CHANGES);
        kept.drain(..extra);
    }
}

/// [`note`] on the board's file, as `next` takes the place of `before`. When it
/// can't be written the number changes all the same: the project's changes no
/// longer end at it, so they are not used.
pub(crate) async fn keep(ctx: &Ctx, before: &KanbanConfig, next: &KanbanConfig) {
    let (old, new) = (&before.dispatch, &next.dispatch);
    // Another board: what its projects had is not in `before`.
    if old == new || before.board_file() != next.board_file() {
        return;
    }
    let noted = async {
        if moved(&ctx.store.read().await?, old, new).is_empty() {
            return Ok(());
        }
        let write = |board: &mut Board, _: &KanbanConfig| {
            note(board, old, new, &now());
            Ok(())
        };
        ctx.store.update(write).await
    };
    let noted: Result<(), Refused> = noted.await;
    if let Err(Refused(error)) = noted {
        tracing::warn!(%error, "a project has another number of agents, and its board can't keep since when");
    }
}

/// One rule's part of a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleShare {
    /// The agent the rule starts.
    pub agent: String,
    pub from: u32,
    pub to: u32,
}

/// What the change does, or would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentsChange {
    /// The agents the project could have at once before.
    pub from: u32,
    pub to: u32,
    /// The dispatch rules that name the project, in their order.
    pub rules: Vec<RuleShare>,
}

/// A rule that names the project, with where its number is in the stored value.
struct Place {
    rule: usize,
    entry: usize,
    agent: String,
    has: u32,
    /// The cards it would start, and the ones it has in progress.
    queue: i64,
    running: i64,
}

/// The rules of a configuration that start agents on a project. Each is read as
/// the dispatch reads it, so one it would drop is not here.
fn places(board: &Board, config: &Value, project_id: &str) -> Vec<Place> {
    let stored = config["dispatch"].as_array().into_iter().flatten();
    let rules: Vec<(usize, &Value, DispatchRule)> = stored
        .enumerate()
        .filter_map(|(index, raw)| {
            let rule = normalize(Some(&json!([raw]))).into_iter().next()?;
            Some((index, raw, rule))
        })
        .collect();
    starters(board, rules.iter().map(|(_, _, rule)| rule), project_id)
        .into_iter()
        .filter_map(|(rule, named)| {
            let (index, raw, _) = rules
                .iter()
                .find(|(_, _, known)| std::ptr::eq(known, rule))?;
            let entry = raw["projects"].as_array()?.iter().position(|entry| {
                let text = |key: &str| entry[key].as_str().unwrap_or_default().trim();
                text("project") == named.project && text("root") == named.root
            })?;
            let cards = |takes: fn(&Ticket, &DispatchRule) -> bool| {
                let mine = board.tickets.values().filter(|ticket| {
                    ticket.project_id.as_deref() == Some(project_id) && takes(ticket, rule)
                });
                mine.count() as i64
            };
            Some(Place {
                rule: *index,
                entry,
                agent: rule.agent().to_string(),
                has: named.max_running,
                queue: cards(waits),
                running: cards(runs),
            })
        })
        .collect()
}

/// Share `agents` among the rules: each one more goes to the rule with the
/// longest queue left, each one less comes from the one with the fewest
/// running, and every rule keeps one.
fn share(places: &[Place], agents: u32) -> Vec<u32> {
    let mut to: Vec<u32> = places.iter().map(|place| place.has).collect();
    let sum = |to: &[u32]| to.iter().map(|n| u64::from(*n)).sum::<u64>();
    while sum(&to) < u64::from(agents) {
        let left = |index: usize| {
            places[index].queue - i64::from(to[index].saturating_sub(places[index].has))
        };
        // Of equals, the first: `max_by_key` alone gives the last.
        let longest = (0..to.len()).rev().max_by_key(|index| left(*index));
        to[longest.expect("a rule names the project")] += 1;
    }
    while sum(&to) > u64::from(agents) {
        let fewest = (0..to.len())
            .filter(|index| to[*index] > 1)
            .min_by_key(|index| (places[*index].running, std::cmp::Reverse(to[*index])));
        let Some(fewest) = fewest else { break };
        to[fewest] -= 1;
    }
    to
}

/// Change the agents of a project in a stored configuration. Everything else in
/// it is left as it was: a field this worker doesn't know, a `${VAR}`. `config`
/// is the same with each `${VAR}` read, which is what the dispatch goes by.
pub fn change(
    board: &Board,
    config: &Value,
    stored: &mut Value,
    project: &str,
    agents: u32,
) -> Result<AgentsChange, String> {
    let project = find_project(board, project).ok_or_else(|| {
        format!("project not found: {project}; kanban::project::list shows the ones there are")
    })?;
    let name = &project.name;
    if project.archived_at.is_some() {
        return Err(format!("project {name} is archived; restore it first"));
    }
    let places = places(board, config, &project.id);
    if places.is_empty() {
        return Err(format!(
            "no dispatch rule names project {name}, so nothing starts agents on it; add one in the kanban configuration's `dispatch`"
        ));
    }
    let least = places.len() as u32;
    if !(least..=MAX_AGENTS).contains(&agents) {
        return Err(match least {
            1 => format!("agents must be from 1 to {MAX_AGENTS}, got {agents}"),
            _ => format!(
                "agents must be from {least} to {MAX_AGENTS}, got {agents}: {least} dispatch rules name project {name} and each keeps at least one"
            ),
        });
    }
    let to = share(&places, agents);
    for (place, to) in places
        .iter()
        .zip(&to)
        .filter(|(place, to)| place.has != **to)
    {
        stored["dispatch"][place.rule]["projects"][place.entry]["max_running"] = json!(to);
    }
    Ok(AgentsChange {
        from: places
            .iter()
            .map(|place| place.has)
            .fold(0, u32::saturating_add),
        to: to.iter().sum(),
        rules: places
            .into_iter()
            .zip(to)
            .map(|(place, to)| RuleShare {
                agent: place.agent,
                from: place.has,
                to,
            })
            .collect(),
    })
}

/* ── the function ─────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AgentsInput {
    /// Project id or name.
    pub project: String,
    /// How many agents may work on it at once, 1 to 99; at least one for each dispatch rule that names it.
    #[schemars(range(min = 1, max = 99))]
    pub agents: u32,
    /// Answer what would change, without changing it.
    #[serde(default)]
    pub dry_run: bool,
}

async fn configuration(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    let call = CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(CONFIG_TIMEOUT_MS),
    };
    iii.call(call.namespace("default"))
        .await
        .map_err(|error| Error::Handler(format!("{function_id}: {error}")))
}

/// How many agents work is a person's to say: refuse it inside an agent's turn,
/// whatever the permissions it runs with.
pub fn person_only() -> Result<(), String> {
    match crate::session_links::caller() {
        None => Ok(()),
        Some(_) => Err(format!(
            "{PERSON_ONLY}: only a person changes how many agents work on a project; say in your answer how many you would have, and why"
        )),
    }
}

/// The configuration with each `${VAR}` read, as the dispatch goes by it, and
/// as it was written. Both of one moment: nobody saved another in between.
/// The second is read last, right before it is written.
pub async fn read_both<F: Future<Output = Result<Value, Error>>>(
    read: impl Fn(bool) -> F,
) -> Result<(Value, Value), Error> {
    let mut before = read(true).await?;
    for _ in 0..3 {
        let config = read(false).await?;
        let stored = read(true).await?;
        if stored == before {
            return Ok((config, stored));
        }
        before = stored;
    }
    Err(Error::Handler(
        "the kanban configuration keeps changing; nothing was written, try again".to_string(),
    ))
}

pub async fn project_agents(ctx: Arc<Ctx>, input: AgentsInput) -> Result<AgentsChange, Error> {
    // Two people at once: the second reads what the first wrote.
    static WRITE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    person_only().map_err(refused)?;
    let _write = WRITE_GATE.lock().await;
    let id = ctx.config_id;
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let known = resolve_project(&board, &input.project);
    if known.is_none_or(|id| board.projects[id].moved_to.is_some()) && ctx.remote.link().is_some() {
        return Err(Error::Handler(format!(
            "{} is not a project of this machine's board; the agents of a project on the team's are started by the machine that holds it, and set there",
            input.project
        )));
    }
    // The configuration worker has no way to write only over what was read: an
    // edit made between the last read and the write is lost.
    let read = |raw: bool| {
        let entry = json!({ "id": id, "raw": raw });
        let found = configuration(&ctx.iii, "configuration::get", entry);
        async { Ok(found.await?["value"].take()) }
    };
    let (config, mut stored) = read_both(read).await?;
    let before = stored.clone();
    let change = change(&board, &config, &mut stored, &input.project, input.agents)
        .map_err(Error::Handler)?;
    if input.dry_run || stored == before {
        return Ok(change);
    }
    configuration(
        &ctx.iii,
        "configuration::set",
        json!({ "id": id, "value": stored }),
    )
    .await?;
    // The update's own event reloads the configuration too, some time after this
    // answer; the cards that wait start now.
    if let Err(error) = crate::configuration::refresh(&ctx).await {
        tracing::warn!(%error, "the new number of agents is saved but not read yet");
    }
    if !config_snapshot(&ctx.config).dispatch.is_empty() {
        ctx.dispatch.poke();
    }
    Ok(change)
}
