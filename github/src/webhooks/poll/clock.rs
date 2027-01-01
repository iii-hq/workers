//! When the worker looks at GitHub again.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use tokio::time::Instant;

use super::glance::Stamp;
use super::required::Kept;
use crate::reads::gh::Rate;
use crate::webhooks::standing;
use crate::webhooks::types::Watch;

const CHECKS_EVERY: Duration = Duration::from_secs(30);
/// The first wait after GitHub refused; it doubles up to `LONGEST_WAIT`.
const FIRST_WAIT: Duration = Duration::from_secs(120);
const LONGEST_WAIT: Duration = Duration::from_secs(15 * 60);

/// All of it is read at one turn in so many, whatever the glances say: a changed
/// comment does not always move what they see. That is within 15 minutes, and
/// later when the turns are further apart because few points are left.
const WHOLE_EVERY: u32 = 7;

/// When a watch was last looked at, and how it was.
pub(super) struct Looked {
    /// When its turn was last, and that of its checks.
    turn: Instant,
    checks: Instant,
    /// When all of it was last read, and how it was. Without it the next turn
    /// reads all of it.
    whole: Option<(Instant, Stamp)>,
    /// How it was when its checks were last read, alone or with all of it.
    last: Option<Stamp>,
    /// What `health` said then.
    error: Option<String>,
}

/// When to look again. In memory: after a restart everything is due.
#[derive(Default)]
pub(in crate::webhooks) struct Clock {
    pub(super) looked: BTreeMap<String, Looked>,
    /// When a request last asked for a watch, whatever came of it.
    tried: BTreeMap<String, Instant>,
    /// Which checks were required when somebody last asked.
    pub(super) required: Kept,
    /// What is left of the hour's points decides how often.
    rate: Option<Rate>,
    refusals: u32,
    not_before: Option<Instant>,
}

