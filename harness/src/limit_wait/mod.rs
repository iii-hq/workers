//! A chat whose answer hit its provider's usage limit waits for the limit to
//! come back and carries on by itself, once, with every client closed. One whose
//! message nobody sits in front of (`options.carry_on` of its send) does so for a
//! provider that is away and an expired sign-in too ([`NotReady`]).
//!
//! One [`Wait`] per chat, durable in the state scope [`store::SCOPE`], for as
//! long as the chat's last answer failed at a limit:
//! - [`decide`] says what the record becomes when a turn ends. No clock, no
//!   store: every rule is tested there.
//! - [`turns`] hears from every turn that starts or ends.
//! - [`run`](mod@run) starts what is due, as `harness::retry` does.
//! - [`tell`] says so to the conversation that started the chat as a sub-agent.
//! - [`control`] is what a person does about a wait.
//! - [`check`](mod@check) says whether a chat could run now.
//!
//! Where two could write one record (a press while the chat carries on), each
//! write is a compare-and-set, so one of them wins and the record says which.
//! As with [`crate::locks`], that is for one harness process.

mod account;
mod check;
mod control;
mod decide;
mod run;
mod store;
mod tell;
mod turns;
mod usage;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) use account::{GONE, TryAccount, may_start_on, tell_moved, try_account};
pub(crate) use check::known_limit;
pub use check::{CheckRequest, CheckResponse, NotReady, check};
pub use control::{
    CarryOnRequest, DontWaitRequest, LimitsListRequest, LimitsListResponse, WaitingForLimit,
    WaitingForProvider, WaitsFor, carry_on, dont_wait, list,
};
pub(crate) use control::{
    EndNoted, end_noted, for_a_send, setting_changed, sign_in_changed, stopped, waiting,
    waiting_after,
};
pub use run::run;
pub use store::SCOPE;
pub use turns::recover;
pub(crate) use turns::{
    consults, foreign_turn_ended, forget, holds_report, is_sign_in, may_wait, starting, turn_ended,
};

pub const LIST_ID: &str = "harness::usage-limits::list";
pub const LIST_DESC: &str = "Internal control-plane: the chats that stand at their provider's usage limit, \
     { waits: [...] }, or only the one named (`session_id`). Each says until when it waits, or why it \
     does not carry on by itself. `provider_waits` are those a send asked to carry on whose provider is \
     away or wants a sign-in. A chat leaves the list when an answer gets through.";
pub const CHECK_ID: &str = "harness::usage-limits::check";
pub const CHECK_DESC: &str = "Internal control-plane: whether a message sent now would meet a usage limit the \
     harness knows of. For a chat, `session_id`; for a new one, or a chat whose model may be another by \
     now, `provider` and `model`, with `harness` and `account` where it has them. `answered_at_ms`: a \
     limit met by then is lifted. `{ ready: true, met_at_ms? }`, also when nothing is known, or `{ ready: \
     false, reason, until_ms?, provider_named?, met_at_ms }`: ask again at `until_ms`; absent, nobody \
     knows when. A chat that waits for a provider that is away, or for a sign-in, says so too \
     (`reason`). Starts and changes nothing.";
pub const CARRY_ON_ID: &str = "harness::usage-limits::carry-on";
pub const CARRY_ON_DESC: &str = "Internal control-plane: a chat that stands at a usage limit carries on by itself \
     when the limit is back (`resets_at_ms`), whatever the setting says. `turn_id` is the failed turn \
     the person saw. Refused with `limit_changed` when the chat no longer stands there, `limit_is_back` \
     when the time has passed or is unknown (use harness::retry), and `unsupported_by_harness` when the \
     chat cannot carry on by itself (`can_carry_on: false`). Returns the wait.";
pub const DONT_WAIT_ID: &str = "harness::usage-limits::dont-wait";
pub const DONT_WAIT_DESC: &str = "Internal control-plane: a chat stops waiting for its usage limit, its provider or \
     a sign-in and does not start by itself; harness::stop on a waiting chat does the same. `by: \"send\"`: \
     only a wait that a send asked for (`options.carry_on`). Safe to repeat. Returns the wait, or null \
     when there is none.";
pub const ON_CHANGED_FN: &str = "harness::usage-limits::on-changed";
pub const ON_CHANGED_DESC: &str = "A chat hit a usage limit, waits for it, tries again or is past it: { session_id, \
     wait, provider_wait? }, `wait` null once an answer got through. `provider_wait` instead: it waits \
     for its provider or a sign-in. For UIs and infrastructure only (filter on \
     input.session_id): agents cannot observe it.";

