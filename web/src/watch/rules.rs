//! One watch: what a look means for it, when it has something to tell, and
//! when it ends. No I/O and no clock of its own.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use super::changes::{self, Delta, Excerpt, Restless};
use super::look::Look;
use super::observers::Audience;
use super::reading::Reading;
use super::types::{
    ChangeKind, Health, NOTICE, PageChange, PageEvent, Part, Snapshot, StopOn, StoppedBecause,
    Watch, WatchResponse, WatchSpec, WatchState,
};

/// How soon a change is looked at again. It is told once all of them saw it.
/// A new watch looks as closely, to learn what comes and goes by itself.
const CLOSE_LOOKS: [TimeDelta; 2] = [TimeDelta::seconds(30), TimeDelta::seconds(90)];
/// Looks in a row with a 404 or 410 until the page is gone: half an hour, so
/// that a deployment doesn't end a watch.
const GONE_LOOKS: u32 = 3;
const GONE_WAIT: TimeDelta = TimeDelta::minutes(15);
/// Answers in a row that can't be read. A website that is down doesn't count.
const MAX_FAILURES: u32 = 8;
const MAX_DOUBLINGS: u32 = 8;
/// The longest wait after failures, for a watch that looks more often.
const MAX_BACKOFF: TimeDelta = TimeDelta::hours(6);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_BUSY: u32 = 10;
/// Events further apart are no endless loop: a page looked at once a day may
/// well change every day.
const BUSY_WITHIN: TimeDelta = TimeDelta::hours(6);
/// How many changes `watch-status` still names after they were told.
const LAST_TOLD: usize = 3;
/// How often watches are settled: how soon a due look starts, and an observer
/// that is back is told.
pub const TICK: TimeDelta = TimeDelta::seconds(5);
/// Longer than a turn: an observer that delivers once is gone until the agent
/// observes again. Only time in which this worker runs counts, or a laptop
/// that sleeps in the middle of a turn would end the watch.
const OBSERVER_GRACE: TimeDelta = TimeDelta::hours(1);

impl Watch {
    /// A watch that starts from `reading`, which is not news. `ids` is how many
    /// an ended watch with this `watch_id` gave out.
    pub fn start(spec: WatchSpec, reading: Reading, ids: u64, now: DateTime<Utc>) -> Self {
        let mut watch = Self {
            spec,
            started_at: now,
            status: WatchState::Active,
            stopped_because: None,
            ended_at: None,
            told: Vec::new(),
            proven: false,
            seen: None,
            ending: None,
            outbox: None,
            untold: Vec::new(),
            last_told: Vec::new(),
            ids,
            named: false,
            told_at: None,
            busy: 0,
            restless: Default::default(),
            failures: 0,
            away: 0,
            gone: 0,
            last_error: None,
            snapshot: Snapshot::default(),
            next_look_at: now,
            samples: Vec::new(),
            unobserved_for: TimeDelta::zero(),
            settled_at: None,
            unsaved: true,
        };
        watch.next_look_at = now + CLOSE_LOOKS[0];
        watch.picture(&reading, now);
        watch.told = reading.lines;
        watch
    }

    pub fn live(&self) -> bool {
        self.status == WatchState::Active
    }

    /// Whether what is told now is heard by whom the watch is for. A log that
    /// observes every watch hears it too, but the chat that named this one
    /// would never know.
    pub fn heard_by(&mut self, audience: Audience) -> bool {
        if audience == Audience::Own && !self.named {
            self.named = true;
            self.unsaved = true;
        }
        audience == Audience::Own || (audience == Audience::Others && !self.named)
    }

    /// Whether it still looks. One that waits to tell its end doesn't.
    pub fn looks(&self) -> bool {
        self.live() && self.ending.is_none()
    }

    fn interval(&self) -> TimeDelta {
        TimeDelta::minutes(self.spec.every_minutes.into())
    }

