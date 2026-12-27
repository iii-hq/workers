//! When a watch tells and when it ends. No clock and no engine: the caller
//! says what time it is and whether anybody observes.

use std::collections::{BTreeMap, VecDeque};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::types::*;
use crate::config::WorkerConfig;
use crate::messages::look::{Look, earlier};
use crate::messages::reading::Place;
use crate::messages::{Kind, MessageArrived};

/// After the last message of a burst, and after its first at the latest.
const QUIET_MS: i64 = 5_000;
const LONGEST_BURST_MS: i64 = 30_000;
/// Longer than a turn: an observer that delivers once is gone until the agent
/// observes again at its end.
const GRACE_MS: i64 = 3_600_000;
/// Two passes lie a second apart, or a slow request. More than this between
/// them, and the machine slept: nobody could observe then.
const LONGEST_PASS_MS: i64 = 15_000;
const REFUSED_READS: u32 = 8;
const ROUNDS_WITHOUT_PROGRESS: u32 = 10;
/// An app answers this fast. Whatever it writes later has another reason.
const ANSWER_SECS: i64 = 120;
const LISTED: usize = 50;
const REMEMBERED: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    pub watch_id: String,
    pub thing: Thing,
    /// The caller agreed to read as the person, or there is no bot.
    pub as_person: bool,
    pub status: Status,
    pub stopped_because: Option<StoppedBecause>,
    pub expires_at: DateTime<Utc>,
    /// Nothing written before this is told (a Slack `ts`).
    pub since: String,
    /// How far the thing has been read, for after a restart.
    pub look: Look,
    /// The newest message's ids, whoever wrote it.
    last_message: Option<MessageArrived>,
    pub last_error: Option<String>,
    /// News nobody was told yet.
    pub held: Vec<MessageArrived>,
    pub omitted: u32,
    held_from: i64,
    held_to: i64,
    /// The last event is still to be told.
    pub final_due: bool,
    pub ended_at: Option<i64>,
    /// What was held or told lately, so neither source nor a restart repeats it.
    pub seen: VecDeque<String>,
    /// The last message of this worker's own account in each conversation and
    /// thread, by `channel:thread`, for as long as an app may answer it.
    ours: BTreeMap<String, String>,
    /// All that is held are apps' answers to those.
    only_answers: bool,
    rounds: u32,
    /// Not kept: after a restart the observers come back a moment later.
    #[serde(skip)]
    unobserved_ms: i64,
    #[serde(skip)]
    passed_at: Option<i64>,
    /// Not yet in `state` as it is here.
    #[serde(skip)]
    pub dirty: bool,
}

/// What reading the thing has come to.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub looked: bool,
    pub gone: bool,
    /// How often in a row Slack refused.
    pub refusals: u32,
    pub last_error: Option<String>,
    pub look: Look,
}

/// Slack's notice that a channel was archived.
pub fn says_archived(subtype: Option<&str>) -> bool {
    matches!(subtype, Some("channel_archive" | "group_archive"))
}

impl Watch {
    pub fn new(
        watch_id: String,
        thing: Thing,
        as_person: bool,
        expires_at: DateTime<Utc>,
        now: &str,
    ) -> Self {
        Self {
            watch_id,
            thing,
            as_person,
            status: Status::Preparing,
            stopped_because: None,
            expires_at,
            since: now.to_string(),
            look: Look::from(now),
            last_message: None,
            last_error: None,
            held: Vec::new(),
            omitted: 0,
            held_from: 0,
            held_to: 0,
            final_due: false,
            ended_at: None,
            seen: VecDeque::new(),
            ours: BTreeMap::new(),
            only_answers: false,
            rounds: 0,
            unobserved_ms: 0,
            passed_at: None,
            dirty: true,
        }
    }

    pub fn live(&self) -> bool {
        matches!(self.status, Status::Preparing | Status::Active)
    }

    /// What to read for this watch. None when only Slack's events can tell: a
    /// person, without a user token to search with, or anything once the bot
    /// token is gone and nobody agreed to read as the person.
    pub fn place(&self, cfg: &WorkerConfig) -> Option<Place> {
        if self.lost_its_bot(cfg) {
            return None;
        }
        let ws = cfg.workspace(Some(&self.thing.workspace));
        let has_user = ws.is_ok_and(|ws| ws.has_user());
        let bot_only = has_user && !self.as_person;
        let Thing {
            workspace,
            channel,
            thread_ts,
            user,
        } = self.thing.clone();
        match (channel, thread_ts, user) {
            (Some(channel), Some(thread_ts), _) => Some(Place::Thread {
                workspace,
                channel,
                thread_ts,
                bot_only,
            }),
            (Some(channel), None, _) => Some(Place::Channel {
                workspace,
                channel,
                bot_only,
            }),
            (None, _, Some(user)) => {
                (has_user && self.as_person).then_some(Place::Person { workspace, user })
            }
            (None, _, None) => None,
        }
    }

