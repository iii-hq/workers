//! What waits for the person: an agent's open question, a ticket that is ready
//! to be looked at, and one of their own that is due soon.

use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::board::TicketRef;
use crate::days::{Calendar, date, instant};
use crate::questions::{AskOption, asked};
use crate::stages::{Stage, Stages};
use crate::store::{Activity, Board, Comment, Ticket, default_actor};

/// A ticket of the person's is told this many days before it is due.
const SOON: i64 = 7;
/// Characters of a question, and of what goes with it, that an answer carries.
const TEXT: usize = 300;
const DETAIL: usize = 200;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    /// An agent asked a question and waits for the answer.
    Ask,
    /// In review with everything that done means met, nobody working on it.
    Ready,
    /// The person's own, not in review, due within a week or late.
    Yours,
}

/// An option of a question, as a person picks it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    /// What kanban::question::answer takes as the choice.
    pub label: String,
    pub detail: String,
    /// The one the agent would pick.
    pub advised: bool,
}

impl From<&AskOption> for Choice {
    fn from(option: &AskOption) -> Self {
        Self {
            label: option.label.clone(),
            detail: cut(option.description.as_deref().unwrap_or_default(), DETAIL),
            advised: option.recommended,
        }
    }
}

/// The first question of an ask.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Asked {
    /// The comment the question is; kanban::question::answer takes it.
    pub comment_id: String,
    /// What names the question in the answer.
    pub header: String,
    pub text: String,
    /// Why it is asked; empty when the agent didn't say.
    pub context: String,
    pub options: Vec<Choice>,
    /// More than one option may be picked.
    pub multi_select: bool,
    /// An answer in the person's own words is taken.
    pub free_text: bool,
    /// Other questions of the same ask: the answer must have them all.
    pub more: u64,
}

/// One thing that waits for the person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ForYou {
    pub kind: Need,
    pub ticket: TicketRef,
    pub project_id: Option<String>,
    /// Who asked, who did the work, or who gave the ticket to the person.
    pub who: String,
    /// Since when it waits, epoch ms.
    pub at: i64,
    /// The question, or the ticket's title.
    pub title: String,
    /// The day the ticket is due, `YYYY-MM-DD`.
    pub due: Option<String>,
    /// Null unless the kind is ask.
    pub question: Option<Asked>,
}

/// A text of at most `most` characters, with what was left out told by "…".
pub fn cut(text: &str, most: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
    }
}

fn is_yours(ticket: &Ticket, today: NaiveDate) -> bool {
    ticket.assignee.as_deref().map(str::trim) == Some("user")
        && ticket
            .due_at
            .as_deref()
            .and_then(date)
            .is_some_and(|due| (due - today).num_days() <= SOON)
}

/// Why a live ticket waits for the person; `busy` when a session works on it.
/// One with an open question waits for the answer first.
pub fn need(ticket: &Ticket, stages: &Stages, busy: bool, today: NaiveDate) -> Option<Need> {
    if ticket.deleted_at.is_some() {
        return None;
    }
    if asked(ticket).next().is_some() {
        return Some(Need::Ask);
    }
    match stages.of(&ticket.status) {
        Stage::Review => (!busy
            && !ticket.criteria.is_empty()
            && ticket.criteria.iter().all(|criterion| criterion.met))
        .then_some(Need::Ready),
        Stage::Todo | Stage::Doing => is_yours(ticket, today).then_some(Need::Yours),
        Stage::Done | Stage::Canceled => None,
    }
}

/// The last write that did `what`, or the ticket's first one.
fn last(ticket: &Ticket, what: impl Fn(&Activity) -> bool) -> Option<&Activity> {
    let mut entries = ticket.activity.iter();
    entries
        .rfind(|entry| what(entry))
        .or_else(|| ticket.activity.first())
}

fn changed(entry: &Activity, field: &str) -> bool {
    let mut changes = entry.changes.iter().flatten();
    changes.any(|change| change.field == field)
}