    fn picture(&mut self, reading: &Reading, now: DateTime<Utc>) {
        self.snapshot = Snapshot {
            looked_at: Some(now),
            characters: reading.characters,
            beginning: reading.beginning.clone(),
            texts_present: if self.spec.part.is_about_texts() {
                reading.lines.clone()
            } else {
                Vec::new()
            },
        };
    }

    /// Whether it looks closely: right after the start, or at a change.
    pub fn checking(&self) -> bool {
        !self.proven || !self.samples.is_empty()
    }

    /// Whether a look taken for another watch of the page is too early for
    /// this one: checks and retries keep the distance they were given.
    pub fn too_early(&self, now: DateTime<Utc>) -> bool {
        let spaced = self.checking() || self.failures + self.away + self.gone > 0;
        spaced && now < self.next_look_at
    }

    /// Take in a look. Says whether the page held nothing new, so that the
    /// next look may ask "has it changed since?".
    pub fn saw(&mut self, look: Look<Reading>, now: DateTime<Utc>) -> bool {
        match look {
            Look::Page(reading) => {
                self.readable();
                self.picture(&reading, now);
                self.restless.look(Some(&reading.lines));
                self.compare(reading.lines, now)
            }
            Look::Unchanged => {
                self.readable();
                self.snapshot.looked_at = Some(now);
                self.samples.clear();
                self.next_look_at = now + self.interval();
                self.quiet();
                !self.restless.look(None)
            }
            Look::Gone(status) => {
                self.samples.clear();
                self.gone += 1;
                self.last_error = Some(format!("the website answered {status}"));
                self.next_look_at = now + GONE_WAIT;
                self.unsaved = true;
                if self.gone >= GONE_LOOKS {
                    self.ending = Some(StoppedBecause::Done);
                }
                false
            }
            Look::Away { error, retry_after } => {
                // It says nothing about the page, so it never ends the watch.
                self.away += 1;
                self.try_again(error, retry_after, now);
                false
            }
            Look::Failed(error) => {
                self.failures += 1;
                self.try_again(error, None, now);
                if self.failures >= MAX_FAILURES {
                    self.ending = Some(StoppedBecause::Unreadable);
                }
                false
            }
        }
    }

    fn readable(&mut self) {
        if self.last_error.take().is_some() {
            (self.failures, self.away, self.gone) = (0, 0, 0);
            self.unsaved = true;
        }
    }

    /// Longer after each look that brought nothing, and at least as long as
    /// the website asks.
    fn try_again(&mut self, error: String, retry_after: Option<Duration>, now: DateTime<Utc>) {
        self.samples.clear();
        self.gone = 0;
        self.last_error = Some(error);
        let interval = self.interval();
        let before = (self.failures + self.away).saturating_sub(1);
        let longer = interval * 2_i32.pow(before.min(MAX_DOUBLINGS));
        let asked = retry_after.unwrap_or_default().min(MAX_RETRY_AFTER);
        let wait = longer
            .min(MAX_BACKOFF.max(interval))
            .max(TimeDelta::from_std(asked).unwrap_or_default());
        self.next_look_at = now + wait;
        self.unsaved = true;
    }

    /// Nothing changed.
    fn quiet(&mut self) {
        if self.busy > 0 && self.seen.is_none() {
            self.busy = 0;
            self.unsaved = true;
        }
    }

