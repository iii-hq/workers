//! What on the board asks for one person's attention: a ticket assigned to
//! them, a question that waits for them, a mention, an answer in a thread
//! they wrote in, a comment on their ticket.
//!
//! Nothing is stored but what they have seen (`<data_path>/inbox.json`): the
//! notices themselves follow from the tickets, so one that was missed while a
//! machine was off is still there later. `kanban::on-notice` is called for
//! each new one on the machine of the person it is for, and any worker can
//! observe it to pass it on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::Which;
use crate::functions::Ctx;
use crate::members::{self, ME};
use crate::store::{Activity, Board, Comment, Ticket};

pub const ON_NOTICE_FN: &str = "kanban::on-notice";
const EXCERPT_CHARS: usize = 200;
/// Notices read one by one since the last "all read"; older ones are few.
const READ_MAX: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoticeKind {
    /// The ticket was given to you.
    Assigned,
    /// An agent of yours, or one on your ticket, waits for an answer.
    Question,
    /// Somebody wrote your name after an `@`.
    Mention,
    /// Somebody wrote in a thread you wrote in.
    Reply,
    /// A comment on a ticket that is yours or that you opened.
    Comment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Notice {
    pub id: String,
    pub kind: NoticeKind,
    pub ticket_id: String,
    pub ticket_key: String,
    pub ticket_title: String,
    /// The start of the comment or question; empty for an assignment.
    pub text: String,
    /// Agent profile id, or a person.
    pub by: String,
    /// The member whose agent `by` is, when it is a teammate's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    pub at: String,
    /// You marked it as read, or the question was answered.
    #[serde(default)]
    pub read: bool,
    /// `team` for a ticket on the team board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
}

/// Who a board is read for.
pub struct Reader<'a> {
    /// Their name in the tickets being read: `user`, or a member's.
    pub name: &'a str,
    /// What the team calls them; empty on a board that is not a team's.
    pub handle: &'a str,
    /// The tickets are of this machine's own board, whose agents have no
    /// owner; these names are people's.
    pub here: Option<&'a [String]>,
}

impl Reader<'_> {
    /// `writer` is an agent on this person's machine.
    fn owns(&self, writer: &str, owner: Option<&str>) -> bool {
        match self.here {
            Some(people) => owner.is_none() && !people.iter().any(|person| person == writer),
            None => owner == Some(self.name),
        }
    }
}

/// `@ana` as a word, whatever its case.
fn mentions(text: &str, handle: &str) -> bool {
    if handle.is_empty() {
        return false;
    }
    let (text, wanted) = (text.to_lowercase(), format!("@{}", handle.to_lowercase()));
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    text.match_indices(&wanted).any(|(at, _)| {
        let mut after = text[at + wanted.len()..].chars();
        let ends = match after.next() {
            // `@ana.` ends a sentence, `@ana.souza` is somebody else.
            Some('.') => !after.next().is_some_and(char::is_alphanumeric),
            Some(c) => !in_name(c),
            None => true,
        };
        ends && !text[..at].chars().next_back().is_some_and(in_name)
    })
}

fn excerpt(text: &str) -> String {
    let text = text.trim();
    let mut cut: String = text.chars().take(EXCERPT_CHARS).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    cut
}

fn answered(ticket: &Ticket, question: &Comment) -> bool {
    ticket
        .comments
        .iter()
        .any(|reply| reply.parent_id.as_ref() == Some(&question.id) && reply.answer.is_some())
}

fn comment_kind(ticket: &Ticket, comment: &Comment, reader: &Reader<'_>) -> Option<NoticeKind> {
    if comment.author == reader.name || comment.answer.is_some() || comment.recorded_by.is_some() {
        return None;
    }
    let own = reader.owns(&comment.author, comment.owner.as_deref());
    let assigned = ticket.assignee.as_deref() == Some(reader.name);
    if comment.question.is_some() {
        return (own || assigned).then_some(NoticeKind::Question);
    }
    if mentions(&comment.body, reader.handle) {
        return Some(NoticeKind::Mention);
    }
    let in_thread = comment.parent_id.as_ref().is_some_and(|root| {
        ticket.comments.iter().any(|other| {
            other.author == reader.name
                && (&other.id == root || other.parent_id.as_ref() == Some(root))
        })
    });
    if in_thread {
        return Some(NoticeKind::Reply);
    }
    // What an agent of theirs writes on a ticket they only opened is its log.
    (assigned || (ticket.created_by == reader.name && !own)).then_some(NoticeKind::Comment)
}

