//! One watch: what it looks for, how far it has read, what it still has to
//! tell, and every rule about when it tells and when it ends. Nothing here
//! talks to a server; [`super::watches`] does.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::event::{Kind, MailWatchEvent, READ_FN, StoppedBecause, WatchedMail};
use super::mail::{Headers, Origin};
use super::observers::Audience;

/// How long mail waits for the rest of a burst before it is told.
const BURST: Duration = Duration::seconds(5);
/// Looks in a row the server refused that end a watch.
const MAX_REFUSALS: u32 = 8;
/// Failed looks after `expires_at` that end a watch without the last look.
const MAX_LATE_LOOKS: u32 = 3;
/// Events in a row of nothing but automatic mail that end a watch.
const MAX_FRUITLESS: u32 = 10;
/// Most messages one event names.
const MAX_MESSAGES: usize = 100;

/// What a watch looks for in its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Target {
    /// Every message.
    Mailbox,
    /// Mail from this address, in lower case.
    Sender(String),
    /// Mail whose subject contains this text, in lower case.
    Subject(String),
    /// The reply to the message with this Message-ID, without `<` and `>`.
    Reply(String),
}

impl Target {
    /// What a message is to this watch; `None` when it is not looked for.
    pub fn matches(&self, mail: &Headers) -> Option<Kind> {
        let wanted = match self {
            Self::Mailbox => true,
            Self::Sender(address) => mail.from == *address,
            Self::Subject(part) => mail.subject.contains(part.as_str()),
            Self::Reply(id) => mail.refers_to.contains(id),
        };
        wanted.then_some(match (mail.origin, self) {
            (Origin::Sender, Self::Reply(_)) => Kind::Reply,
            (Origin::Sender, _) => Kind::Mail,
            (Origin::Bounce, _) => Kind::Bounce,
            (Origin::AutomaticReply, _) => Kind::AutomaticReply,
        })
    }
}

/// How far a watch has read its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    /// UIDs mean nothing once it changes.
    pub uid_validity: Option<u32>,
    pub uid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The folder has not been read yet.
    Preparing,
    Active,
    /// The mail it waited for has arrived.
    Completed,
    Expired,
    /// It ended before that, see `stopped_because`.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    pub watch_id: String,
    pub account: String,
    pub folder: String,
    /// It may hold an address or a subject. The SDK keeps a field of this name
    /// out of the traces of the calls to `state`.
    #[serde(rename = "target_secret")]
    pub target: Target,
    pub expires_at: DateTime<Utc>,
    /// When it started, or started again. Its events' ids have it, so none is
    /// used twice.
    pub started_at: DateTime<Utc>,
    pub status: Status,
    pub stopped_because: Option<StoppedBecause>,
    pub ended_at: Option<DateTime<Utc>>,
    /// `None` until the first look.
    pub read: Option<Position>,
    pub looked_at: Option<DateTime<Utc>>,
    /// Mail that is not told yet, oldest first, and since when.
    pub news: Vec<WatchedMail>,
    pub news_since: Option<DateTime<Utc>>,
    pub omitted: u32,
    /// The event being told, kept until its call is made, so a restart in
    /// between tells the same one again.
    pub telling: Option<MailWatchEvent>,
    /// Whether the last event is still to be told.
    pub last_event_due: bool,
    /// How many messages were told.
    pub told: u32,
    /// The id of the last event that reached only observers of every watch.
    pub shown: Option<String>,
    pub fruitless: u32,
    /// Whether mail that is not automatic was ever found.
    pub personal: bool,
    /// Failed looks in a row, and how many of them the server refused.
    pub failures: u32,
    pub refusals: u32,
    /// The code of the last look's error.
    pub last_error: Option<String>,
    /// How long no observer has named it, while this worker ran.
    #[serde(skip)]
    pub unobserved_for: Option<Duration>,
    /// Failed looks after `expires_at`.
    #[serde(skip)]
    pub late_looks: u32,
}

/// What a look at the folder found for one watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub read: Position,
    pub news: Vec<WatchedMail>,
    /// Whether nothing is left to read.
    pub caught_up: bool,
}