/// What a chat at a usage limit does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitState {
    /// It carries on by itself at `due_at_ms`.
    Waiting,
    /// It starts only when a person starts it.
    Off,
    /// The limit still held at the last of its tries: it no longer starts by itself.
    GaveUp,
    /// It could not start within a day of its time: it no longer starts by itself.
    Late,
}

/// Who asked a chat to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskedBy {
    /// The Chat setting `limits.carry_on`.
    Setting,
    /// A person, for this chat (`harness::usage-limits::carry-on`).
    Person,
    /// The send of the message it answers (`options.carry_on`): a schedule's, say.
    Send,
}

/// Who started the turn that tries a limit again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Trier {
    /// The harness, when the wait was over.
    Harness,
    /// Anyone else: a retry, a message, a notification.
    #[default]
    Person,
}

/// A chat whose last answer failed at its provider's usage limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LimitWait {
    pub session_id: String,
    /// The turn that failed at the limit last.
    pub turn_id: String,
    /// The harness that ran it; absent for iii's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The account it ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// What it stands at; absent for a usage limit.
    #[serde(default, skip_serializing_if = "NotReady::is_limit")]
    pub reason: NotReady,
    /// The limit's window: `five_hour` or `week`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// When the chat first hit the limit (epoch ms), kept over refused tries.
    pub since_ms: i64,
    /// When the limit is back (epoch ms), as the provider said last; absent
    /// when it said nothing that still holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    pub state: WaitState,
    pub by: AskedBy,
    /// When it carries on (epoch ms), only while `waiting`. In the past,
    /// something else holds it (it is archived, a card is open, a worker it
    /// needs is away) and it looks again every minute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at_ms: Option<i64>,
    /// Which of its tries without a time from the provider comes next (from 0);
    /// absent while it waits for a time the provider named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u8>,
    /// A turn runs that tries the limit again, and who started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trying: Option<Trier>,
    /// How often the harness has tried again in vain.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tries: u32,
    /// When the limit was last tried again (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tried_at_ms: Option<i64>,
    /// The chat can carry on by itself. False: its harness can't run a failed
    /// answer again (`harness::retry` refuses it then), or it is a side chat
    /// that consults another harness's conversation.
    pub can_carry_on: bool,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// The stored record: what clients see, and what only the harness needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Wait {
    #[serde(flatten)]
    shown: LimitWait,
    /// Tries refused in a row, whoever started them.
    #[serde(default)]
    refused: u32,
    /// The person said not to wait: switching the setting on leaves it so.
    #[serde(default)]
    person_said_no: bool,
    /// When a person or the setting last ended the wait ([`Wait::ended_since`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended_at_ms: Option<i64>,
    /// The person asked it to wait while a turn was trying the limit: they mean
    /// the limit that turn meets, however long it ran before.
    #[serde(default)]
    asked_meanwhile: bool,
    /// The account it goes on with: the one that hit the limit, or the one the
    /// person saw when they asked it to wait, or the one the person's automatic
    /// rule moved it to. On another one ([`account`]), nothing starts by itself.
    #[serde(default)]
    picked: Option<String>,
    /// When a turn last ended at the limit ([`Wait::met_at_ms`]).
    #[serde(default)]
    met_at_ms: Option<i64>,
    /// Since when it tries without a time from the provider.
    #[serde(default)]
    untimed_since_ms: Option<i64>,
    /// When a turn of another chat began that got an answer where this limit
    /// was met. After [`Wait::met_at_ms`], the limit may be over.
    #[serde(default)]
    room_at_ms: Option<i64>,
    /// It looks before its time because of that: what it goes back to.
    #[serde(default)]
    early: Option<Early>,
    /// How often a reading of its account's usage had it look early, for this limit.
    #[serde(default, skip_serializing_if = "is_zero")]
    early_tries: u32,
    /// The rule moved it to [`Wait::picked`], and it hasn't started there yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    moved: Option<Moved>,
    /// The conversation that started the chat as a sub-agent, as long as it is
    /// still to hear that the chat waits ([`tell`]).
    #[serde(default)]
    to_tell: Option<String>,
    /// The one that has heard of this limit: it hears of it once.
    #[serde(default)]
    told: Option<String>,
}

