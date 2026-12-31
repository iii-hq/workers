//! What waits for the person: an agent's open question, a ticket that is ready
//! to be looked at, and one of their own that is due soon.

use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::board::TicketRef;
use crate::days::{Calendar, date, instant};
use crate::members::ME;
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
    /// On a team board, the member whose agent that is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Since when it waits, epoch ms.
    pub at: i64,
    /// The question, or the ticket's title.
    pub title: String,
    /// The day the ticket is due, `YYYY-MM-DD`.
    pub due: Option<String>,
    /// Null unless the kind is ask.
    pub question: Option<Asked>,
}

/// Whom an answer about the board is for. On a team board each of its people
/// has their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// `user` on the machine that holds the board, else a member of its team.
    pub name: String,
    /// Every name that is a person's.
    pub people: Vec<String>,
}

impl Default for Person {
    fn default() -> Self {
        Self {
            name: ME.to_string(),
            people: vec![ME.to_string()],
        }
    }
}

impl Person {
    /// Whether an agent called `agent`, of this owner, is theirs. One with no
    /// owner is of the machine that holds the board.
    fn owns(&self, agent: &str, owner: Option<&str>) -> bool {
        match owner {
            Some(owner) => owner == self.name,
            None => self.name == ME && !self.people.iter().any(|person| person == agent),
        }
    }

    /// Whether the work on a ticket is theirs to look at: they have it, or an
    /// agent of theirs; one that nobody has is of who made it.
    fn answers_for(&self, ticket: &Ticket) -> bool {
        let holder = ticket.assignee.as_deref().map(str::trim);
        let (who, owner) = match holder.filter(|holder| !holder.is_empty()) {
            Some(holder) => (holder, ticket.assignee_owner.as_deref()),
            None => (
                ticket.created_by.as_str(),
                ticket
                    .activity
                    .first()
                    .and_then(|made| made.owner.as_deref()),
            ),
        };
        who == self.name || self.owns(who, owner)
    }

    /// The questions on a ticket that wait for them: only the machine of the
    /// agent that asked can take the answer.
    pub fn asked<'a>(&'a self, ticket: &'a Ticket) -> impl Iterator<Item = &'a Comment> {
        asked(ticket).filter(|comment| self.owns(&comment.author, comment.owner.as_deref()))
    }
}

/// A text of at most `most` characters, with what was left out told by "…".
pub fn cut(text: &str, most: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
    }
}

fn is_yours(ticket: &Ticket, person: &Person, today: NaiveDate) -> bool {
    ticket.assignee.as_deref().map(str::trim) == Some(&person.name)
        && ticket
            .due_at
            .as_deref()
            .and_then(date)
            .is_some_and(|due| (due - today).num_days() <= SOON)
}

/// Why a live ticket waits for the person; `busy` when a session works on it.
/// One with an open question waits for the answer first.
pub fn need(
    ticket: &Ticket,
    person: &Person,
    stages: &Stages,
    busy: bool,
    today: NaiveDate,
) -> Option<Need> {
    if ticket.deleted_at.is_some() {
        return None;
    }
    if person.asked(ticket).next().is_some() {
        return Some(Need::Ask);
    }
    match stages.of(&ticket.status) {
        Stage::Review => (!busy
            && person.answers_for(ticket)
            && !ticket.criteria.is_empty()
            && ticket.criteria.iter().all(|criterion| criterion.met))
        .then_some(Need::Ready),
        Stage::Todo | Stage::Doing => is_yours(ticket, person, today).then_some(Need::Yours),
        Stage::Done | Stage::Canceled => None,
    }
}