fn ms(at: &str) -> i64 {
    instant(at).map_or(0, |at| at.timestamp_millis())
}

fn of_comment(comment: &Comment) -> Option<Asked> {
    let question = comment.question.as_ref()?;
    let (first, more) = question.questions.split_first()?;
    let why = question.about.as_ref().and_then(|about| about.why.as_ref());
    Some(Asked {
        comment_id: comment.id.clone(),
        header: first.header.clone(),
        text: cut(&first.question, TEXT),
        context: cut(why.map_or("", String::as_str), TEXT),
        options: first.options.iter().map(Choice::from).collect(),
        multi_select: first.multi_select,
        free_text: first.free_text,
        more: more.len() as u64,
    })
}

/// What a live ticket has for the person: an entry for each open question, or
/// one for the other two.
pub fn of_ticket(ticket: &Ticket, stages: &Stages, busy: bool, calendar: &Calendar) -> Vec<ForYou> {
    let told = |kind: Need, who: Option<String>, at: i64| ForYou {
        kind,
        ticket: TicketRef::of(ticket, stages),
        project_id: ticket.project_id.clone(),
        who: who.unwrap_or_default(),
        at,
        title: ticket.title.clone(),
        due: ticket.due_at.clone(),
        question: None,
    };
    match need(ticket, stages, busy, calendar.today()) {
        None => Vec::new(),
        Some(Need::Ask) => asked(ticket)
            .map(|comment| {
                let question = of_comment(comment);
                let asked_at = comment.question.as_ref().map(|question| question.asked_at);
                let mut entry = told(
                    Need::Ask,
                    Some(comment.author.clone()),
                    asked_at.unwrap_or_else(|| ms(&comment.created_at)),
                );
                if let Some(question) = &question {
                    entry.title.clone_from(&question.text);
                }
                ForYou { question, ..entry }
            })
            .collect(),
        Some(Need::Ready) => {
            let moved = last(ticket, |entry| changed(entry, "status"));
            let met = ticket.criteria.iter().filter_map(|c| c.at.as_deref());
            let at = met.chain(moved.map(|entry| entry.at.as_str())).max();
            let who = ticket.assignee.clone().filter(|who| who != "user");
            let who = who.or_else(|| moved.map(|entry| entry.actor.clone()));
            vec![told(Need::Ready, who, at.map_or(0, ms))]
        }
        Some(Need::Yours) => {
            let given = last(ticket, |entry| changed(entry, "assignee"));
            let who = given.map(|entry| entry.actor.clone());
            vec![told(
                Need::Yours,
                Some(who.unwrap_or_else(default_actor)),
                given.map_or_else(|| ms(&ticket.created_at), |entry| ms(&entry.at)),
            )]
        }
    }
}

/// Everything that waits for the person, newest first. `busy` says whether a
/// session works on a ticket, by its id.
pub fn for_you<'a>(
    board: &Board,
    tickets: impl IntoIterator<Item = &'a Ticket>,
    stages: &Stages,
    busy: impl Fn(&str) -> bool,
    calendar: &Calendar,
) -> Vec<ForYou> {
    let archived = |ticket: &Ticket| {
        let project = ticket.project_id.as_ref();
        project
            .and_then(|id| board.projects.get(id))
            .is_some_and(|project| project.archived_at.is_some())
    };
    let mut found: Vec<ForYou> = tickets
        .into_iter()
        .flat_map(|ticket| {
            let mut found = of_ticket(ticket, stages, busy(&ticket.id), calendar);
            // An agent waits for its answer, wherever its project was put.
            if archived(ticket) {
                found.retain(|entry| entry.kind == Need::Ask);
            }
            found
        })
        .collect();
    found.sort_by(|a, b| {
        b.at.cmp(&a.at)
            .then_with(|| a.ticket.key.cmp(&b.ticket.key))
    });
    found
}