    fn lost_its_bot(&self, cfg: &WorkerConfig) -> bool {
        let ws = cfg.workspace(Some(&self.thing.workspace));
        !self.as_person && !ws.is_ok_and(|ws| ws.has_bot())
    }

    /// Why nothing can tell of this watch's thing any more: there is nothing to
    /// read, and Slack sends no events.
    pub fn blind(&self, cfg: &WorkerConfig) -> Option<String> {
        let ws = cfg.workspace(Some(&self.thing.workspace));
        let events = ws.is_ok_and(|ws| ws.is_default && cfg.bridge_enabled());
        if events || self.place(cfg).is_some() {
            return None;
        }
        Some(match self.lost_its_bot(cfg) {
            true => format!(
                "nothing reads this any more: workspace {} has no bot token, and this watch may not read as the person; configure a bot_token, or call slack::message::watch again with use_user_token: true",
                self.thing.workspace
            ),
            false => "nothing tells what this person writes: there is no user token to search with, and Slack's events are off".into(),
        })
    }

    /// Whether a message was written in the watched conversation since the
    /// watch began; which thread is not looked at.
    fn is_there(&self, message: &MessageArrived) -> bool {
        let channel = self.thing.channel.as_ref();
        self.thing.workspace == message.workspace
            && channel.is_none_or(|channel| *channel == message.channel)
            && message.ts > self.since
    }

    /// A message either source found.
    pub fn offer(&mut self, message: &MessageArrived, now: i64) {
        // Found as the person, which only somebody else agreed to.
        let unasked = message.use_user_token && !self.as_person;
        if !self.live() || !self.is_there(message) || unasked {
            return;
        }
        if says_archived(message.subtype.as_deref()) && self.thing.channel.is_some() {
            self.end(StoppedBecause::Done, now);
            return;
        }
        let thread = self.thing.thread_ts.as_ref();
        if thread.is_some_and(|thread| message.thread_ts.as_ref() != Some(thread)) {
            return;
        }
        // Not a line of Slack's, and not a corrected typo.
        if !matches!(message.kind, Kind::Message | Kind::Reply) || self.has_seen(message) {
            return;
        }
        self.dirty = true;
        if message.own {
            self.note_own(message);
        }
        let by_them = self
            .thing
            .user
            .as_ref()
            .is_none_or(|user| message.user.as_ref() == Some(user));
        if !by_them {
            return;
        }
        let last = self.last_message.as_ref();
        if last.is_none_or(|last| last.ts < message.ts) {
            self.last_message = Some(message.clone());
        }
        // The bridge answers it in a chat of its own: two answers otherwise.
        if message.own || message.bridge_answers {
            return;
        }
        let answers = self.answers_us(message);
        self.only_answers = answers && (self.held.is_empty() || self.only_answers);
        if self.held.is_empty() {
            self.held_from = now;
        }
        self.held_to = now;
        let at = self.held.partition_point(|held| held.ts < message.ts);
        self.held.insert(at, message.clone());
        if self.held.len() > LISTED {
            self.held.remove(0);
            self.omitted += 1;
        }
    }

    /// An app may answer beside our message or in a thread under it.
    fn note_own(&mut self, message: &MessageArrived) {
        let oldest = earlier(&message.ts, ANSWER_SECS);
        self.ours.retain(|_, ts| *ts > oldest);
        let beside = message.thread_ts.as_deref().unwrap_or_default();
        for thread in [beside, message.ts.as_str()] {
            let place = format!("{}:{thread}", message.channel);
            self.ours.insert(place, message.ts.clone());
        }
    }

    /// Whether an app wrote this right after this worker's own account wrote in
    /// the same place.
    fn answers_us(&self, message: &MessageArrived) -> bool {
        let thread = message.thread_ts.as_deref().unwrap_or_default();
        let ours = self.ours.get(&format!("{}:{thread}", message.channel));
        message.bot_id.is_some()
            && ours
                .is_some_and(|ours| *ours < message.ts && *ours > earlier(&message.ts, ANSWER_SECS))
    }

    fn has_seen(&mut self, message: &MessageArrived) -> bool {
        if self.seen.contains(&message.event_id) {
            return true;
        }
        self.seen.push_back(message.event_id.clone());
        if self.seen.len() > REMEMBERED {
            self.seen.pop_front();
        }
        false
    }