impl Clock {
    fn every(&self) -> Duration {
        Duration::from_millis(Rate::list_refresh_ms(self.rate.as_ref(), Utc::now()))
    }
    /// Slower than usual as soon as the hour's points run low.
    fn checks_every(&self) -> Duration {
        match Rate::refresh_ms(self.rate.as_ref(), Utc::now()) {
            0..=60_000 => CHECKS_EVERY,
            ms => Duration::from_millis(ms),
        }
    }
    pub(super) fn refused(&mut self, now: Instant) {
        let wait = FIRST_WAIT * 2u32.pow(self.refusals.min(8));
        self.refusals += 1;
        self.not_before = Some(now + wait.min(LONGEST_WAIT));
    }
    pub(super) fn answered(&mut self, rate: Option<Rate>) {
        self.refusals = 0;
        self.not_before = None;
        self.rate = rate.or(self.rate.take());
    }
    pub(super) fn saw(&mut self, id: &str, now: Instant, whole: bool) {
        let looked = self.looked.entry(id.to_owned()).or_insert(Looked {
            turn: now,
            checks: now,
            whole: None,
            last: None,
            error: None,
        });
        looked.checks = now;
        if whole {
            looked.turn = now;
        }
    }
    /// How a look that began at `now` found it, and what it left in `health`.
    pub(super) fn read(&mut self, w: &Watch, now: Instant, whole: bool, stamp: &Stamp) {
        self.saw(&w.spec.watch_id, now, whole);
        if let Some(looked) = self.looked.get_mut(&w.spec.watch_id) {
            if whole {
                looked.whole = Some((now, stamp.clone()));
            }
            looked.last = Some(stamp.clone());
            looked.error.clone_from(&w.error);
        }
    }
    /// Reads all of it at its next turn, whatever a glance says.
    pub(in crate::webhooks) fn ask_whole(&mut self, id: &str) {
        if let Some(looked) = self.looked.get_mut(id) {
            looked.whole = None;
        }
    }
    /// Whether it is time to read all of it, without a glance first. `checks`:
    /// somebody waits for its checks, and hears when they do not report.
    pub(super) fn needs_whole(&self, w: &Watch, now: Instant, checks: bool) -> bool {
        let whole = self.looked.get(&w.spec.watch_id);
        let Some((at, _)) = whole.and_then(|looked| looked.whole.as_ref()) else {
            return true;
        };
        let ago = now.duration_since(*at);
        // A turn comes with a tick, a little early or late.
        let old = ago + self.every() / 2 >= self.every() * WHOLE_EVERY;
        let utc = Utc::now();
        let before = utc - TimeDelta::from_std(ago).unwrap_or_default();
        old || w.progress.overdue || (checks && standing::time_is_up(w, before, utc))
    }
    /// Whether a look would find something else than the one before. At a turn of
    /// its own that is the last whole one and the last one at its checks: what is
    /// again as the whole one had it was something else in between.
    pub(super) fn moved(&self, w: &Watch, stamp: &Stamp, whole: bool) -> bool {
        let looked = self.looked.get(&w.spec.watch_id);
        let looks = looked.and_then(|l| Some((&l.whole.as_ref()?.1, l.last.as_ref()?)));
        looks.is_none_or(|(all, last)| {
            stamp.moved_since(last, false) || (whole && stamp.moved_since(all, true))
        })
    }
    /// Whether it is in every way as the last look read it.
    pub(super) fn is_as_read(&self, w: &Watch, stamp: &Stamp) -> bool {
        let looked = self.looked.get(&w.spec.watch_id);
        let last = looked.and_then(|looked| looked.last.as_ref());
        last.is_some_and(|last| !stamp.moved_since(last, true))
    }
    pub(super) fn error(&self, w: &Watch) -> Option<&String> {
        self.looked.get(&w.spec.watch_id)?.error.as_ref()
    }
    /// Looks at a watch again as soon as possible: somebody observes it again.
    pub(in crate::webhooks) fn forget(&mut self, id: &str) {
        self.looked.remove(id);
    }
    pub(super) fn tries(&mut self, id: &str, now: Instant) {
        self.tried.insert(id.to_owned(), now);
    }
    pub(super) fn tried(&self, id: &str) -> Option<Instant> {
        self.tried.get(id).copied()
    }
    /// Only these are watched any more.
    pub(super) fn keep(&mut self, live: impl Fn(&str) -> bool) {
        self.looked.retain(|id, _| live(id));
        self.tried.retain(|id, _| live(id));
    }
    /// Which of the observed watches to look at now, and whether as a whole.
    /// One that is due takes those along that would be soon: they share the
    /// request. One looked at a moment ago waits, or every observer that comes
    /// back would bring a look at all of them.
    pub(super) fn due<'a>(&self, observed: &[&'a Watch], now: Instant) -> (Vec<&'a Watch>, bool) {
        if self.not_before.is_some_and(|at| now < at) {
            return (Vec::new(), false);
        }
        let looked = |w: &Watch| self.looked.get(&w.spec.watch_id);
        let every = self.every();
        let waited = |w: &Watch, long: Duration| {
            looked(w).is_none_or(|l| now.duration_since(l.turn) >= long)
        };
        if observed.iter().any(|w| waited(w, every)) {
            let soon = observed.iter().copied().filter(|w| waited(w, every / 2));
            return (soon.collect(), true);
        }
        let every = self.checks_every();
        let running = observed.iter().copied().filter(|w| {
            checks_running(w) && looked(w).is_some_and(|l| now.duration_since(l.checks) >= every)
        });
        (running.collect(), false)
    }
}