fn activity_kind(ticket: &Ticket, entry: &Activity, reader: &Reader<'_>) -> Option<NoticeKind> {
    if entry.actor == reader.name {
        return None;
    }
    let given = entry
        .changes
        .iter()
        .flatten()
        .any(|change| change.field == "assignee" && change.to.as_str() == Some(reader.name));
    if given && ticket.assignee.as_deref() == Some(reader.name) {
        return Some(NoticeKind::Assigned);
    }
    (entry.kind == "ticket.created" && mentions(&ticket.description, reader.handle))
        .then_some(NoticeKind::Mention)
}

/// Everything on `ticket` that asks for the reader's attention.
pub fn notices(ticket: &Ticket, reader: &Reader<'_>) -> Vec<Notice> {
    if ticket.deleted_at.is_some() {
        return Vec::new();
    }
    let notice = |id: &str, kind, by: &str, owner: &Option<String>, at: &str| Notice {
        id: id.to_string(),
        kind,
        ticket_id: ticket.id.clone(),
        ticket_key: ticket.key.clone(),
        ticket_title: ticket.title.clone(),
        text: String::new(),
        by: by.to_string(),
        owner: owner.clone(),
        comment_id: None,
        at: at.to_string(),
        read: false,
        board: None,
    };
    let from_comments = ticket.comments.iter().filter_map(|comment| {
        let kind = comment_kind(ticket, comment, reader)?;
        Some(Notice {
            text: excerpt(&comment.body),
            comment_id: Some(comment.id.clone()),
            read: comment.question.is_some() && answered(ticket, comment),
            ..notice(
                &comment.id,
                kind,
                &comment.author,
                &comment.owner,
                &comment.created_at,
            )
        })
    });
    let from_activity = ticket.activity.iter().filter_map(|entry| {
        let kind = activity_kind(ticket, entry, reader)?;
        Some(Notice {
            text: match kind {
                NoticeKind::Mention => excerpt(&ticket.description),
                _ => String::new(),
            },
            ..notice(&entry.id, kind, &entry.actor, &entry.owner, &entry.at)
        })
    });
    from_comments.chain(from_activity).collect()
}

/// The notices one `kanban::on-change` event makes for the person of this
/// machine. On the team board they are `handle` to the others and `user` in
/// the event.
pub fn notices_of_change(change: &Value, handle: &str, people: &[String]) -> Vec<Value> {
    let team = change.get("board").is_some();
    let Some(ticket) = change
        .get("ticket")
        .and_then(|ticket| serde_json::from_value::<Ticket>(ticket.clone()).ok())
    else {
        return Vec::new();
    };
    let id_at = |key: &str| change[key]["id"].as_str().unwrap_or_default();
    let new = [id_at("comment"), id_at("activity")];
    let reader = Reader {
        name: ME,
        handle,
        here: (!team).then_some(people),
    };
    notices(&ticket, &reader)
        .into_iter()
        .filter(|notice| new.contains(&notice.id.as_str()) && !notice.read)
        .filter_map(|mut notice| {
            notice.board = team.then_some(Which::Team);
            serde_json::to_value(notice).ok()
        })
        .collect()
}

/* ── what was seen ────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Seen {
    /// Nothing before it is a notice: the board is older than the inbox, or
    /// than the member.
    #[serde(default)]
    from: String,
    /// Everything up to it was read.
    #[serde(default)]
    until: String,
    #[serde(default)]
    read: Vec<String>,
}

type SeenBy = HashMap<String, Seen>;

fn file(ctx: &Ctx) -> PathBuf {
    ctx.store.config().data_path_resolved().join("inbox.json")
}

/// A missing file is the default; one that cannot be read is an error, never
/// overwritten.
pub(crate) async fn read_json<T: Default + serde::de::DeserializeOwned>(
    file: &Path,
) -> Result<T, String> {
    match tokio::fs::read(file).await {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|error| format!("{} is not valid: {error}", file.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("cannot read {}: {error}", file.display())),
    }
}

/// Write to a sibling temp file only this user can read, then rename.
pub(crate) async fn write_private<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot write {}: {error}", file.display());
    if let Some(folder) = file.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(failed)?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    let temp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut out = options.open(&temp).await.map_err(failed)?;
    tokio::io::AsyncWriteExt::write_all(&mut out, &body)
        .await
        .map_err(failed)?;
    out.sync_all().await.map_err(failed)?;
    drop(out);
    tokio::fs::rename(&temp, file).await.map_err(failed)
}

/// The first start with an inbox: what is on the board already is not news.
pub async fn start(ctx: &Ctx) -> Result<(), String> {
    let _serialized = ctx.inbox.lock().await;
    let file = file(ctx);
    let mut seen: SeenBy = read_json(&file).await?;
    if seen.contains_key(ME) {
        return Ok(());
    }
    let from = crate::board::now();
    seen.insert(
        ME.into(),
        Seen {
            until: from.clone(),
            from,
            ..Seen::default()
        },
    );
    write_private(&file, &seen).await
}

/* ── functions ────────────────────────────────────────────────────────── */

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct InboxInput {
    /// Only the ones not read yet.
    #[serde(default)]
    pub unread: bool,
    /// At most this many, newest first. Default 50, at most 200.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Inbox {
    /// Newest first.
    pub notices: Vec<Notice>,
    /// How many are not read, whatever `limit` says.
    pub unread: u64,
}