fn writer(entry: &Activity) -> (String, Option<String>) {
    (entry.actor.clone(), entry.owner.clone())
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
pub fn of_ticket(
    ticket: &Ticket,
    person: &Person,
    stages: &Stages,
    busy: bool,
    calendar: &Calendar,
) -> Vec<ForYou> {
    let told = |kind: Need, (who, owner): (String, Option<String>), at: i64| ForYou {
        kind,
        ticket: TicketRef::of(ticket, stages),
        project_id: ticket.project_id.clone(),
        who,
        owner,
        at,
        title: ticket.title.clone(),
        due: ticket.due_at.clone(),
        question: None,
    };
    match need(ticket, person, stages, busy, calendar.today()) {
        None => Vec::new(),
        Some(Need::Ask) => person
            .asked(ticket)
            .map(|comment| {
                let question = of_comment(comment);
                let asked_at = comment.question.as_ref().map(|question| question.asked_at);
                let mut entry = told(
                    Need::Ask,
                    (comment.author.clone(), comment.owner.clone()),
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
            let holder = ticket.assignee.clone().filter(|who| *who != person.name);
            let who = holder
                .map(|who| (who, ticket.assignee_owner.clone()))
                .or_else(|| moved.map(writer));
            vec![told(Need::Ready, who.unwrap_or_default(), at.map_or(0, ms))]
        }
        Some(Need::Yours) => {
            let given = last(ticket, |entry| changed(entry, "assignee"));
            vec![told(
                Need::Yours,
                given.map_or_else(|| (default_actor(), None), writer),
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
    person: &Person,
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
            let mut found = of_ticket(ticket, person, stages, busy(&ticket.id), calendar);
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::{Value, json};

    fn person(name: &str) -> Person {
        Person {
            name: name.into(),
            people: ["user", "ana", "bruno"].map(String::from).into(),
        }
    }

    fn ticket(fields: Value) -> Ticket {
        let mut ticket = json!({ "id": "u-1", "key": "TEAM-1", "title": "t", "status": "in_review",
            "priority": "low", "created_at": "1", "updated_at": "1" });
        let ticket_fields = ticket.as_object_mut().unwrap();
        ticket_fields.extend(fields.as_object().unwrap().clone());
        serde_json::from_value(ticket).unwrap()
    }

    /// Whom the ticket waits for: the host is `user` on its own board.
    fn waits_for(fields: Value) -> Vec<&'static str> {
        let stages = crate::config::KanbanConfig::default().stages();
        let ticket = ticket(fields);
        ["user", "ana", "bruno"]
            .into_iter()
            .filter(|name| {
                let today = Utc::now().date_naive();
                need(&ticket, &person(name), &stages, false, today).is_some()
            })
            .collect()
    }

    fn asked_by(owner: Option<&str>) -> Value {
        json!({ "id": "c-1", "ticket_id": "u-1", "author": "tech-lead", "owner": owner, "body": "?", "created_at": "1",
            "question": { "session_id": "s", "question_id": "q", "asked_at": 1, "blocking": true,
                "questions": [{ "header": "H", "question": "Which?", "options": [] }] } })
    }

    #[test]
    fn a_question_waits_for_the_one_whose_agent_asked() {
        let of = |owner| waits_for(json!({ "assignee": "bruno", "comments": [asked_by(owner)] }));
        assert_eq!(of(Some("ana")), ["ana"]);
        assert_eq!(of(None), ["user"], "an agent of the machine with the board");
    }

    #[test]
    fn work_that_is_ready_waits_for_the_one_who_has_it() {
        let ready = |fields: Value| {
            let mut fields = fields;
            fields["criteria"] = json!([{ "id": "k", "text": "Tests pass", "met": true, "proof": { "text": "12" } }]);
            waits_for(fields)
        };
        assert_eq!(ready(json!({ "assignee": "ana" })), ["ana"]);
        assert_eq!(
            ready(json!({ "assignee": "tech-lead", "assignee_owner": "bruno" })),
            ["bruno"]
        );
        assert_eq!(ready(json!({ "assignee": "tech-lead" })), ["user"]);
        assert_eq!(
            ready(json!({ "created_by": "ana" })),
            ["ana"],
            "nobody has it: who made it"
        );
    }

    #[test]
    fn a_due_day_waits_for_its_assignee_alone() {
        let due = |fields: Value| {
            let mut fields = fields;
            fields["status"] = json!("todo");
            fields["due_at"] = json!("2020-01-01");
            waits_for(fields)
        };
        assert_eq!(due(json!({ "assignee": "bruno" })), ["bruno"]);
        assert!(due(json!({ "assignee": "tech-lead", "assignee_owner": "bruno" })).is_empty());
    }
}