/// A check that waits for a person can wait for days: that is not running.
fn checks_running(w: &Watch) -> bool {
    w.snapshot.ci.values().any(|ci| {
        matches!(
            ci.status.as_str(),
            "queued" | "in_progress" | "pending" | "requested"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhooks::types::{WatchRequest, WatchState};
    use serde_json::json;

    fn a_watch(id: &str, check: Option<&str>) -> Watch {
        let request = json!({ "watch_id": id, "repo": "owner/repo", "number": 1, "expires_at": "2099-01-01T00:00:00Z" });
        let request: WatchRequest = serde_json::from_value(request).unwrap();
        let mut w = Watch {
            spec: request.validate().unwrap(),
            status: WatchState::Active,
            snapshot: Default::default(),
            lease_id: None,
            error: None,
            seen: Default::default(),
            orphaned_at: None,
            issue: None,
            progress: Default::default(),
            standing: Default::default(),
            stopped_because: None,
            limits: Default::default(),
            held: Vec::new(),
            named: false,
        };
        if let Some(status) = check {
            let ci = json!({ "sha": "head-1", "status": status, "conclusion": null, "attempt": 1, "updated_at": "" });
            let ci = serde_json::from_value(ci).unwrap();
            w.snapshot.ci.insert("check_run:7".into(), ci);
        }
        w
    }

    #[tokio::test(start_paused = true)]
    async fn a_whole_look_every_two_minutes_and_running_checks_every_thirty_seconds() {
        let (quiet, busy) = (a_watch("quiet", None), a_watch("busy", Some("in_progress")));
        let all = [&quiet, &busy];
        let mut clock = Clock::default();
        let ids = |(due, whole): (Vec<&Watch>, bool)| {
            let ids: Vec<_> = due.iter().map(|w| w.spec.watch_id.clone()).collect();
            (ids.join(" "), whole)
        };
        let both = ("quiet busy".to_string(), true);
        assert_eq!(ids(clock.due(&all, Instant::now())), both);
        for id in ["quiet", "busy"] {
            clock.saw(id, Instant::now(), true);
        }
        tokio::time::advance(Duration::from_secs(20)).await;
        assert!(clock.due(&all, Instant::now()).0.is_empty());
        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(ids(clock.due(&all, Instant::now())), ("busy".into(), false));
        clock.saw("busy", Instant::now(), false);
        assert!(clock.due(&all, Instant::now()).0.is_empty());
        tokio::time::advance(Duration::from_secs(90)).await;
        assert_eq!(
            ids(clock.due(&all, Instant::now())),
            both,
            "checks alone do not put off a whole look"
        );
        // A check that waits for a person's approval can wait for days.
        assert!(!checks_running(&a_watch("held", Some("waiting"))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_watch_takes_only_those_along_that_would_be_due_soon() {
        let (old, new) = (a_watch("old", None), a_watch("new", None));
        let mut clock = Clock::default();
        let due = |clock: &Clock| {
            let (due, whole) = clock.due(&[&old, &new], Instant::now());
            assert!(whole);
            due.iter()
                .map(|w| w.spec.watch_id.clone())
                .collect::<Vec<_>>()
        };
        clock.saw("old", Instant::now(), true);
        tokio::time::advance(Duration::from_secs(59)).await;
        assert_eq!(due(&clock), ["new"]);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(due(&clock), ["old", "new"]);
    }

    // Prevents: everything read as a whole at each turn just when few points are left.
    #[tokio::test(start_paused = true)]
    async fn with_few_points_a_glance_still_comes_first() {
        let w = a_watch("w", None);
        for (remaining, minutes) in [(4990, 2), (500, 10)] {
            let mut clock = Clock::default();
            clock.answered(Some(Rate {
                limit: 5000,
                remaining,
                reset_at: "2099-01-01T00:00:00Z".into(),
            }));
            let stamp = Stamp::of(&json!({}));
            clock.read(&w, Instant::now(), true, &stamp);
            for turn in 1..=7 {
                tokio::time::advance(Duration::from_secs(minutes * 60)).await;
                let whole = clock.needs_whole(&w, Instant::now(), false);
                assert_eq!(whole, turn == 7, "{minutes}: {turn}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_makes_the_next_look_wait_longer_each_time() {
        let w = a_watch("w", None);
        let mut clock = Clock::default();
        for minutes in [2, 4, 8, 15, 15] {
            clock.refused(Instant::now());
            tokio::time::advance(Duration::from_secs(minutes * 60 - 1)).await;
            assert!(clock.due(&[&w], Instant::now()).0.is_empty(), "{minutes}");
            tokio::time::advance(Duration::from_secs(1)).await;
            assert_eq!(clock.due(&[&w], Instant::now()).0.len(), 1, "{minutes}");
        }
        clock.answered(None);
        clock.refused(Instant::now());
        tokio::time::advance(Duration::from_secs(120)).await;
        assert_eq!(
            clock.due(&[&w], Instant::now()).0.len(),
            1,
            "an answer starts over"
        );
        // Little is left of the hour's points: both slow down.
        clock.answered(Some(Rate {
            limit: 5000,
            remaining: 500,
            reset_at: "2099-01-01T00:00:00Z".into(),
        }));
        assert_eq!(clock.every(), Duration::from_secs(600));
        assert_eq!(clock.checks_every(), Duration::from_secs(300));
    }
}