pub const LIMIT: usize = 50;

pub fn limit_of(limit: Option<usize>) -> usize {
    limit.unwrap_or(LIMIT).clamp(1, 200)
}

struct Person {
    name: String,
    handle: String,
    /// Set for the person of this machine.
    here: Option<Vec<String>>,
    /// When a member joined.
    joined: Option<String>,
}

async fn person(ctx: &Ctx) -> Result<Person, Error> {
    if let Some(member) = members::acting() {
        return Ok(Person {
            handle: member.name.clone(),
            name: member.name,
            here: None,
            joined: Some(member.joined),
        });
    }
    let team = ctx.members.roster();
    Ok(Person {
        name: ME.into(),
        handle: team.host.clone().unwrap_or_default(),
        here: Some(team.people()),
        joined: None,
    })
}

/// Every notice for `person`, newest first, with what they have read marked.
fn collect(board: &Board, person: &Person, seen: &Seen) -> Vec<Notice> {
    let reader = Reader {
        name: &person.name,
        handle: &person.handle,
        here: person.here.as_deref(),
    };
    let from = person.joined.as_ref().unwrap_or(&seen.from);
    let mut found: Vec<Notice> = board
        .tickets
        .values()
        .flat_map(|ticket| notices(ticket, &reader))
        .filter(|notice| &notice.at > from)
        .map(|mut notice| {
            notice.read |= notice.at <= seen.until || seen.read.contains(&notice.id);
            notice
        })
        .collect();
    newest_first(&mut found);
    found
}

pub fn newest_first(notices: &mut [Notice]) {
    notices.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
}

fn unread(notices: &[Notice]) -> u64 {
    notices.iter().filter(|notice| !notice.read).count() as u64
}

