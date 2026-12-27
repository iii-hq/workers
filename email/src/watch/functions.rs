//! `email::message::watch`, `unwatch` and `watch-status`.

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use iii_sdk::{IIIClient, RegisterFunction, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use serde_json::json;
use std::sync::Arc;

use super::event::{StoppedBecause, WatchedMail};
use super::folder;
use super::record::{Status, Target, Watch};
use super::watches::{Begun, MAX_WATCHES, Watches};
use crate::configuration::ConfigCell;

pub const WATCH_FN: &str = "email::message::watch";
pub const UNWATCH_FN: &str = "email::message::unwatch";
pub const WATCH_STATUS_FN: &str = "email::message::watch-status";

/// What to watch: with `reply_to` the reply to one message, with `from` a
/// sender, with `subject` a subject, with none of them the whole folder.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchRequest {
    /// An id you choose, 1 to 128 of `A-Z a-z 0-9 _ . : -`. Observe
    /// `email::message::on-event` with it before you call this.
    #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_.:-]+$"))]
    pub watch_id: String,
    /// Configured account name, one that can read.
    pub account: String,
    /// One of the account's `imap.folders`.
    #[serde(default = "inbox")]
    pub folder: String,
    /// The Message-ID of the mail whose reply is awaited: `header_message_id`
    /// of `email::send`, or `message_id` of `email::get`. The watch is done
    /// when a reply has arrived, also one that is there already.
    #[serde(default)]
    pub reply_to: Option<String>,
    /// The address mail is awaited from.
    #[serde(default)]
    pub from: Option<String>,
    /// Text the subject contains, in upper or lower case.
    #[serde(default)]
    pub subject: Option<String>,
    /// When the watch ends at the latest (RFC 3339), at most
    /// `limits.max_watch_days` away.
    pub expires_at: DateTime<Utc>,
    /// The engine adds it to every request.
    #[serde(default, rename = "_caller_worker_id")]
    #[schemars(skip)]
    _caller: IgnoredAny,
}