/// How a chat waited before the person's rule moved it ([`decide::move_to`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Moved {
    from: String,
    due_at_ms: i64,
    step: Option<u8>,
    refused: u32,
    /// The chat says that it carried on there.
    #[serde(default)]
    told: bool,
}

/// What a chat waited for before it looked early ([`decide::room_again`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Early {
    due_at_ms: i64,
    step: Option<u8>,
}

impl Wait {
    /// When the limit was last met. Not `last_tried_at_ms`, which a try that
    /// has just begun moves too, and one that never got through.
    fn met_at_ms(&self) -> i64 {
        self.met_at_ms.unwrap_or(self.shown.since_ms)
    }

    /// Whether it was ended after `asked_at`, when somebody asked for the turn that ends
    /// now to be carried on: by a person whoever asked, by the setting where only `news`
    /// did. What a send asks for outlasts the setting.
    fn ended_since(&self, asked_at: Option<i64>, news: bool) -> bool {
        let after = |ended_at| asked_at.is_none_or(|asked_at| ended_at >= asked_at);
        (self.person_said_no || news) && self.ended_at_ms.is_some_and(after)
    }

    /// Until when other chats have to know of it (epoch ms).
    fn matters_until(&self) -> i64 {
        if self.shown.state == WaitState::Waiting || self.shown.trying.is_some() {
            return i64::MAX;
        }
        if self.has_room() {
            return 0;
        }
        self.holds_until()
    }

    /// Until when the limit may hold: the time the provider named, or where it named none
    /// as long as any limit lasts.
    fn holds_until(&self) -> i64 {
        let longest = self.met_at_ms().saturating_add(decide::MAX_AHEAD_MS);
        self.shown.resets_at_ms.unwrap_or(longest)
    }

    /// Whether an answer has got through there since the limit was met.
    fn has_room(&self) -> bool {
        self.room_at_ms.is_some_and(|at| at > self.met_at_ms())
    }
}

/// How a turn ended, as far as a usage limit cares.
#[derive(Debug, Clone, PartialEq)]
enum How {
    /// At the limit.
    Limit(Limit),
    /// It never got through to the provider, and wrote nothing: no try.
    Unreached,
    /// It wrote nothing, and nobody can say whether it got through: a try, but
    /// not one the limit refused.
    Unclear,
    /// As [`How::Unclear`], and the failure names no reason: it may never pass.
    Unexplained,
    /// The provider or the agent wants a new sign-in.
    SignedOut,
    /// A `/compact` that failed: the answer still waits as it did.
    Compact,
    /// Any other way: completed, stopped, or failed for a reason of its own.
    Over,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Limit {
    window: Option<String>,
    resets_at_ms: Option<i64>,
}

/// A turn that ended.
#[derive(Debug, Clone, PartialEq)]
struct Ended {
    session_id: String,
    turn_id: String,
    harness: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    account: Option<String>,
    can_carry_on: bool,
    /// The send of the message it answers asked for it (`options.carry_on`).
    asked_by_send: bool,
    /// `asked_by_send` holds only because news started the turn: no send asked.
    by_news: bool,
    /// When whichever of the two did (epoch ms).
    asked_at: Option<i64>,
    /// The conversation that started the chat as a sub-agent.
    parent: Option<String>,
    /// What it said of its failure, which an agent also writes into its answer.
    why: Option<String>,
    /// It got real work done before it ended ([`decide::WORKED_MS`]).
    worked: bool,
    /// The provider was not asked, because the limit was known ([`known_limit`]):
    /// when it was met.
    known_since: Option<i64>,
    how: How,
}

/// What this process has noted of one chat's record.
struct Noted {
    /// [`Wait::matters_until`]; `None` once the record is gone.
    until: Option<i64>,
    /// The number of the write that said so.
    write: u64,
    /// That write got no answer: until when a read says nothing about it.
    unsure_until: Option<i64>,
}

#[derive(Default)]
struct Known {
    chats: HashMap<String, Noted>,
    writes: u64,
}

impl Known {
    fn note(&mut self, session_id: &str, until: Option<i64>) {
        self.writes += 1;
        let write = self.writes;
        (self.chats).insert(
            session_id.to_string(),
            Noted {
                until,
                write,
                unsure_until: None,
            },
        );
    }
}

/// How long a write that got no answer may still land.
const UNSURE_MS: i64 = 10 * 60_000;

/// What this process knows of the records without reading them. Cloned into
/// [`crate::deps::Deps`].
#[derive(Clone, Default)]
pub struct LimitWaits {
    /// The chats with a record, and until when it matters to others
    /// ([`Wait::matters_until`]), read at boot and kept by every write, so the
    /// turns of every other chat cost no read. A record it misses (a turn
    /// that ends while the harness boots) is met by the write's
    /// compare-and-set, or when it is due.
    known: Arc<Mutex<Known>>,
    readings: Arc<Mutex<HashMap<String, i64>>>,
    /// They could not be read at boot: any chat may have one until they are.
    unread: Arc<AtomicBool>,
    changed: Arc<tokio::sync::Notify>,
    /// A chat that is due is held by something that passes, or none could be
    /// read; and whether anything that may hold one has changed since the
    /// loop looked.
    holds: Arc<AtomicBool>,
    freed: Arc<AtomicBool>,
}

impl LimitWaits {
    /// Whether the chat may have a record.
    fn has(&self, session_id: &str) -> bool {
        if self.unread.load(Ordering::SeqCst) {
            return true;
        }
        let known = self.known.lock().unwrap_or_else(|p| p.into_inner());
        let noted = known.chats.get(session_id);
        noted.is_some_and(|noted| noted.until.is_some())
    }

