//! What is said of the work on a ticket while it goes on: its plan (the steps,
//! which of them is being done, a few words about now) and its criteria, one
//! at a time. Both announce `ticket.progress` on `kanban::on-change`.
//!
//! A plan is written often: it leaves no line in the activity, and it is kept
//! apart from the board file ([`crate::store`]).

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{self, BoardContext, actor_or_user, change, find_ticket, record, trimmed};
use crate::criteria::{self, CriteriaCount, ProofInput, one_line};
use crate::events::PROGRESS_EVENT;
use crate::functions::{Ctx, Outcome, apply, double_option, views};
use crate::store::{Board, Criterion, Plan, PlanStep, StepState};

/// Most steps of a plan.
pub const MAX_STEPS: usize = 50;
/// Most characters of a step's title; a longer one is refused.
pub const MAX_STEP_CHARS: usize = 200;
/// Characters kept of `doing`: it is shown on one line, beside the ticket.
pub const MAX_DOING_CHARS: usize = 140;

/// A plan in short: what a row shows of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanCount {
    pub done: u64,
    pub total: u64,
    /// What is being done now: the words the agent gave, else the step it is on; null when neither says.
    pub doing: Option<String>,
}

pub fn count(plan: &Plan) -> PlanCount {
    PlanCount {
        done: plan
            .steps
            .iter()
            .filter(|step| step.state == StepState::Done)
            .count() as u64,
        total: plan.steps.len() as u64,
        doing: doing(plan).map(String::from),
    }
}

/// What a plan says is being done: its own words, else the step it is on.
pub fn doing(plan: &Plan) -> Option<&str> {
    plan.doing.as_deref().or_else(|| {
        plan.steps
            .iter()
            .find(|step| step.state == StepState::Doing)
            .map(|step| step.title.as_str())
    })
}

/// One step as a caller writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StepInput {
    /// Its title: something that will be done, in a few words.
    Title(String),
    Step {
        /// The id of a step the plan has: this changes it.
        #[serde(default)]
        id: Option<String>,
        /// Something that will be done, in a few words.
        title: String,
        /// todo, doing or done. Omit it to keep the one the step has; a new step is todo.
        #[serde(default)]
        state: Option<StepState>,
    },
}

/// The words of `doing`, on one line and no longer than a line shows.
fn clean_doing(raw: &str) -> Option<String> {
    let words = trimmed(Some(&one_line(raw)))?;
    if words.chars().count() <= MAX_DOING_CHARS {
        return Some(words);
    }
    let kept: String = words.chars().take(MAX_DOING_CHARS - 1).collect();
    Some(format!("{}…", kept.trim_end()))
}

/// The steps a plan has after `wanted` replaces `current`: one with the id or
/// the title of a step already there keeps its id, and its state unless a new
/// one is given. Blank ones are dropped.
fn set_steps(
    current: &[PlanStep],
    wanted: &[StepInput],
    at: &str,
) -> Result<Vec<PlanStep>, String> {
    let mut left: Vec<&PlanStep> = current.iter().collect();
    let mut next = Vec::new();
    for entry in wanted {
        let (id, title, state) = match entry {
            StepInput::Title(title) => (None, title, None),
            StepInput::Step { id, title, state } => (trimmed(id.as_deref()), title, *state),
        };
        let title = one_line(title);
        if title.is_empty() {
            continue;
        }
        let length = title.chars().count();
        if length > MAX_STEP_CHARS {
            return Err(format!(
                "a step has at most {MAX_STEP_CHARS} characters, got {length}: name what will be done in a few words"
            ));
        }
        let known = left
            .iter()
            .position(|step| Some(&step.id) == id.as_ref())
            .or_else(|| left.iter().position(|step| step.title == title));
        let mut step = match known {
            Some(index) => left.remove(index).clone(),
            None => PlanStep {
                id: board::new_id(),
                ..PlanStep::default()
            },
        };
        step.title = title;
        if let Some(state) = state.filter(|state| *state != step.state) {
            step.state = state;
            step.at = Some(at.to_string());
        }
        next.push(step);
    }
    if next.len() > MAX_STEPS {
        return Err(format!(
            "a plan has at most {MAX_STEPS} steps, got {}: keep the ones a person would follow",
            next.len()
        ));
    }
    Ok(next)
}

/// Write a ticket's plan: `steps` replaces them all, `doing` the words about
/// now (`Some(None)` clears them). A plan left with neither is shown nowhere. Returns
/// the ticket's id, `None` for an unknown one, and whether anything changed.
pub fn set_plan(
    board: &mut Board,
    reference: &str,
    steps: Option<&[StepInput]>,
    doing: Option<Option<&str>>,
    actor: &str,
    at: &str,
) -> Result<Option<(String, bool)>, String> {
    if steps.is_none() && doing.is_none() {
        return Err(
            "pass steps (the whole plan), doing (a few words about what you are doing now), or both"
                .to_string(),
        );
    }
    let Some(ticket) = find_ticket(board, reference) else {
        return Ok(None);
    };
    if ticket.deleted_at.is_some() {
        return Err(format!(
            "{} was deleted; ask a person to restore it before going on with it",
            ticket.key
        ));
    }
    let id = ticket.id.clone();
    let current = board.plans.get(&id).cloned();
    let mut next = current.clone().unwrap_or_default();
    if let Some(steps) = steps {
        next.steps = set_steps(&next.steps, steps, at)?;
    }
    if let Some(words) = doing {
        next.doing = words.and_then(clean_doing);
    }
    let caller = crate::session_links::caller();
    let session_id = caller.as_ref().map(|caller| &caller.session_id);
    let same = match &current {
        None => next.is_empty(),
        Some(known) if known.is_empty() && next.is_empty() => true,
        Some(known) => {
            *known == next
                && known.by == actor
                && known.owner == crate::members::owner_of(actor)
                && known.session_id.as_ref() == session_id
        }
    };
    if same {
        return Ok(Some((id, false)));
    }
    next.written(caller, actor, at);
    board.plans.insert(id.clone(), next);
    Ok(Some((id, true)))
}