fn inbox() -> String {
    "INBOX".into()
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchId {
    /// The id the watch was started with.
    pub watch_id: String,
    /// The engine adds it to every request.
    #[serde(default, rename = "_caller_worker_id")]
    #[schemars(skip)]
    _caller: IgnoredAny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LooksFor {
    Mailbox,
    Sender,
    Subject,
    Reply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    /// The first look at the folder.
    FirstLook,
    Mail,
    /// An observer of `email::message::on-event` that names this `watch_id`.
    Observer,
}

/// The folder at the last look.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Snapshot {
    pub uid_validity: Option<u32>,
    /// The folder was read up to this UID.
    pub read_to_uid: Option<u32>,
    pub looked_at: Option<DateTime<Utc>>,
    /// How many messages events were called for.
    pub told: u32,
    /// How many were found and wait to be told, also in an event that is about
    /// to come.
    pub waiting: u32,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Health {
    /// The code of the last look's error, if it failed.
    pub last_error: Option<String>,
    /// How many looks in a row failed, whatever the reason.
    pub failed_looks: u32,
    /// How many of them the server refused: eight end the watch.
    pub refused_looks: u32,
    pub waits_for: Option<WaitsFor>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct WatchResponse {
    pub watch_id: String,
    /// What a page calls the thing, such as `a reply to work`. It has no address
    /// and no subject in it: they are private.
    pub title: String,
    pub account: String,
    pub folder: String,
    pub looks_for: LooksFor,
    pub expires_at: DateTime<Utc>,
    pub status: Status,
    pub stopped_because: Option<StoppedBecause>,
    pub snapshot: Snapshot,
    pub health: Health,
    /// Of a watch that is over, and in the answer that starts it again: the mail
    /// it found and no event told, oldest first. No event comes for it any more.
    pub untold: Vec<WatchedMail>,
    /// How many older messages were left out of `untold`.
    pub untold_omitted: u32,
}

impl From<Watch> for WatchResponse {
    fn from(watch: Watch) -> Self {
        let waits_for = if !watch.open() {
            None
        } else if watch.unobserved_for.is_some() {
            Some(WaitsFor::Observer)
        } else if watch.read.is_none() {
            Some(WaitsFor::FirstLook)
        } else {
            watch.looks().then_some(WaitsFor::Mail)
        };
        let (held, omitted) = watch.untold();
        let waiting = held.len() as u32 + omitted;
        let (untold, untold_omitted) = match watch.open() {
            true => Default::default(),
            false => (held, omitted),
        };
        Self {
            title: title(&watch),
            untold,
            untold_omitted,
            looks_for: match watch.target {
                Target::Mailbox => LooksFor::Mailbox,
                Target::Sender(_) => LooksFor::Sender,
                Target::Subject(_) => LooksFor::Subject,
                Target::Reply(_) => LooksFor::Reply,
            },
            snapshot: Snapshot {
                uid_validity: watch.read.and_then(|read| read.uid_validity),
                read_to_uid: watch.read.map(|read| read.uid),
                looked_at: watch.looked_at,
                told: watch.told,
                waiting,
            },
            health: Health {
                last_error: watch.last_error,
                failed_looks: watch.failures,
                refused_looks: watch.refusals,
                waits_for,
            },
            watch_id: watch.watch_id,
            account: watch.account,
            folder: watch.folder,
            expires_at: watch.expires_at,
            status: watch.status,
            stopped_because: watch.stopped_because,
        }
    }
}

fn title(watch: &Watch) -> String {
    let what = match watch.target {
        Target::Mailbox => "mail",
        Target::Sender(_) => "mail from one sender",
        Target::Subject(_) => "mail with one subject",
        Target::Reply(_) => "a reply",
    };
    match watch.folder.as_str() {
        "INBOX" => format!("{what} to {}", watch.account),
        folder => format!("{what} in {folder} of {}", watch.account),
    }
}

fn refuse(code: &str, message: impl Into<String>) -> Error {
    let message: String = message.into();
    Error::Handler(json!({ "code": code, "message": message }).to_string())
}

impl WatchRequest {
    fn target(&self) -> Result<Target, Error> {
        let invalid = |message: &str| Err(refuse("E631", message));
        match (&self.reply_to, &self.from, &self.subject) {
            (None, None, None) => Ok(Target::Mailbox),
            (Some(id), None, None) => {
                let id = id.trim().trim_start_matches('<').trim_end_matches('>');
                // It goes into an IMAP search, in quotes.
                let plain = |c: char| c.is_ascii_graphic() && !"\"\\<>".contains(c);
                match id.is_empty() || id.len() > 900 || !id.chars().all(plain) {
                    true => invalid("reply_to is not a Message-ID"),
                    false => Ok(Target::Reply(id.to_string())),
                }
            }
            (None, Some(from), None) => match folder::address(from) {
                Some(address) => Ok(Target::Sender(address)),
                None => invalid("from is not an address"),
            },
            (None, None, Some(subject)) => match subject.trim() {
                "" => invalid("subject is empty"),
                subject => Ok(Target::Subject(subject.to_lowercase())),
            },
            _ => invalid("give one of reply_to, from and subject, or none for the whole folder"),
        }
    }

    fn validate(self, now: DateTime<Utc>, max_days: u32) -> Result<Watch, Error> {
        let allowed = |c: u8| c.is_ascii_alphanumeric() || b"_.:-".contains(&c);
        if !(1..=128).contains(&self.watch_id.len()) || !self.watch_id.bytes().all(allowed) {
            return Err(refuse(
                "E631",
                "watch_id takes 1 to 128 of A-Z a-z 0-9 _ . : -",
            ));
        }
        if self.expires_at <= now || self.expires_at > now + Duration::days(max_days.into()) {
            // A model often doesn't know what day it is.
            let message = format!(
                "expires_at must be in the next {max_days} days (limits.max_watch_days); it is {} now",
                now.to_rfc3339_opts(SecondsFormat::Secs, true)
            );
            return Err(refuse("E631", message));
        }
        let target = self.target()?;
        Ok(Watch::new(
            self.watch_id,
            self.account,
            self.folder,
            target,
            self.expires_at,
            now,
        ))
    }
}

impl Watches {
    fn known(&self, watch_id: &str) -> Result<WatchResponse, Error> {
        if !self.loaded() {
            return Err(refuse("E630", "the watches are not loaded from state yet"));
        }
        self.get(watch_id)
            .map(WatchResponse::from)
            .ok_or_else(|| refuse("watch_not_found", "no watch has this watch_id"))
    }

    pub async fn watch(
        &self,
        request: WatchRequest,
        max_days: u32,
    ) -> Result<WatchResponse, Error> {
        let now = Utc::now();
        let watch = request.validate(now, max_days)?;
        if !self.loaded() {
            return Err(refuse(
                "E630",
                "the watches are kept in state (0.21.5 or later), which has not answered yet",
            ));
        }
        let id = watch.watch_id.clone();
        let place = (watch.account.clone(), watch.folder.clone());
        let (before, starts) = match self.begin(watch) {
            Begun::Started(before) => (before, true),
            Begun::Done(before) => (Some(before), false),
            Begun::Running => return self.known(&id),
            Begun::Taken => return Err(refuse("E632", "this watch_id watches something else")),
            Begun::Full => {
                return Err(refuse(
                    "E634",
                    format!("{MAX_WATCHES} watches are running already"),
                ));
            }
        };
        // A server that says no, or a folder it never read: a wrong folder or
        // login, most likely.
        if starts
            && let Some(failure) = self.read(&place, now, false).await
            && (failure.refused || self.get(&id).is_some_and(|watch| watch.read.is_none()))
        {
            self.undo(&id, before).await;
            return Err(refuse(&failure.code, failure.message));
        }
        if self.save_one(&id).await.is_err() {
            self.undo(&id, before).await;
            return Err(refuse("E630", "the watch could not be saved in state"));
        }
        let mut answer = self.known(&id)?;
        // The UIDs of a folder that was renumbered since name nothing.
        if let Some(before) = before
            && before
                .read
                .is_some_and(|read| read.uid_validity == answer.snapshot.uid_validity)
        {
            (answer.untold, answer.untold_omitted) = before.untold();
        }
        Ok(answer)
    }

    pub async fn unwatch(&self, watch_id: &str) -> Result<WatchResponse, Error> {
        self.known(watch_id)?;
        self.change(watch_id, |watch| watch.unwatch(Utc::now()));
        // What cannot be saved now is saved later.
        let _ = self.save_one(watch_id).await;
        self.known(watch_id)
    }
}

pub fn register(iii: &Arc<IIIClient>, watches: &Arc<Watches>, cell: &ConfigCell) {
    let (running, cell) = (watches.clone(), cell.clone());
    iii.register_function(
        WATCH_FN,
        RegisterFunction::new_async(move |request: WatchRequest| {
            let (watches, cell) = (running.clone(), cell.clone());
            async move {
                let max_days = cell.read().await.limits.max_watch_days;
                watches.watch(request, max_days).await
            }
        })
        .description(
            "Watch one folder for one thing: the reply to a mail (reply_to), mail from an address \
             (from), mail with a subject (subject), or any mail (none of them). First choose a \
             watch_id and observe email::message::on-event with it in args {watch_id}, then \
             call this: nothing is replayed. The watch for a reply is done when one has arrived; \
             the others go on until expires_at. Mail the account sent itself is never told. \
             Automatic replies and delivery reports have kinds of their own and do not end a \
             watch for a reply. Mail that arrives while no observer names the watch_id is kept \
             for the next one that does; after limits.watch_grace_minutes without one the watch \
             stops. The same watch_id again returns the running watch with the new expires_at. \
             One that has ended starts again and tells the mail that came since; one that unwatch \
             ended starts at the newest message. Once the reply has arrived, nothing starts and the \
             answer is completed. Both name in untold, once, what no event told.",
        )
        .metadata(json!({ "title": "Watch for a reply or for new mail" })),
    );
    let running = watches.clone();
    iii.register_function(
        UNWATCH_FN,
        RegisterFunction::new_async(move |request: WatchId| {
            let watches = running.clone();
            async move { watches.unwatch(&request.watch_id).await }
        })
        .description(
            "Stop a watch that email::message::watch started. No event is called for it any more.",
        )
        .metadata(json!({ "title": "Stop watching for mail" })),
    );
    let running = watches.clone();
    iii.register_function(
        WATCH_STATUS_FN,
        RegisterFunction::new_async(move |request: WatchId| {
            let watches = running.clone();
            async move { watches.known(&request.watch_id) }
        })
        .description(
            "How a watch is going, why it ended and, in untold, what it found and no event told, \
             without asking the mail server. A watch that ended is known for seven more days.",
        )
        .metadata(json!({ "title": "See how a mail watch is going" })),
    );
}