    /// Whether any chat may wait, or know of a limit that still holds. One that stands
    /// there for good, its limit long over, costs the turns of the others no read.
    fn any(&self) -> bool {
        let known = self.known.lock().unwrap_or_else(|p| p.into_inner());
        let now = crate::types::message::AgentMessage::now_ms();
        self.unread.load(Ordering::SeqCst)
            || known.chats.values().any(|noted| noted.until > Some(now))
    }

    /// Something that may hold a chat back is gone: a card was answered, or a
    /// worker's functions are there. Costs nothing while none is held.
    pub(crate) fn look_again(&self) {
        self.freed.store(true, Ordering::SeqCst);
        if self.holds.load(Ordering::SeqCst) {
            self.changed.notify_one();
        }
    }

    /// A family has another default account: the person's rule may have moved it.
    pub(crate) fn default_changed(&self) {
        if self.any() {
            self.changed.notify_one();
        }
    }

    fn note(&self, session_id: &str, wait: Option<&Wait>) {
        let mut known = self.known.lock().unwrap_or_else(|p| p.into_inner());
        known.note(session_id, wait.map(Wait::matters_until));
    }

    fn writes(&self) -> u64 {
        self.known.lock().unwrap_or_else(|p| p.into_inner()).writes
    }

    /// The records there were when `writes` had been noted. What was written since is
    /// newer than that, and so is a write without an answer that may still land.
    fn note_read(&self, waits: &[Wait], writes: u64) {
        let mut known = self.known.lock().unwrap_or_else(|p| p.into_inner());
        let now = crate::types::message::AgentMessage::now_ms();
        let mut read: HashMap<&str, i64> = (waits.iter())
            .map(|wait| (wait.shown.session_id.as_str(), wait.matters_until()))
            .collect();
        known.chats.retain(|session_id, noted| {
            let found = read.remove(session_id.as_str());
            if noted.write > writes || noted.unsure_until > Some(now) {
                return true;
            }
            (noted.until, noted.unsure_until) = (found, None);
            found.is_some()
        });
        for (session_id, until) in read {
            let noted = Noted {
                until: Some(until),
                write: writes,
                unsure_until: None,
            };
            known.chats.insert(session_id.to_string(), noted);
        }
    }

    /// A write whose answer never came: there may be a record now, or none.
    fn note_unsure(&self, session_id: &str) {
        let mut known = self.known.lock().unwrap_or_else(|p| p.into_inner());
        known.note(session_id, Some(i64::MAX));
        let may_land_until = crate::types::message::AgentMessage::now_ms() + UNSURE_MS;
        if let Some(noted) = known.chats.get_mut(session_id) {
            noted.unsure_until = Some(may_land_until);
        }
    }
}

/// [`ON_CHANGED_FN`]'s event.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LimitsChangedEvent {
    pub session_id: String,
    /// `null`: the chat stands at no limit any more.
    #[schemars(required, schema_with = "Option::<LimitWait>::json_schema")]
    pub wait: Option<LimitWait>,
    /// What the chat waits for instead: its provider, or a sign-in (`reason`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_wait: Option<LimitWait>,
}

#[cfg(test)]
mod tests;