    fn compare(&mut self, lines: Vec<String>, now: DateTime<Utc>) -> bool {
        self.samples.push(lines);
        let base = self.seen.as_ref().unwrap_or(&self.told);
        // A text the caller named went when it is gone, whatever came.
        let proven = self.proven || self.spec.part.is_about_texts();
        let delta = changes::compare(base, proven, &self.samples, &self.restless);
        let stays = !delta.added.is_empty() || !delta.removed.is_empty();
        if (stays || !self.proven)
            && let Some(wait) = CLOSE_LOOKS.get(self.samples.len() - 1)
        {
            self.next_look_at = now + *wait;
            return false;
        }
        self.next_look_at = now + self.interval();
        let samples = std::mem::take(&mut self.samples);
        if !stays {
            self.quiet();
            if samples.len() == 1 {
                return true;
            }
        }
        self.unsaved = true;
        // A text the caller named is news whenever it stays.
        if !self.spec.part.is_about_texts()
            && let Some(latest) = samples.last()
        {
            self.restless.remember(delta.restless, latest);
        }
        if stays || self.seen.is_some() {
            // Or the next event would name them beside what really went.
            for line in &delta.excused {
                if let Some(at) = self.told.iter().position(|told| told == line) {
                    self.told.remove(at);
                }
            }
            self.seen = Some(delta.settled);
            if self.news().is_none() {
                // Back to what was told, or a change nobody asked about.
                self.told = self.seen.take().unwrap_or_default();
            }
        } else {
            self.told = delta.settled;
        }
        self.proven = true;
        // What only the last of these looks saw may still be news.
        false
    }

    /// What nobody has been told: against the text last told, not last seen.
    /// `seen` has only what stayed, so a line in it is news also when it came
    /// and went since, before anybody was told.
    fn news(&self) -> Option<(ChangeKind, Delta)> {
        let seen = std::slice::from_ref(self.seen.as_ref()?);
        let delta = changes::compare(&self.told, true, seen, &Restless::default());
        let Part {
            text_appears,
            text_disappears,
            ..
        } = &self.spec.part;
        let kind = if !self.spec.part.is_about_texts() {
            (!delta.added.is_empty() || !delta.removed.is_empty()).then_some(ChangeKind::Changed)
        } else if text_appears
            .as_ref()
            .is_some_and(|t| delta.added.contains(t))
        {
            Some(ChangeKind::TextAppeared)
        } else if text_disappears
            .as_ref()
            .is_some_and(|t| delta.removed.contains(t))
        {
            Some(ChangeKind::TextDisappeared)
        } else {
            None
        };
        Some((kind?, delta))
    }

    /// Everything nobody has been told, oldest first, as items with ids.
    fn found(&mut self) -> Vec<PageChange> {
        let mut found = Vec::from_iter(self.news());
        if self.gone >= GONE_LOOKS {
            found.push((ChangeKind::PageGone, Delta::default()));
        }
        found
            .into_iter()
            .map(|(kind, delta)| PageChange {
                event_id: self.next_id(),
                kind,
                added: Excerpt::of(&delta.added),
                removed: Excerpt::of(&delta.removed),
            })
            .collect()
    }

    /// Never used twice: a watch that starts again goes on counting, and one
    /// that was forgotten starts at another time.
    fn next_id(&mut self) -> String {
        self.ids += 1;
        let started = self.started_at.timestamp_millis();
        format!("{}:{started}:{}", self.spec.watch_id, self.ids)
    }

    /// Whatever time and observers bring: put the next event in the outbox,
    /// hold it while nobody observes, or end.
    pub fn settle(&mut self, observed: bool, now: DateTime<Utc>) {
        // A gap longer than a tick is time in which this worker stood still, or
        // was busy with slow websites. Neither counts: a watch that waits
        // longer for its observer loses nothing.
        let passed = self
            .settled_at
            .replace(now)
            .map_or(TimeDelta::zero(), |last| {
                (now - last).clamp(TimeDelta::zero(), TICK)
            });
        if self.looks() && now >= self.spec.expires_at {
            self.ending = Some(StoppedBecause::Expired);
            self.unsaved = true;
        }
        if !self.live() && self.outbox.is_none() {
            return;
        }
        if !observed {
            self.unobserved_for += passed;
            if self.unobserved_for >= OBSERVER_GRACE {
                self.give_up(now);
            }
            return;
        }
        self.unobserved_for = TimeDelta::zero();
        if self.outbox.is_none() {
            self.tell(now);
        }
    }

