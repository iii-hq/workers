//! How often an observer that collects notifies its session. Nothing throttles an observer,
//! so a busy source would start a paid turn per event, and a rule whose own
//! turn causes its next event would run until somebody notices.
//!
//! The first event is delivered at once. What comes right after it, or while
//! the rule's turn still runs, is collected and delivered together. A rule
//! that sets itself off stops; one that is only busy never does.
//!
//! Pure: the delivery hop says when the event came and what the session's last
//! turn did, [`Brake`] decides, and the caller stores it with the binding.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Binding;
use crate::types::turn::TurnRecord;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The least time between two deliveries of one rule.
const PACE_MS: i64 = 30_000;

/// The same once it was delivered [`Limits::per_hour`] times within an hour,
/// and how long a rule that seems to go in a circle is watched.
const SLOW_PACE_MS: i64 = 300_000;

/// The same past [`Limits::per_day`] deliveries within a day.
const DAY_PACE_MS: i64 = 1_800_000;

/// An event this soon after the rule's own turn is taken for its echo. A
/// watcher reports what the turn did within seconds.
const ECHO_MS: i64 = 60_000;

/// Echoes in a row before the rule is watched, twice.
const MAX_ECHOES: u32 = 5;

/// What is kept of collected events; the others are only counted.
const MAX_EVENTS: usize = 50;
const MAX_BYTES: usize = 64 * 1024;

/// What one batch carries: a notification shows 8,000 characters.
const BATCH_CHARS: usize = 7_000;

/// A batch that cannot be delivered is tried this often, a minute apart at
/// first and twice as long each time.
const SEND_ATTEMPTS: u32 = 4;
const SEND_AGAIN_MS: i64 = 60_000;

/// A batch's ordinal starts here: single events count from 1.
const FIRST_BATCH: u64 = 1_000_000;

/// Deliveries before the pace slows down; 0 is no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub per_hour: usize,
    pub per_day: usize,
}

/// The session's last turn, which this rule started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastTurn {
    Running,
    Ended { at: i64 },
}

/// Who made the observed call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// The session itself.
    Session,
    /// One of its sub-agents. Which turn started it is not looked up, so its
    /// calls never count as the rule's echo.
    SubAgent,
    /// A worker, the engine, or nobody known.
    Outside,
}

/// A rule that set itself off five times in a row while nothing else did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stopped {
    pub at: i64,
    /// Events that were not delivered since. They are counted, never made up
    /// for.
    pub missed: u64,
}

/// Events that wait to be delivered together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The first ones, as JSON text: a number in a stored value can come back
    /// a digit off, and the record would never compare equal again.
    pub events: Vec<String>,
    /// All of them.
    pub count: u64,
    pub release_at: i64,
}

/// Collected events on their way. Kept until they arrived, so a harness that
/// dies in between sends the same batch again, under the same number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub number: u64,
    pub events: Vec<String>,
    pub count: u64,
    pub attempts: u32,
    /// Not tried again before this.
    #[serde(default)]
    pub next_at: i64,
}

impl Batch {
    /// Its number among the rule's deliveries, for its entry ids.
    pub fn ordinal(&self) -> u64 {
        FIRST_BATCH + self.number
    }

    pub fn was_last_attempt(&self) -> bool {
        self.attempts >= SEND_ATTEMPTS
    }

    fn attempt(&mut self, now: i64) {
        self.next_at = now + (SEND_AGAIN_MS << self.attempts.min(SEND_ATTEMPTS));
        self.attempts += 1;
    }

