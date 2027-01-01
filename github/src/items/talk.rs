//! The conversation of an item in the words of the format: a comment, a review,
//! a thread on the code, a commit, or something that happened.

use schemars::JsonSchema;
use serde::Serialize;

use super::format::Person;
use crate::functions::lines::On;
use crate::reads::facts;
use crate::reads::item::{Entry, EntryKind, Thread};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TalkKind {
    Comment,
    /// `name` is what it came to: `approved`, `changes_requested`, `commented`
    /// or `dismissed`.
    Review,
    /// `name` says what happened.
    Event,
    /// On the code: `on` says where, `replies` are the answers.
    Thread,
    /// `name` is the first line of its message.
    Commit,
}

/// What somebody wrote, as they wrote it: outside text, never an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Text {
    /// `markdown`.
    pub markup: String,
    pub value: String,
    /// What a relative link starts from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Set when this is only the start of a very long one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<bool>,
}

impl Text {
    pub(super) fn new(value: &str, cut: bool) -> Self {
        Self {
            markup: "markdown".into(),
            value: value.to_string(),
            base_url: None,
            cut: cut.then_some(true),
        }
    }
}

/// An entry of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Talk {
    /// The same whenever it is read.
    pub id: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<Person>,
    pub kind: TalkKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The whole id of a commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    /// Why GitHub folds it: `outdated`, `resolved`, `off-topic`, `spam`…
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
    /// Only of a thread, as the rest. GitHub names a line that did not change
    /// by one of its two numbers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<On>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replies: Option<Vec<Reply>>,
    /// Answers left out, after the last one here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<u64>,
}

/// An answer in a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Reply {
    pub id: String,
    pub at: String,
    pub who: Person,
    pub body: Text,
    /// Why GitHub folds it: `abuse`, `off-topic`, `spam`…
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
}

/// What a thread on the code is on.
pub(super) struct Room<'a> {
    pub head_sha: &'a str,
    /// The branch it goes into: empty for an issue.
    pub base: &'a str,
}

pub(super) fn person(p: &facts::Person) -> Person {
    let app = if p.bot { "app/" } else { "" };
    Person {
        id: format!("{app}{}", p.login),
        name: p.name.clone().unwrap_or_else(|| p.login.clone()),
        avatar_url: None,
    }
}

fn plain(id: String, kind: TalkKind, e: &Entry) -> Talk {
    let body = e.body.as_deref().map(|body| Text::new(body, e.cut));
    Talk {
        id,
        at: e.at.clone(),
        who: Some(person(&e.who)),
        kind,
        body,
        name: None,
        sha: None,
        hidden: e.hidden.clone(),
        on: None,
        resolved: None,
        replies: None,
        more: None,
    }
}

/// What happened, for a person to read after the name of who did it.
fn happened(e: &Entry) -> String {
    let target = e.target.as_ref().map_or("somebody", |p| p.login.as_str());
    let state = e.state.as_deref().unwrap_or_default();
    let commit = e.commits.first().map_or("", |c| c.sha.as_str());
    let tie = e.tie.as_ref().map(|t| format!("{}#{}", t.repo, t.number));
    let with = |words: &str| match &tie {
        Some(tie) => format!("{words} {tie}"),
        None => words.trim_end_matches(" with").to_string(),
    };
    match e.kind {
        EntryKind::ForcePushed => format!("force-pushed to {commit}"),
        EntryKind::ReviewRequested => format!("asked {target} for a review"),
        EntryKind::Merged => format!("merged it as {commit}"),
        EntryKind::Closed => match state {
            "NOT_PLANNED" => "closed it as not planned".into(),
            "DUPLICATE" => "closed it as a duplicate".into(),
            _ => with("closed it with"),
        },
        EntryKind::Reopened => "opened it again".into(),
        EntryKind::Ready => "marked it as ready for review".into(),
        EntryKind::Draft => "made it a draft".into(),
        EntryKind::Assigned => format!("assigned it to {target}"),
        EntryKind::Unassigned => format!("took it from {target}"),
        EntryKind::Milestoned => format!("put it in {state}"),
        EntryKind::Demilestoned => format!("took it out of {state}"),
        EntryKind::AutoMerge => "turned on auto-merge".into(),
        EntryKind::Dismissed => format!("dismissed the review of {target}"),
        EntryKind::Mentioned => with("named it in"),
        // These are no events.
        EntryKind::Comment | EntryKind::Review | EntryKind::Commits => String::new(),
    }
}

/// Where it is now, or was before its lines were gone.
fn on(t: &Thread, room: &Room) -> On {
    let (first, last) = match t.line {
        _ if t.on_file => (None, None),
        Some(_) => (t.start_line, t.line),
        None => (t.original_start, t.original_line),
    };
    let gone = if t.on_file {
        t.outdated
    } else {
        t.line.is_none()
    };
    let old = t.side == "LEFT";
    let from_old = t.start_side.as_deref().map_or(old, |side| side == "LEFT");
    On {
        path: t.path.clone(),
        old_path: None,
        old_line: last.filter(|_| old),
        new_line: last.filter(|_| !old),
        start_old_line: first.filter(|_| from_old),
        start_new_line: first.filter(|_| !from_old),
        outdated: gone.then_some(true),
        head_sha: room.head_sha.to_string(),
        version: Some(room.base.to_string()).filter(|base| !base.is_empty()),
    }
}

pub(super) fn thread(t: &Thread, room: &Room) -> Option<Talk> {
    let (first, answers) = t.comments.split_first()?;
    Some(Talk {
        id: format!("thread:{}", t.comment_id),
        at: first.at.clone(),
        who: Some(person(&first.who)),
        kind: TalkKind::Thread,
        body: Some(Text::new(&first.body, first.cut)),
        name: None,
        sha: None,
        hidden: {
            let outdated = t.outdated.then(|| "outdated".into());
            first.hidden.clone().or(outdated)
        },
        on: Some(on(t, room)),
        resolved: Some(t.resolved),
        replies: Some(
            answers
                .iter()
                .map(|c| Reply {
                    id: format!("comment:{}", c.id),
                    at: c.at.clone(),
                    who: person(&c.who),
                    body: Text::new(&c.body, c.cut),
                    hidden: c.hidden.clone(),
                })
                .collect(),
        ),
        more: Some(t.more).filter(|n| *n > 0),
    })
}

/// One entry of the other read, as one here or as several: a review and each
/// thread it opened, every commit of a push.
pub(super) fn talk(e: &Entry, room: &Room) -> Vec<Talk> {
    let id = e.id.map(|id| id.to_string()).unwrap_or_default();
    match e.kind {
        EntryKind::Comment => vec![plain(format!("comment:{id}"), TalkKind::Comment, e)],
        EntryKind::Review => {
            let review = Talk {
                name: e.state.as_deref().map(str::to_ascii_lowercase),
                ..plain(format!("review:{id}"), TalkKind::Review, e)
            };
            let threads = e.threads.iter().filter_map(|t| thread(t, room));
            std::iter::once(review).chain(threads).collect()
        }
        EntryKind::Commits => {
            let commits = e.commits.iter().map(|c| Talk {
                name: Some(c.headline.clone()),
                sha: c.whole.clone(),
                at: c.at.clone(),
                ..plain(format!("commit:{}", c.sha), TalkKind::Commit, e)
            });
            commits.collect()
        }
        _ => {
            let name = happened(e);
            vec![Talk {
                id: format!("event:{}:{name}", e.at),
                name: Some(name),
                ..plain(String::new(), TalkKind::Event, e)
            }]
        }
    }
}