pub async fn list(ctx: Arc<Ctx>, input: InboxInput) -> Result<Inbox, Error> {
    let person = person(&ctx).await?;
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let mut seen: SeenBy = read_json(&file(&ctx)).await.map_err(Error::Handler)?;
    let mut notices = collect(
        &board,
        &person,
        &seen.remove(&person.name).unwrap_or_default(),
    );
    let unread = unread(&notices);
    notices.retain(|notice| !input.unread || !notice.read);
    notices.truncate(limit_of(input.limit));
    Ok(Inbox { notices, unread })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ReadInput {
    /// These notices, by id.
    #[serde(default)]
    pub ids: Vec<String>,
    /// Every notice up to this time: the `at` of the newest one shown.
    #[serde(default)]
    pub up_to: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadResult {
    /// How many are still not read.
    pub unread: u64,
}

pub async fn read(ctx: Arc<Ctx>, input: ReadInput) -> Result<ReadResult, Error> {
    let person = person(&ctx).await?;
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let _serialized = ctx.inbox.lock().await;
    let file = file(&ctx);
    let mut all: SeenBy = read_json(&file).await.map_err(Error::Handler)?;
    let seen = all.entry(person.name.clone()).or_default();
    if let Some(up_to) = input.up_to.filter(|up_to| *up_to > seen.until) {
        seen.until = up_to;
    }
    for id in input.ids {
        if !seen.read.contains(&id) {
            seen.read.push(id);
        }
    }
    let extra = seen.read.len().saturating_sub(READ_MAX);
    seen.read.drain(..extra);
    let unread = unread(&collect(&board, &person, seen));
    write_private(&file, &all).await.map_err(Error::Handler)?;
    Ok(ReadResult { unread })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ticket(fields: Value) -> Ticket {
        let mut base = json!({
            "id": "t-1", "key": "TEAM-1", "title": "Login", "status": "todo", "priority": "low",
            "created_at": "1", "updated_at": "1", "created_by": "bruno",
        });
        for (key, value) in fields.as_object().unwrap() {
            base[key] = value.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    fn comment(id: &str, author: &str, owner: Option<&str>, extra: Value) -> Value {
        let mut base = json!({
            "id": id, "ticket_id": "t-1", "body": "text", "author": author, "created_at": "2",
        });
        if let Some(owner) = owner {
            base["owner"] = json!(owner);
        }
        for (key, value) in extra.as_object().unwrap() {
            base[key] = value.clone();
        }
        base
    }

    const ANA: Reader = Reader {
        name: "ana",
        handle: "ana",
        here: None,
    };

    fn kinds(ticket: &Ticket, reader: &Reader<'_>) -> Vec<(String, NoticeKind)> {
        notices(ticket, reader)
            .into_iter()
            .map(|notice| (notice.id, notice.kind))
            .collect()
    }

    #[test]
    fn a_name_is_mentioned_as_a_word() {
        for text in ["@ana look", "ask @Ana.", "(@ana)", "@ana, @bruno", "e @ANA"] {
            assert!(mentions(text, "ana"), "{text}");
        }
        for text in ["ana", "@anabel", "@ana-2", "@ana.souza", "mail@ana", "@"] {
            assert!(!mentions(text, "ana"), "{text}");
        }
        assert!(!mentions("@ hello", ""), "a local board has no names");
    }

    #[test]
    fn a_comment_counts_once_for_the_strongest_reason() {
        let theirs = ticket(json!({
            "assignee": "ana",
            "comments": [
                comment("mine", "ana", None, json!({})),
                comment("plain", "bruno", None, json!({})),
                comment("named", "bruno", None, json!({ "body": "@ana ?" })),
                comment("thread", "bruno", None, json!({ "parent_id": "mine" })),
            ],
        }));
        assert_eq!(
            kinds(&theirs, &ANA),
            [
                ("plain".into(), NoticeKind::Comment),
                ("named".into(), NoticeKind::Mention),
                ("thread".into(), NoticeKind::Reply),
            ]
        );
    }

    #[test]
    fn the_opener_hears_of_others_and_not_of_their_own_agents() {
        let opened = ticket(json!({
            "created_by": "ana",
            "comments": [
                comment("own", "tech-lead", Some("ana"), json!({})),
                comment("other", "tech-lead", Some("bruno"), json!({})),
            ],
        }));
        assert_eq!(
            kinds(&opened, &ANA),
            [("other".into(), NoticeKind::Comment)]
        );

        let people = ["user".to_string(), "bruno".to_string()];
        let host = Reader {
            name: ME,
            handle: "clara",
            here: Some(&people),
        };
        let opened = ticket(json!({
            "created_by": "user",
            "comments": [
                comment("own", "tech-lead", None, json!({})),
                comment("person", "bruno", None, json!({})),
                comment("other", "tech-lead", Some("bruno"), json!({})),
            ],
        }));
        assert_eq!(
            kinds(&opened, &host),
            [
                ("person".into(), NoticeKind::Comment),
                ("other".into(), NoticeKind::Comment),
            ]
        );
    }

    #[test]
    fn a_question_waits_for_its_agents_person_until_it_is_answered() {
        let question = json!({ "session_id": "s", "question_id": "q", "questions": [], "about": null, "asked_at": 1 });
        let mut asked = ticket(json!({
            "comments": [comment("ask", "tech-lead", Some("ana"), json!({ "question": question }))],
        }));
        let bruno = Reader {
            name: "bruno",
            handle: "bruno",
            here: None,
        };
        assert_eq!(kinds(&asked, &ANA), [("ask".into(), NoticeKind::Question)]);
        assert_eq!(kinds(&asked, &bruno), [], "bruno only opened the ticket");
        assert!(!notices(&asked, &ANA)[0].read);
        let answer = json!({ "parent_id": "ask", "answer": { "answer_text": "a", "by": null, "outcome": "answered" } });
        asked
            .comments
            .push(serde_json::from_value(comment("a", "bruno", None, answer)).unwrap());
        assert!(notices(&asked, &ANA)[0].read, "nothing waits any more");
    }

    #[test]
    fn an_assignment_counts_while_it_holds_and_not_when_it_is_your_own() {
        let given = |actor: &str, assignee: &str| {
            ticket(json!({
                "assignee": assignee,
                "activity": [{
                    "id": "a-1", "ticket_id": "t-1", "seq": 1, "type": "ticket.updated", "actor": actor, "at": "2",
                    "changes": [{ "field": "assignee", "from": null, "to": "ana" }],
                }],
            }))
        };
        assert_eq!(
            kinds(&given("bruno", "ana"), &ANA),
            [("a-1".into(), NoticeKind::Assigned)]
        );
        assert_eq!(kinds(&given("ana", "ana"), &ANA), []);
        assert_eq!(kinds(&given("bruno", "bruno"), &ANA), [], "given on");
    }

    #[test]
    fn a_change_gives_only_what_is_new_in_it() {
        let whole = ticket(json!({
            "assignee": "user",
            "comments": [
                comment("old", "bruno", None, json!({})),
                comment("new", "bruno", None, json!({})),
            ],
        }));
        let change = json!({
            "event": "comment.created", "board": "team",
            "ticket": whole, "comment": { "id": "new" }, "activity": { "id": "x" },
        });
        let found = notices_of_change(&change, "ana", &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["id"], "new");
        assert_eq!(found[0]["board"], "team");
        assert!(notices_of_change(&json!({ "event": "config.updated" }), "ana", &[]).is_empty());
    }
}