    /// What the session is notified with.
    pub fn event(&self) -> Value {
        let events: Vec<Value> = self
            .events
            .iter()
            .map(|event| serde_json::from_str(event).unwrap_or(Value::Null))
            .collect();
        let mut batch = json!({ "collected": self.count, "events": events });
        let left_out = self.count.saturating_sub(self.events.len() as u64);
        if left_out > 0 {
            batch["left_out"] = json!(left_out);
        }
        batch
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brake {
    #[serde(default)]
    pub echoes: u32,
    /// The turn the last echo was counted for: ten events of one turn are one
    /// lap, not ten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_of: Option<String>,
    /// It was watched once and nothing else came: what it had collected went
    /// out all the same. If that brings the next echo, it is a circle.
    /// The value is [`Self::echoes`] at that time: only a later one counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probed: Option<u32>,
    /// The deliveries of the last day, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sending: Option<Batch>,
    /// Batches so far.
    #[serde(default)]
    pub batches: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<Stopped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// This event, now.
    Deliver,
    /// This batch, now.
    Send(Batch),
    /// Together with others, not before `release_at`. `moved`: that time is
    /// new.
    Collect { release_at: i64, moved: bool },
    /// The rule goes in a circle and stops: tell the session, once.
    Stop,
    /// Nothing waits, or the rule had stopped before.
    Nothing,
}

impl Brake {
    /// Decide about one event. `turn_id` is the session's last turn, the one
    /// `cause` speaks of.
    pub fn on_event(
        &mut self,
        now: i64,
        cause: Cause,
        turn_id: Option<&str>,
        limits: Limits,
        event: &Value,
    ) -> Verdict {
        if let Some(stopped) = &mut self.stopped {
            stopped.missed += 1;
            return Verdict::Nothing;
        }
        let echo = match cause {
            Cause::OwnTurn(LastTurn::Running) => true,
            Cause::OwnTurn(LastTurn::Ended { at }) => now - at < ECHO_MS,
            _ => false,
        };
        let (before, watched) = (self.echoes, self.echoes >= MAX_ECHOES);
        if !echo {
            // Something else sets it off too: it is no circle.
            self.echoes = 0;
            self.echo_of = None;
            self.probed = None;
        } else if self.echo_of.as_deref() != turn_id {
            self.echoes += 1;
            self.echo_of = turn_id.map(str::to_string);
        }
        let watch = self.echoes >= MAX_ECHOES;
        let next = self.next_delivery(now, limits).max(now);
        // It was the echo of what was sent to find out: quiet once more.
        let answered = echo && self.probed.is_some_and(|at| self.echoes == at + 1);
        let running = cause == Cause::OwnTurn(LastTurn::Running);
        let free = self.held.is_none() && self.sending.is_none();
        if free && next == now && !running && !watch {
            self.delivered(now);
            return Verdict::Deliver;
        }
        let release_at = if watch { now + SLOW_PACE_MS } else { next };
        let moved = self.held.is_none() || watch != watched || (answered && self.echoes != before);
        let held = self.held.get_or_insert_with(|| Held {
            events: Vec::new(),
            count: 0,
            release_at,
        });
        if moved {
            held.release_at = release_at;
        }
        held.count += 1;
        let event = event.to_string();
        let kept: usize = held.events.iter().map(String::len).sum();
        // In order and without a gap: once one did not fit, the later ones
        // are only counted.
        let whole = held.events.len() as u64 + 1 == held.count;
        if whole && held.events.len() < MAX_EVENTS && kept + event.len() <= MAX_BYTES {
            held.events.push(event);
        }
        Verdict::Collect {
            release_at: held.release_at,
            moved,
        }
    }

    /// Decide about the collected events once their time has come. `ending`:
    /// the rule's own time is over in a moment, so they go out now.
    pub fn on_release(&mut self, now: i64, ending: bool) -> Verdict {
        if self.stopped.is_some() {
            return Verdict::Nothing;
        }
        if let Some(batch) = &mut self.sending {
            if batch.next_at > now && !ending {
                return Verdict::Collect {
                    release_at: batch.next_at,
                    moved: false,
                };
            }
            batch.attempt(now);
            return Verdict::Send(batch.clone());
        }
        let Some(held) = &mut self.held else {
            return Verdict::Nothing;
        };
        if held.release_at > now && !ending {
            return Verdict::Collect {
                release_at: held.release_at,
                moved: false,
            };
        }
        if self.echoes >= MAX_ECHOES && !ending {
            if self.probed.is_some_and(|at| self.echoes > at) {
                self.stopped = Some(Stopped {
                    at: now,
                    missed: held.count,
                });
                self.held = None;
                return Verdict::Stop;
            }
            // What did not fit goes next, and is no echo.
            self.probed.get_or_insert(self.echoes);
        }
        // As many whole events as a notification shows; the others go next.
        let mut length = 0;
        let fit = held
            .events
            .iter()
            .take_while(|event| {
                length += event.chars().count() + 1;
                length <= BATCH_CHARS
            })
            .count()
            .max(1)
            .min(held.events.len());
        let events: Vec<String> = held.events.drain(..fit).collect();
        let count = if held.events.is_empty() {
            held.count
        } else {
            events.len() as u64
        };
        held.count -= count;
        if held.count == 0 {
            self.held = None;
        }
        self.batches += 1;
        let mut batch = Batch {
            number: self.batches,
            events,
            count,
            attempts: 0,
            next_at: 0,
        };
        batch.attempt(now);
        self.sending = Some(batch.clone());
        Verdict::Send(batch)
    }

    /// Batch `number` arrived at `now`, or is given up (`None`).
    pub fn sent(&mut self, number: u64, now: Option<i64>, limits: Limits) {
        if self.sending.as_ref().map(|batch| batch.number) != Some(number) {
            return;
        }
        self.sending = None;
        let Some(now) = now else { return };
        self.delivered(now);
        let next = self.next_delivery(now, limits);
        let watch = self.echoes >= MAX_ECHOES;
        if let Some(held) = self.held.as_mut()
            && (!watch || held.release_at <= now)
        {
            held.release_at = held.release_at.max(next);
        }
    }

    /// When the next delivery may be.
    pub fn next_delivery(&self, now: i64, limits: Limits) -> i64 {
        let within = |ms: i64| self.turns.iter().filter(|at| now - **at < ms).count();
        let reached = |count: usize, limit: usize| limit > 0 && count >= limit;
        let pace = if reached(within(DAY_MS), limits.per_day) {
            DAY_PACE_MS
        } else if reached(within(HOUR_MS), limits.per_hour) {
            SLOW_PACE_MS
        } else {
            PACE_MS
        };
        self.turns.last().map_or(now, |last| last + pace)
    }

    /// Events that wait or are on their way.
    pub fn collected(&self) -> Option<u64> {
        let held = self.held.as_ref().map_or(0, |held| held.count);
        let sending = self.sending.as_ref().map_or(0, |batch| batch.count);
        Some(held + sending).filter(|count| *count > 0)
    }

    fn delivered(&mut self, now: i64) {
        self.turns.retain(|at| now - at < DAY_MS);
        self.turns.push(now);
    }
}

/// Where an event came from, as far as the brake cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The session's own call, in a turn this very rule started: for certain
    /// the rule's echo, so it is not delivered at all.
    OwnEcho,
    /// While, or just after, a turn this rule started runs.
    OwnTurn(LastTurn),
    Other,
}

/// Read the cause from the session's last turn. Only a turn this rule started
/// can echo it: two rules that set each other off are slowed down, and so is a
/// circle in a session another harness runs, whose turns have no record here. A turn the person writes into is theirs
/// ([`TurnRecord::take_in`]).
pub fn cause(binding: &Binding, turn: Option<&TurnRecord>, caller: Caller) -> Cause {
    let Some(turn) = turn.filter(|turn| turn.opened_by.as_ref() == Some(&binding.id)) else {
        return Cause::Other;
    };
    match (turn.status.is_terminal(), caller) {
        (_, Caller::SubAgent) => Cause::Other,
        (true, _) => Cause::OwnTurn(LastTurn::Ended {
            at: turn.updated_at,
        }),
        (false, Caller::Session) => Cause::OwnEcho,
        (false, Caller::Outside) => Cause::OwnTurn(LastTurn::Running),
    }
}

/// The line the person reads when a rule stops.
pub fn stopped_text() -> String {
    format!("Stopped: this rule set itself off {MAX_ECHOES} times in a row, and nothing else did.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::turn::TurnStatus;

    const LIMITS: Limits = Limits {
        per_hour: 20,
        per_day: 100,
    };
    const SECOND: i64 = 1_000;
    const MINUTE: i64 = 60 * SECOND;

    fn outside(brake: &mut Brake, now: i64) -> Verdict {
        brake.on_event(now, Cause::Other, None, LIMITS, &json!({ "at": now }))
    }

    fn batch(verdict: Verdict) -> Batch {
        match verdict {
            Verdict::Send(batch) => batch,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_first_event_goes_out_at_once_and_what_follows_together() {
        let mut brake = Brake::default();
        assert_eq!(outside(&mut brake, 0), Verdict::Deliver);
        for second in 1..20 {
            assert_eq!(
                outside(&mut brake, second * SECOND),
                Verdict::Collect {
                    release_at: PACE_MS,
                    moved: second == 1,
                }
            );
        }
        let early = brake.on_release(PACE_MS - 1, false);
        assert!(matches!(early, Verdict::Collect { moved: false, .. }));
        let first = batch(brake.on_release(PACE_MS, false));
        assert_eq!(first.event()["collected"], 19);
        assert_eq!(first.event()["events"][0]["at"], 1_000);
        assert_eq!(first.event().get("left_out"), None);

        // One more comes while they are on their way: it waits for the next.
        outside(&mut brake, PACE_MS);
        assert_eq!(brake.collected(), Some(20));
        // The harness dies and sends the same batch again, and no other, but
        // not before its time: a sweep and new events look earlier.
        let early = brake.on_release(PACE_MS + SEND_AGAIN_MS - 1, false);
        assert!(matches!(early, Verdict::Collect { moved: false, .. }));
        let again = batch(brake.on_release(PACE_MS + SEND_AGAIN_MS, false));
        assert_eq!(again.next_at, PACE_MS + 3 * SEND_AGAIN_MS);
        assert_eq!((again.number, again.count), (first.number, 19));
        assert_eq!(again.attempts, 2);
        brake.sent(first.number, Some(PACE_MS), LIMITS);
        brake.sent(first.number, Some(PACE_MS), LIMITS);
        assert_eq!(brake.collected(), Some(1));
        assert_eq!(brake.turns, [0, PACE_MS]);
        assert_eq!(brake.held.as_ref().unwrap().release_at, 2 * PACE_MS);
        let second = batch(brake.on_release(2 * PACE_MS, false));
        assert_eq!((second.number, second.count), (first.number + 1, 1));
        brake.sent(second.number, Some(2 * PACE_MS), LIMITS);
        assert_eq!(brake.collected(), None);
        // After a quiet while the next one goes out at once again.
        assert_eq!(outside(&mut brake, 5 * MINUTE), Verdict::Deliver);
    }

    /// Runs a brake from 0 to `until`: `event_at` says which seconds bring an
    /// event and what caused it. Returns the deliveries, when it stopped, and
    /// how many events arrived.
    fn run(
        until: i64,
        limits: Limits,
        mut event_at: impl FnMut(i64, &[i64]) -> Option<(Cause, Option<String>)>,
    ) -> (Vec<i64>, Option<i64>, u64) {
        let (mut brake, mut sent, mut arrived) = (Brake::default(), Vec::new(), 0);
        let mut now = 0;
        while now < until {
            match brake.on_release(now, false) {
                Verdict::Send(batch) => {
                    sent.push(now);
                    arrived += batch.count;
                    brake.sent(batch.number, Some(now), limits);
                }
                Verdict::Stop => return (sent, Some(now), arrived),
                _ => {}
            }
            if let Some((cause, turn)) = event_at(now, &sent) {
                let verdict = brake.on_event(now, cause, turn.as_deref(), limits, &json!(now));
                if verdict == Verdict::Deliver {
                    sent.push(now);
                    arrived += 1;
                }
            }
            now += SECOND;
        }
        (sent, None, arrived)
    }

    /// The turn a delivery starts takes ten seconds.
    fn turn_of(now: i64, sent: &[i64]) -> (Cause, Option<String>) {
        match sent.last() {
            None => (Cause::Other, None),
            Some(start) => {
                let end = start + 10 * SECOND;
                let last = if now < end {
                    LastTurn::Running
                } else {
                    LastTurn::Ended { at: end }
                };
                (Cause::OwnTurn(last), Some(format!("t{start}")))
            }
        }
    }

    /// Prevents: "whenever notes.md changes, tidy it", which writes notes.md
    /// and is told so by a watcher that does not say who did it.
    #[test]
    fn a_rule_that_only_sets_itself_off_stops() {
        let (sent, stopped, _) = run(HOUR_MS, LIMITS, |now, sent| {
            let caused = sent.last().is_some_and(|start| now == start + 5 * SECOND);
            (now == 0 || caused).then(|| turn_of(now, sent))
        });
        // Five laps, a watch, one more to see, a second watch.
        assert_eq!(sent.len(), 6, "{sent:?}");
        assert_eq!(sent[5], sent[4] + 5 * SECOND + SLOW_PACE_MS);
        assert_eq!(stopped, Some(sent[5] + 5 * SECOND + SLOW_PACE_MS));
    }

    /// Prevents: six builds that end one after the other looking like a
    /// circle, and the last one never being told.
    #[test]
    fn a_short_honest_burst_arrives_whole() {
        let (_, stopped, arrived) = run(HOUR_MS, LIMITS, |now, sent| {
            (now % (25 * SECOND) == 0 && now < 150 * SECOND).then(|| turn_of(now, sent))
        });
        assert_eq!((stopped, arrived), (None, 6));
        let (_, stopped, arrived) = run(HOUR_MS, LIMITS, |now, sent| {
            (now % (35 * SECOND) == 0 && now < 350 * SECOND).then(|| turn_of(now, sent))
        });
        assert_eq!((stopped, arrived), (None, 10));
    }

    /// Prevents: an inbox, a shop or twelve chats stopping their rule, only
    /// because something always comes while its turn runs; and a paid turn for
    /// each event.
    #[test]
    fn a_busy_rule_slows_down_and_never_stops() {
        let (sent, stopped, _) = run(DAY_MS, LIMITS, |now, sent| {
            (now % (20 * SECOND) == 0).then(|| turn_of(now, sent))
        });
        assert_eq!(stopped, None);
        let first_hour = sent.iter().filter(|at| **at < HOUR_MS).count();
        assert!((20..=32).contains(&first_hour), "{first_hour}");
        // A hundred, then one each half hour.
        assert!((100..=145).contains(&sent.len()), "{}", sent.len());
    }

    /// Prevents: an honest rule stopping because nobody wrote for a week.
    #[test]
    fn a_quiet_rule_answers_every_event_at_once() {
        let (sent, stopped, _) = run(3 * DAY_MS, LIMITS, |now, sent| {
            (now % (30 * MINUTE) == 0).then(|| turn_of(now, sent))
        });
        assert_eq!(stopped, None);
        assert_eq!(sent.len(), 3 * 48);
    }

    #[test]
    fn a_flood_is_counted_but_not_kept_whole() {
        let mut brake = Brake::default();
        outside(&mut brake, 0);
        for _ in 0..200 {
            outside(&mut brake, 1);
        }
        let sent = batch(brake.on_release(PACE_MS, false));
        assert_eq!((sent.count, sent.events.len()), (200, MAX_EVENTS));
        assert_eq!(sent.event()["left_out"], 150);
    }

    /// Prevents: events cut off in the notification and then forgotten.
    #[test]
    fn a_batch_carries_what_a_notification_shows() {
        let mut brake = Brake::default();
        outside(&mut brake, 0);
        let large = json!("x".repeat(3_000));
        for _ in 0..5 {
            brake.on_event(1, Cause::Other, None, LIMITS, &large);
        }
        let mut now = 0;
        let mut counts = Vec::new();
        while brake.collected().is_some() {
            now += PACE_MS;
            let sent = batch(brake.on_release(now, false));
            assert!(sent.event().to_string().chars().count() <= 8_000);
            counts.push(sent.count);
            brake.sent(sent.number, Some(now), LIMITS);
        }
        assert_eq!(counts, [2, 2, 1]);
        // One that is larger by itself goes alone.
        brake.on_event(
            now + 1,
            Cause::Other,
            None,
            LIMITS,
            &json!("x".repeat(20_000)),
        );
        assert_eq!(batch(brake.on_release(now + PACE_MS, false)).count, 1);
    }

    /// Prevents: what did not fit into the first batch after the quiet time
    /// being dropped, as if it had come back.
    #[test]
    fn only_a_new_echo_stops_a_rule_that_was_watched() {
        let large = json!("x".repeat(4_000));
        let echo = |brake: &mut Brake, now: i64, turn: &str| {
            let own = Cause::OwnTurn(LastTurn::Ended { at: now });
            brake.on_event(now, own, Some(turn), LIMITS, &large)
        };
        let watched = || {
            let mut brake = Brake {
                echoes: MAX_ECHOES - 1,
                ..Brake::default()
            };
            echo(&mut brake, 0, "t5");
            echo(&mut brake, 1, "t5");
            let first = batch(brake.on_release(SLOW_PACE_MS, false));
            assert_eq!(first.count, 1);
            brake.sent(first.number, Some(SLOW_PACE_MS), LIMITS);
            brake
        };
        let mut brake = watched();
        let now = SLOW_PACE_MS + PACE_MS;
        assert_eq!(batch(brake.on_release(now, false)).count, 1);
        brake.sent(2, Some(now), LIMITS);
        assert_eq!(brake.on_release(DAY_MS, false), Verdict::Nothing);
        // What was sent caused the next event: quiet again, then it stops.
        let mut brake = watched();
        let Verdict::Collect { release_at, moved } = echo(&mut brake, now, "t6") else {
            panic!("collected");
        };
        assert_eq!((release_at, moved), (now + SLOW_PACE_MS, true));
        assert_eq!(brake.on_release(release_at, false), Verdict::Stop);
    }

    #[test]
    fn a_rule_that_ends_sends_what_it_has() {
        let mut brake = Brake {
            echoes: MAX_ECHOES,
            probed: Some(MAX_ECHOES),
            held: Some(Held {
                events: vec!["1".into()],
                count: 1,
                release_at: HOUR_MS,
            }),
            ..Brake::default()
        };
        assert_eq!(batch(brake.on_release(7, true)).count, 1);
    }

    #[test]
    fn a_stopped_rule_counts_what_it_misses() {
        let mut brake = Brake {
            echoes: MAX_ECHOES + 1,
            probed: Some(MAX_ECHOES),
            held: Some(Held {
                events: vec!["1".into()],
                count: 3,
                release_at: 7,
            }),
            ..Brake::default()
        };
        assert_eq!(brake.on_release(7, false), Verdict::Stop);
        assert_eq!(brake.collected(), None);
        assert_eq!(outside(&mut brake, 8), Verdict::Nothing);
        assert_eq!(brake.stopped, Some(Stopped { at: 7, missed: 4 }));
        assert_eq!(brake.on_release(9, false), Verdict::Nothing);
    }

    /// Prevents: a record that never compares equal to itself again.
    #[test]
    fn a_long_number_survives_the_store() {
        let mut brake = Brake::default();
        outside(&mut brake, 0);
        let event = json!({ "price": 0.123_456_789_012_345_68_f64, "n": 1.0e-7 });
        brake.on_event(1, Cause::Other, None, LIMITS, &event);
        let mut stored = brake.clone();
        for _ in 0..3 {
            stored = serde_json::from_str(&serde_json::to_string(&stored).unwrap()).unwrap();
        }
        assert_eq!(stored, brake);
    }

    fn rule() -> Binding {
        serde_json::from_value(json!({
            "id": "sub_1",
            "owner": { "session_id": "s1" },
            "target": { "function_id": "harness::send" },
            "dedup_key": { "rule": { "text": "whenever notes.md changes, tidy it" } },
            "created_at": 0,
        }))
        .unwrap()
    }

    fn turn(status: TurnStatus, opened_by: Option<&str>, written_at: Option<i64>) -> TurnRecord {
        TurnRecord {
            status,
            opened_by: opened_by.map(str::to_string),
            written_at,
            updated_at: 11_100,
            ..crate::types::turn::tests::record()
        }
    }

    #[test]
    fn only_a_turn_this_rule_started_echoes() {
        let own = turn(TurnStatus::Running, Some("sub_1"), None);
        assert_eq!(cause(&rule(), Some(&own), Caller::Session), Cause::OwnEcho);
        assert_eq!(
            cause(&rule(), Some(&own), Caller::Outside),
            Cause::OwnTurn(LastTurn::Running)
        );
        assert_eq!(cause(&rule(), Some(&own), Caller::SubAgent), Cause::Other);
        let ended = turn(TurnStatus::Completed, Some("sub_1"), None);
        assert_eq!(
            cause(&rule(), Some(&ended), Caller::Outside),
            Cause::OwnTurn(LastTurn::Ended { at: 11_100 })
        );
        for caller in [Caller::Session, Caller::SubAgent, Caller::Outside] {
            let others = turn(TurnStatus::Running, Some("sub_2"), None);
            assert_eq!(cause(&rule(), Some(&others), caller), Cause::Other);
            assert_eq!(cause(&rule(), None, caller), Cause::Other);
        }
    }

    /// Prevents: "whenever you edit a Rust file" going deaf in the turn the
    /// person asked for.
    #[test]
    fn the_persons_turn_stays_theirs_when_an_event_joins_it() {
        let mut persons = turn(TurnStatus::Running, None, Some(7));
        persons.take_in(false, Some(&json!({ "binding": "sub_1" })));
        assert_eq!(
            cause(&rule(), Some(&persons), Caller::Session),
            Cause::Other
        );
        // One the person writes into becomes theirs.
        let mut own = turn(TurnStatus::Running, Some("sub_1"), None);
        own.take_in(true, None);
        assert_eq!(cause(&rule(), Some(&own), Caller::Session), Cause::Other);
    }

    #[test]
    fn only_a_repeating_rule_that_starts_turns_has_a_brake() {
        let mut binding = rule();
        assert!(binding.has_brake());
        binding.lifecycle.once = true;
        assert!(!binding.has_brake());
        binding.lifecycle.once = false;
        binding.target.function_id = "state::set".into();
        assert!(!binding.has_brake());
        // The person chose how often a clock ticks.
        let mut clock = rule();
        clock.source = Some(crate::bindings::SourceSpec {
            function_id: "cron::on-tick".into(),
            namespace: None,
            args: None,
            filters: None,
        });
        assert!(!clock.has_brake());
        let mut plain = rule();
        plain.dedup_key = Some(json!({ "function_id": "x" }));
        assert!(!plain.has_brake());
        plain.dedup_key = Some(json!({ "collect": true }));
        assert!(plain.has_brake());
    }

    /// Prevents: a harness that cannot read the observers another version
    /// stored, after an update or a rollback.
    #[test]
    fn an_observer_reads_with_fields_it_does_not_know_and_without_new_ones() {
        let mut stored = serde_json::to_value(rule()).unwrap();
        assert_eq!(stored.get("brake"), None, "left out until it counts");
        stored["from_a_later_harness"] = json!({ "x": 1 });
        stored["brake"] = json!({ "echoes": 1, "from_a_later_harness": 2 });
        let read: Binding = serde_json::from_value(stored).unwrap();
        assert_eq!(read.brake.unwrap().echoes, 1);
    }
}
