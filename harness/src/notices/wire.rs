//! What the notices' functions and their event take and answer: the ids, the
//! words of the catalogue and the types.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PRESENT_ID: &str = "harness::notices::present";
pub const PRESENT_DESC: &str = "Internal: a console says that it is there, { device_id, used_at_ms_ago?, chats, \
     shows: { sound, system, only_needs_you }, gone? }: when it starts, when it begins or stops being \
     in use, when the conversations on screen in a window in front change, when it goes (gone: true), \
     every 30 s while in use, and again after harness::on-ready. device_id is one per browser. \
     used_at_ms_ago is how long ago it was used last, never a time of day. Answers { ok, open }, the \
     notices that are open; ok is false while the harness is starting: say it again then.";
pub const SHOWN_ID: &str = "harness::notices::shown";
pub const SHOWN_DESC: &str = "Internal: a console showed notice { id, revision } on { device_id }. Without this \
     within 10 s of a harness::notices::on-changed that names the device in ring, the next way is \
     tried. Answers { ok }, false while the harness is starting: say it again then.";
pub const LIST_ID: &str = "harness::notices::list";
pub const LIST_DESC: &str = "Internal: the notices that are open, { notices, revision }, the last changed one last: \
     { id, session_id, kind: needs-you | done | failed | limit, asks?: approval | input, \
     revision, news, at_ms, chats? }. asks says what a needs-you waits for. news is the revision that \
     last brought something new: a notice closed or rung at that one or later stays so. chats names \
     the conversations of a bundle of done ones. A notice holds no title and no word of a conversation.";
pub const ON_CHANGED_FN: &str = "harness::notices::on-changed";
pub const ON_CHANGED_DESC: &str = "A notice has to be shown (op show) or has to go (op take-back): { event_id, op, notice, ring?, \
     show_on? }. event_id is the same when the same is told again, and another one when another device \
     is to ring. ring is the one device that shows it and makes the sound; show_on all: every open \
     console shows it, and only ring makes a sound. With neither, a notice that is shown somewhere \
     changed, and nobody is told. notice.revision rises with every change. For UIs and infrastructure \
     only: agents cannot observe it.";

/// What a notice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Something in it waits on the person.
    NeedsYou,
    Done,
    Failed,
    /// It stands at a usage limit and does not carry on by itself.
    Limit,
}

impl Kind {
    pub(crate) fn needs_person(self) -> bool {
        self != Self::Done
    }
}

/// What a conversation that needs the person waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Asks {
    Approval,
    Input,
}

/// One line to show. The words are the client's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Notice {
    /// Stays the same while the conversation's notice is replaced.
    pub id: String,
    /// The main conversation; of a bundle, the first one.
    pub session_id: String,
    pub kind: Kind,
    /// Only of `needs-you`: `approval` when one of the things that wait is an
    /// approval or a permission, else `input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<Asks>,
    /// Rises with every change, also over a restart.
    pub revision: u64,
    /// The revision that last brought something new. Those after it only lost a
    /// conversation, or wait for something else: who showed, closed or rang one
    /// of them did so for this.
    pub news: u64,
    /// When it happened (epoch ms, the harness's clock).
    pub at_ms: i64,
    /// The conversations of a bundle of `done` ones; absent for one alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<String>,
}

impl Notice {
    pub(crate) fn members(&self) -> &[String] {
        if self.chats.is_empty() {
            std::slice::from_ref(&self.session_id)
        } else {
            &self.chats
        }
    }

    pub(crate) fn set_members(&mut self, chats: Vec<String>) {
        if let Some(first) = chats.first() {
            self.session_id = first.clone();
        }
        self.chats = if chats.len() > 1 { chats } else { Vec::new() };
    }
}

/// What the person lets a device do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Shows {
    /// It makes sounds.
    #[serde(default)]
    pub sound: bool,
    /// It shows the system's notices.
    #[serde(default)]
    pub system: bool,
    /// Only what needs the person.
    #[serde(default)]
    pub only_needs_you: bool,
}

impl Default for Shows {
    /// What a console does for a person who set nothing.
    fn default() -> Self {
        Self {
            sound: true,
            system: false,
            only_needs_you: false,
        }
    }
}

impl Shows {
    /// Whether it does anything at all about `kind`.
    pub(crate) fn any(&self, kind: Kind) -> bool {
        (self.sound || self.system) && (kind.needs_person() || !self.only_needs_you)
    }
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PresentRequest {
    /// One per browser, not per tab.
    pub device_id: String,
    /// How long ago a key, a click or a touch came last, in milliseconds.
    /// Absent: not since it was opened.
    #[serde(default)]
    pub used_at_ms_ago: Option<u64>,
    /// The conversations on screen in a window that is in front.
    #[serde(default)]
    pub chats: Vec<String>,
    #[serde(default)]
    pub shows: Shows,
    /// The console is closing.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PresentResponse {
    /// False while the harness is starting: `open` says nothing then.
    pub ok: bool,
    /// The notices that are open.
    pub open: Vec<Notice>,
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ShownRequest {
    pub device_id: String,
    /// The notice, and the revision of it that was shown.
    pub id: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ShownResponse {
    /// False while the harness is starting.
    pub ok: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListRequest {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    pub notices: Vec<Notice>,
    /// Of the last change of any notice.
    pub revision: u64,
}

/// Whether a notice has to be shown or has to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeOp {
    Show,
    TakeBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShowOn {
    All,
}

/// `harness::notices::on-changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    /// This event: the notice, its revision, and who is to show it how.
    pub event_id: String,
    pub op: ChangeOp,
    pub notice: Notice,
    /// The one device that shows it and makes the sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ring: Option<String>,
    /// `all`: every open console shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_on: Option<ShowOn>,
}

impl ChangedEvent {
    pub(crate) fn of(op: ChangeOp, notice: Notice, ring: Option<String>, all: bool) -> Self {
        let change = match op {
            ChangeOp::Show => "show",
            ChangeOp::TakeBack => "take-back",
        };
        let mut event_id = format!("{}:{}:{change}", notice.id, notice.revision);
        for more in ring.as_deref().into_iter().chain(all.then_some("all")) {
            event_id.push(':');
            event_id.push_str(more);
        }
        Self {
            event_id,
            op,
            notice,
            ring,
            show_on: all.then_some(ShowOn::All),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: an observer that acts once on each event missing that another
    // device is asked now.
    #[test]
    fn what_is_told_again_has_the_same_event_id_and_nothing_else_has() {
        let id = |op, revision, ring: Option<&str>, all| {
            let notice = Notice {
                id: "n7".into(),
                session_id: "s_1".into(),
                kind: Kind::Failed,
                asks: None,
                revision,
                news: 7,
                at_ms: 7,
                chats: Vec::new(),
            };
            ChangedEvent::of(op, notice, ring.map(String::from), all).event_id
        };
        let first = id(ChangeOp::Show, 7, Some("desk"), false);
        assert_eq!(first, id(ChangeOp::Show, 7, Some("desk"), false));
        let others = [
            id(ChangeOp::Show, 7, Some("laptop"), false),
            id(ChangeOp::Show, 7, Some("desk"), true),
            id(ChangeOp::Show, 7, None, true),
            id(ChangeOp::Show, 7, None, false),
            id(ChangeOp::Show, 8, Some("desk"), false),
            id(ChangeOp::TakeBack, 7, None, false),
        ];
        let all: std::collections::BTreeSet<_> = others.iter().chain([&first]).collect();
        assert_eq!(all.len(), others.len() + 1, "{all:?}");
    }
}