    /// Nobody came to be told. What was found is kept for whoever starts the
    /// watch again.
    fn give_up(&mut self, now: DateTime<Utc>) {
        let mut untold = self.take_untold();
        if self.live() {
            untold.extend(self.found());
            self.end(self.ending.unwrap_or(StoppedBecause::NoObserver), now);
        }
        self.untold = untold;
        self.unsaved = true;
    }

    /// What was found and told nobody, also when it waits in the outbox. It
    /// counts as told from here on.
    pub fn take_untold(&mut self) -> Vec<PageChange> {
        let waiting = self.outbox.take();
        self.unsaved |= waiting.is_some() || !self.untold.is_empty();
        let mut untold = std::mem::take(&mut self.untold);
        untold.extend(waiting.into_iter().flat_map(|event| event.items));
        self.last_told
            .retain(|told| untold.iter().all(|item| item.event_id != told.event_id));
        untold
    }

    fn tell(&mut self, now: DateTime<Utc>) {
        let items = self.found();
        let mut ending = self.ending;
        if !items.is_empty() {
            if self.told_at.is_none_or(|told| now - told >= BUSY_WITHIN) {
                self.busy = 0;
            }
            self.told_at = Some(now);
            self.busy += 1;
            if ending.is_none() && self.spec.stop_on == StopOn::Change {
                ending = Some(StoppedBecause::Done);
            } else if ending.is_none() && self.busy >= MAX_BUSY {
                ending = Some(StoppedBecause::NoProgress);
            }
        }
        if items.is_empty() && ending.is_none() {
            return;
        }
        self.last_told.extend(items.iter().cloned());
        let older = self.last_told.len().saturating_sub(LAST_TOLD);
        self.last_told.drain(..older);
        self.outbox = Some(PageEvent {
            event_id: self.next_id(),
            watch_id: self.spec.watch_id.clone(),
            url: self.spec.part.url.clone(),
            items,
            notice: NOTICE.into(),
            error: ending.and(self.last_error.clone()),
            stopped_because: ending,
            final_event: ending.is_some(),
        });
        if let Some(seen) = self.seen.take() {
            self.told = seen;
        }
        self.unsaved = true;
        if let Some(reason) = ending {
            self.end(reason, now);
        }
    }

    pub fn end(&mut self, reason: StoppedBecause, now: DateTime<Utc>) {
        self.status = reason.state();
        self.stopped_because = Some(reason);
        self.ended_at = Some(now);
        self.ending = None;
        self.samples.clear();
        // Nothing is compared any more, and the page may be long.
        self.told.clear();
        self.seen = None;
        self.restless.clear();
        self.unsaved = true;
    }

    pub fn response(&self) -> WatchResponse {
        let news = self.live() && (self.ending.is_some() || self.seen.is_some());
        let held = news || self.outbox.is_some();
        let waiting_for = if held {
            Some("an observer of web::page::on-event, to tell it what happened")
        } else if self.live() && self.away > 0 {
            Some("the website, which is down or asks for time")
        } else if self.live() && !self.proven {
            Some("its first looks, to learn which lines come and go by themselves")
        } else if !self.samples.is_empty() {
            Some("another look, to see whether a change stays")
        } else if self.live() && self.unobserved_for > TimeDelta::zero() {
            Some("an observer of web::page::on-event")
        } else {
            None
        };
        WatchResponse {
            watch_id: self.spec.watch_id.clone(),
            url: self.spec.part.url.clone(),
            status: self.status,
            stopped_because: self.stopped_because,
            every_minutes: self.spec.every_minutes,
            expires_at: self.spec.expires_at,
            snapshot: self.snapshot.clone(),
            last_told: self.last_told.clone(),
            health: Health {
                last_error: self.last_error.clone(),
                failures: self.failures.max(self.gone),
                next_look_at: self.looks().then_some(self.next_look_at),
                waiting_for: waiting_for.map(Into::into),
            },
            untold: self.untold.clone(),
        }
    }
}