impl Watch {
    pub fn new(
        watch_id: String,
        account: String,
        folder: String,
        target: Target,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            watch_id,
            account,
            folder,
            target,
            expires_at,
            started_at: now,
            status: Status::Preparing,
            stopped_because: None,
            ended_at: None,
            read: None,
            looked_at: None,
            news: Vec::new(),
            news_since: None,
            omitted: 0,
            telling: None,
            last_event_due: false,
            told: 0,
            shown: None,
            fruitless: 0,
            personal: false,
            failures: 0,
            refusals: 0,
            last_error: None,
            unobserved_for: None,
            late_looks: 0,
        }
    }

    /// Whether `before` can stay in `state` for this one: they differ at most
    /// in what changes all the time.
    pub fn saved_as(&self, before: &Self) -> bool {
        let same = Self {
            looked_at: before.looked_at,
            unobserved_for: before.unobserved_for,
            late_looks: before.late_looks,
            ..self.clone()
        };
        same == *before
    }

    /// Whether it still looks at its folder.
    pub fn looks(&self) -> bool {
        matches!(self.status, Status::Preparing | Status::Active)
    }

    /// Whether it still looks or has something to tell.
    pub fn open(&self) -> bool {
        self.looks() || self.last_event_due || self.telling.is_some()
    }

    fn end(&mut self, because: StoppedBecause, now: DateTime<Utc>) {
        self.status = match because {
            StoppedBecause::Done => Status::Completed,
            StoppedBecause::Expired => Status::Expired,
            _ => Status::Stopped,
        };
        self.stopped_because = Some(because);
        self.ended_at = Some(now);
        self.last_event_due = true;
    }

    /// Ends it without an event, since nobody is there to get one. What it
    /// held stays, see [`Self::untold`].
    fn give_up(&mut self, now: DateTime<Utc>) {
        if self.looks() {
            self.end(StoppedBecause::NoObserver, now);
        }
        self.last_event_due = false;
        self.take_back();
    }

    /// The event being told was not called: its mail is news again.
    fn take_back(&mut self) {
        let Some(event) = self.telling.take() else {
            return;
        };
        if self
            .read
            .is_some_and(|r| r.uid_validity == event.uid_validity)
        {
            self.news.splice(..0, event.items);
            self.omitted += event.omitted;
            self.keep_newest();
        }
    }

    fn keep_newest(&mut self) {
        let over = self.news.len().saturating_sub(MAX_MESSAGES);
        self.news.drain(..over);
        self.omitted += over as u32;
    }

    pub fn unwatch(&mut self, now: DateTime<Utc>) {
        if self.looks() {
            self.end(StoppedBecause::Unwatched, now);
        }
        self.tell_nothing_more();
    }

    /// No event follows, and nothing is untold: somebody asked for the end, or
    /// an answer names what it held.
    pub fn tell_nothing_more(&mut self) {
        self.last_event_due = false;
        self.telling = None;
        self.forget_news();
    }

    /// The mail no event has told, oldest first, and how many older ones were
    /// left out.
    pub fn untold(&self) -> (Vec<WatchedMail>, u32) {
        let mut held = self.clone();
        held.take_back();
        (held.news, held.omitted)
    }

    fn forget_news(&mut self) {
        self.news.clear();
        self.news_since = None;
        self.omitted = 0;
    }

    /// This watch, which has ended, started again as `request`. It reads on
    /// from where it was, so it finds the mail that came since; one somebody
    /// ended starts at the newest message. What it held is not told any more:
    /// the answer names it.
    pub fn again(&self, request: Self) -> Self {
        let read = match self.stopped_because {
            Some(StoppedBecause::Unwatched) => None,
            _ => self.read,
        };
        Self {
            // Later than before, also when the clock was set back.
            started_at: request
                .started_at
                .max(self.started_at + Duration::milliseconds(1)),
            status: read.map_or(Status::Preparing, |_| Status::Active),
            read,
            looked_at: self.looked_at,
            told: self.told,
            personal: self.personal,
            ..request
        }
    }

    pub fn expire_at(&mut self, expires_at: DateTime<Utc>) {
        self.expires_at = expires_at;
        self.late_looks = 0;
    }

    pub fn found(&mut self, found: Found, now: DateTime<Utc>) {
        if !self.looks() {
            return;
        }
        let renumbered = |read: Position| read.uid_validity != found.read.uid_validity;
        if self.read.is_some_and(renumbered) {
            // The UIDs of what waits name nothing any more.
            self.forget_news();
        }
        self.status = Status::Active;
        self.read = Some(found.read);
        self.looked_at = Some(now);
        self.failures = 0;
        self.refusals = 0;
        self.last_error = None;
        let kinds = || found.news.iter().map(|mail| mail.kind);
        let answered = kinds().any(|kind| kind == Kind::Reply);
        self.personal |= kinds().any(|kind| !kind.automatic());
        if !found.news.is_empty() {
            self.news_since.get_or_insert(now);
            self.news.extend(found.news);
            self.keep_newest();
        }
        if answered {
            self.end(StoppedBecause::Done, now);
        } else if self.past_expiry(now) && found.caught_up {
            self.end(StoppedBecause::Expired, now);
        }
    }

    /// Whether `expires_at` has passed. The watch ends with the next look, so
    /// mail from just before is still found.
    pub fn past_expiry(&self, now: DateTime<Utc>) -> bool {
        self.looks() && now >= self.expires_at
    }

    /// A look failed: the position stays, and the next look reads on from it.
    /// Only a server that `refused` ends the watch; one that is away is asked
    /// until `expires_at`.
    pub fn failed(&mut self, code: &str, refused: bool, now: DateTime<Utc>) {
        if !self.looks() {
            return;
        }
        self.failures += 1;
        self.refusals += u32::from(refused);
        self.last_error = Some(code.to_string());
        if self.refusals >= MAX_REFUSALS {
            self.end(StoppedBecause::Unreadable, now);
        } else if self.past_expiry(now) {
            self.late_looks += 1;
            if self.late_looks >= MAX_LATE_LOOKS {
                self.end(StoppedBecause::Expired, now);
            }
        }
    }

    /// `passed` more has gone by. `observed` is whether an observer names this
    /// watch, `grace` how long it may be without one.
    pub fn pass_time(
        &mut self,
        now: DateTime<Utc>,
        passed: Duration,
        observed: bool,
        grace: Duration,
    ) {
        if observed {
            self.unobserved_for = None;
            return;
        }
        let gone = self
            .unobserved_for
            .map_or(Duration::zero(), |gone| gone + passed);
        self.unobserved_for = Some(gone);
        if gone >= grace {
            self.give_up(now);
        }
    }

    /// How many events in a row held only automatic mail, with one of `items`.
    fn fruitless_with(&self, items: &[WatchedMail]) -> u32 {
        match items.iter().all(|mail| mail.kind.automatic()) {
            true if !items.is_empty() => self.fruitless + 1,
            _ => 0,
        }
    }

    /// The event that is due, whoever observes.
    fn due(&self, now: DateTime<Utc>) -> Option<MailWatchEvent> {
        if self.telling.is_some() {
            return self.telling.clone();
        }
        let burst = self.news_since.is_some_and(|since| now - since < BURST);
        if !self.open() || burst || (self.news.is_empty() && !self.last_event_due) {
            return None;
        }
        Some(self.event())
    }

    /// The event to call now, if there is one. Without a [`Audience::Watcher`]
    /// its mail stays news, and more joins it. With one, it stays the event to
    /// call until [`Self::told`], or until no such observer takes it any more.
    pub fn next_event(
        &mut self,
        now: DateTime<Utc>,
        audience: impl Fn(&MailWatchEvent) -> Audience,
    ) -> Option<MailWatchEvent> {
        let mut event = self.due(now)?;
        let mut reaches = audience(&event);
        if self.telling.is_some() && reaches != Audience::Watcher {
            // An observer that is back may filter more. What it does not take
            // must not hold up the rest: it waits together with that.
            self.last_event_due |= event.final_event;
            self.take_back();
            event = self.due(now)?;
            reaches = audience(&event);
        }
        if reaches == Audience::Watcher && self.telling.is_none() {
            // Who watches for a machine's mail wants just that.
            let machines = matches!(self.target, Target::Sender(_)) && !self.personal;
            let fruitless = self.fruitless_with(&self.news);
            if self.looks() && !machines && fruitless >= MAX_FRUITLESS {
                self.end(StoppedBecause::NoProgress, now);
                event = self.event();
            }
            self.last_event_due = false;
            self.forget_news();
            self.telling = Some(event.clone());
        }
        self.stands(&event, reaches, now).then_some(event)
    }

    /// Whether `event` is still to be called for `audience`.
    pub fn stands(&self, event: &MailWatchEvent, audience: Audience, now: DateTime<Utc>) -> bool {
        self.due(now).as_ref() == Some(event)
            && match audience {
                Audience::Nobody => false,
                Audience::Others => self.shown.as_ref() != Some(&event.event_id),
                Audience::Watcher => self.telling.is_some(),
            }
    }

    /// The call of `event` was made, for `audience`.
    pub fn told(&mut self, event: &MailWatchEvent, audience: Audience, now: DateTime<Utc>) {
        if audience != Audience::Watcher {
            self.shown = Some(event.event_id.clone());
        } else if self.telling.as_ref() == Some(event) {
            self.telling = None;
            self.fruitless = self.fruitless_with(&event.items);
            let messages = event.items.len() as u32 + event.omitted;
            self.told = self.told.saturating_add(messages);
            if !self.news.is_empty() || self.last_event_due {
                // An observer that delivers once is used up now, but may still
                // be listed: what came meanwhile waits like a burst.
                self.news_since = Some(now);
            }
        }
    }

    /// The event of what is not told yet.
    pub(super) fn event(&self) -> MailWatchEvent {
        let uid_validity = self.read.and_then(|read| read.uid_validity);
        let validity = uid_validity.map_or_else(|| "-".to_string(), |v| v.to_string());
        let newest = self.news.iter().map(|mail| mail.uid).max();
        // Observers of every watch may have got this mail already, in an event
        // that did not say it ended.
        let ended = match self.stopped_because {
            None | Some(StoppedBecause::Done) => "",
            Some(_) => "/ended",
        };
        MailWatchEvent {
            event_id: format!(
                "{}/{}/{validity}/{}{ended}",
                self.watch_id,
                self.started_at.timestamp_millis(),
                newest.unwrap_or_default()
            ),
            watch_id: self.watch_id.clone(),
            account: self.account.clone(),
            folder: self.folder.clone(),
            uid_validity,
            items: self.news.clone(),
            omitted: self.omitted,
            read_with: READ_FN.to_string(),
            stopped_because: self.stopped_because,
            final_event: self.stopped_because.is_some(),
        }
    }
}