    /// Takes over how the reading stands.
    pub fn read(&mut self, read: Read, now: i64) {
        if !self.live() {
            return;
        }
        if read.looked && self.status == Status::Preparing {
            self.status = Status::Active;
            self.dirty = true;
        }
        if read.looked && self.look != read.look {
            self.look = read.look;
            self.dirty = true;
        }
        if self.last_error != read.last_error {
            self.last_error = read.last_error;
            self.dirty = true;
        }
        if read.gone {
            self.end(StoppedBecause::Done, now);
        } else if read.refusals >= REFUSED_READS {
            self.end(StoppedBecause::Unreadable, now);
        }
    }

    pub fn end(&mut self, why: StoppedBecause, now: i64) {
        self.status = match why {
            StoppedBecause::Done => Status::Completed,
            StoppedBecause::Expired => Status::Expired,
            _ => Status::Stopped,
        };
        self.stopped_because = Some(why);
        self.ended_at = Some(now);
        // Nobody is there for it, or they asked for the end.
        self.final_due = !matches!(why, StoppedBecause::NoObserver | StoppedBecause::Unwatched);
        self.dirty = true;
    }

    /// Ends it because somebody asked for that: nothing more is told, and
    /// nothing is left untold.
    pub fn unwatch(&mut self, now: i64) {
        if self.live() {
            self.end(StoppedBecause::Unwatched, now);
        }
        self.take_untold();
    }

    /// What was found and told nobody, and how many more are not listed. It
    /// counts as told from here on: no event follows for it.
    pub fn take_untold(&mut self) -> (Vec<MessageArrived>, u32) {
        self.final_due = false;
        self.dirty = true;
        (
            std::mem::take(&mut self.held),
            std::mem::take(&mut self.omitted),
        )
    }

    /// Ends what time ends. With nobody observing, news and the last event
    /// wait an hour for somebody, not counting the time the machine slept. What
    /// was found stays, for whoever asks about the watch or starts it again.
    pub fn pass(&mut self, observed: bool, now: i64) {
        let before = self.passed_at.replace(now).unwrap_or(now);
        if self.live() && now >= self.expires_at.timestamp_millis() {
            self.end(StoppedBecause::Expired, now);
        }
        if observed {
            self.unobserved_ms = 0;
            return;
        }
        self.unobserved_ms += (now - before).clamp(0, LONGEST_PASS_MS);
        if self.unobserved_ms < GRACE_MS {
            return;
        }
        if self.live() {
            self.end(StoppedBecause::NoObserver, now);
        } else if self.final_due {
            self.final_due = false;
            self.dirty = true;
        }
    }

    /// The event to call now, when there is one and somebody observes.
    pub fn due(&self, now: i64) -> Option<WatchEvent> {
        let quiet = now - self.held_to >= QUIET_MS || now - self.held_from >= LONGEST_BURST_MS;
        let news = self.live() && !self.held.is_empty() && quiet;
        (news || self.final_due).then(|| self.event())
    }

    fn event(&self) -> WatchEvent {
        let mut hash = Sha256::new();
        hash.update(&self.watch_id);
        hash.update(&self.since);
        for message in &self.held {
            hash.update(&message.event_id);
        }
        // Not when it ended: a worker that stops before that is saved ends the
        // watch again, later, and tells the same.
        if let Some(why) = self.stopped_because {
            hash.update(format!("{why:?}"));
        }
        WatchEvent {
            event_id: format!("slack-watch:{:x}", hash.finalize()),
            watch_id: self.watch_id.clone(),
            thing: self.thing.clone(),
            items: self.held.clone(),
            omitted: self.omitted,
            final_event: self.final_due,
            stopped_because: self.stopped_because,
        }
    }

    /// The event was called.
    pub fn told(&mut self, now: i64) {
        // Two apps that answer each other.
        self.rounds = match self.only_answers {
            true => self.rounds + 1,
            false => 0,
        };
        self.held.clear();
        self.omitted = 0;
        self.final_due = false;
        self.dirty = true;
        if self.live() && self.rounds >= ROUNDS_WITHOUT_PROGRESS {
            self.end(StoppedBecause::NoProgress, now);
        }
    }

    pub fn response(&self, observed: bool) -> WatchResponse {
        // Over, and no event follows: what is held was never told.
        let over = !self.live() && !self.final_due;
        let (held, untold) = match over {
            true => (0, self.held.clone()),
            false => (self.held.len() as u32 + self.omitted, Vec::new()),
        };
        WatchResponse {
            watch_id: self.watch_id.clone(),
            title: self.thing.title(),
            thing: self.thing.clone(),
            use_user_token: self.as_person,
            status: self.status,
            stopped_because: self.stopped_because,
            expires_at: self.expires_at,
            snapshot: Snapshot {
                channel_name: None,
                last_message: self.last_message.clone(),
            },
            health: Health {
                last_error: self.last_error.clone(),
                held_messages: held,
                observed,
            },
            untold,
            untold_omitted: if over { self.omitted } else { 0 },
        }
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
pub(super) mod tests;