/// Say a criterion of a ticket is met, or take it back, with one line in the
/// activity. Returns the ticket's id, the criterion and whether anything
/// changed; `None` for an unknown ticket.
pub fn set_criterion(
    board: &mut Board,
    reference: &str,
    criterion: &str,
    met: bool,
    proof: Option<&ProofInput>,
    actor: Option<&str>,
    at: &str,
) -> Result<Option<(String, Criterion, bool)>, String> {
    let Some(ticket) = find_ticket(board, reference) else {
        return Ok(None);
    };
    if ticket.deleted_at.is_some() {
        return Err(format!("{} was deleted; restore it first", ticket.key));
    }
    let id = ticket.id.clone();
    let mut list = ticket.criteria.clone();
    // A call that says nobody may be an agent's: only one that says a person makes it goes without a proof.
    let a_person = trimmed(actor).is_some_and(|actor| crate::members::is_person(&actor))
        && crate::session_links::caller().is_none();
    let actor = &actor_or_user(actor);
    let (place, changed) = criteria::mark(&mut list, criterion, met, proof, !a_person, actor, at)?;
    let marked = list[place].clone();
    if changed {
        let ticket = board.tickets.get_mut(&id).expect("resolved id exists");
        ticket.criteria = list;
        ticket.updated_at = at.to_string();
        let line = match met {
            true => change("criterion", Value::Null, json!(marked.text)),
            false => change("criterion", json!(marked.text), Value::Null),
        };
        record(ticket, "ticket.updated", actor, at, vec![line], None);
    }
    Ok(Some((id, marked, changed)))
}

/* ── functions ────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    /// The whole plan, in order: `["Read the current verifier", { "title": "Sign the payload", "state": "doing" }]`. A step with the title or the id of one there keeps its state unless you give one. Omit it to leave the steps alone; `[]` clears them.
    #[serde(default)]
    pub steps: Option<Vec<StepInput>>,
    /// What you are doing now, in a few words: `Running the tests, 61 of 96`. null clears it.
    #[serde(default, deserialize_with = "double_option")]
    pub doing: Option<Option<String>>,
    /// Your agent profile id. Defaults to `user`.
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CriterionSetInput {
    /// Ticket uuid or human-readable key (KAN-1, case-insensitive).
    pub id: String,
    /// The criterion's id, or its words as they are on the ticket.
    pub criterion: String,
    /// true when it is met, false to take that back.
    pub met: bool,
    /// How you know it is met: a few words (`12 tests pass`), or `{ "text": "12 tests pass", "link": "https://…" }`. Needed to say it is met, but for a person who ticks it on the board.
    #[serde(default)]
    pub proof: Option<ProofInput>,
    /// Your agent profile id. Defaults to `user`.
    #[serde(default)]
    pub actor: Option<String>,
}

/// How a ticket stands, in short: an agent asks for it often.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Standing {
    pub id: String,
    pub key: String,
    /// Column id.
    pub status: String,
    pub criteria: CriteriaCount,
    /// The plan as it is now, with the ids of its steps; null without one.
    pub plan: Option<Plan>,
    /// The criterion the call was about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion: Option<Criterion>,
}

fn standing(
    board: &Board,
    context: &BoardContext,
    id: String,
    criterion: Option<Criterion>,
    changed: bool,
) -> Outcome<Option<Standing>> {
    let ticket = &board.tickets[&id];
    Outcome {
        result: Some(Standing {
            key: ticket.key.clone(),
            status: ticket.status.clone(),
            criteria: criteria::count(&ticket.criteria),
            plan: board.plan(&id).and_then(Plan::shown),
            criterion,
            id: id.clone(),
        }),
        tickets: match changed {
            true => views(board, context, [&id]),
            false => Vec::new(),
        },
        comment: None,
    }
}

fn not_found(reference: &str) -> Error {
    Error::Handler(format!("ticket not found: {reference}"))
}

pub async fn ticket_plan(ctx: Arc<Ctx>, input: PlanInput) -> Result<Standing, Error> {
    let actor = actor_or_user(input.actor.as_deref());
    let outcome = apply(&ctx, PROGRESS_EVENT, |board, context, at| {
        let written = set_plan(
            board,
            &input.id,
            input.steps.as_deref(),
            input.doing.as_ref().map(Option::as_deref),
            &actor,
            at,
        )?;
        Ok(match written {
            Some((id, changed)) => standing(board, context, id, None, changed),
            None => Outcome::silent(None),
        })
    })
    .await?;
    outcome.result.ok_or_else(|| not_found(&input.id))
}

pub async fn ticket_criterion(ctx: Arc<Ctx>, input: CriterionSetInput) -> Result<Standing, Error> {
    let outcome = apply(&ctx, PROGRESS_EVENT, |board, context, at| {
        let marked = set_criterion(
            board,
            &input.id,
            &input.criterion,
            input.met,
            input.proof.as_ref(),
            input.actor.as_deref(),
            at,
        )?;
        Ok(match marked {
            Some((id, criterion, changed)) => {
                standing(board, context, id, Some(criterion), changed)
            }
            None => Outcome::silent(None),
        })
    })
    .await?;
    outcome.result.ok_or_else(|| not_found(&input.id))
}
