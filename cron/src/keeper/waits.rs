//! A schedule whose model cannot work waits, says so, and then runs once.
//!
//! **No run waits.** A fire asks first ([`ready`]). Is the model at its limit,
//! the write that deals with the fire says so in the log ([`Waiting`]), and
//! nothing is claimed. The fires after it join it there.
//!
//! **One run is owed.** A task of the schedule's own looks when the time comes,
//! and once a minute before that: the limit may be lifted early. The run is
//! claimed as any other, by the compare-and-set that ends the wait, so a
//! restart in between finds the one or the other.

use tokio::sync::oneshot;

use super::*;
use crate::definition::Work;
use crate::log::Waiting;
use crate::ready::{self, Answer, Wait};

/// How long until the next try when nobody names a time, from the first one on,
/// in minutes. The last one again and again.
const GAPS: [i64; 5] = [2, 5, 15, 30, 60];

/// Why a fire waits.
pub(super) enum Held {
    /// The schedule waits already.
    Already,
    /// With the target that was asked about.
    Begins(Wait, Work),
}

/// The wait that starts with the fire at `at`, which is not in it yet.
fn begins(id: &str, at: i64, wait: &Wait, now: i64) -> Waiting {
    let begun = Waiting {
        id: id.to_string(),
        reason: wait.reason,
        since: at,
        until: None,
        provider_named: false,
        tries: 0,
        at,
        before: None,
        passed: 0,
    };
    put_off(&begun, wait, now).unwrap_or(begun)
}

/// The wait after `wait` was answered. `None` when that changes nothing.
fn put_off(waiting: &Waiting, wait: &Wait, now: i64) -> Option<Waiting> {
    let (until, provider_named, tries) = match wait.until {
        Some(until) => (until, wait.provider_named, 0),
        // The time it waits for is still to come.
        None if waiting.until.is_some_and(|until| until > now) => return None,
        None => {
            let nth = usize::try_from(waiting.tries).unwrap_or(usize::MAX);
            let gap = GAPS[nth.min(GAPS.len() - 1)];
            (now + gap * 60_000, false, waiting.tries.saturating_add(1))
        }
    };
    let next = Waiting {
        reason: wait.reason,
        until: Some(until),
        provider_named,
        tries,
        ..waiting.clone()
    };
    (next != *waiting).then_some(next)
}

/// Whether the run a schedule owes is not to be made any more: it was paused,
/// or it ended.
fn nobody_wants_it(definition: &Definition, log: &Log) -> bool {
    !definition.enabled || definition.is_over(log.fired, now_ms())
}

/// The log once the run it owes is claimed, or not wanted any more.
pub(super) fn owed(definition: &Definition, log: &Log, run: &Run) -> Option<Log> {
    if !log.holds(&run.id) && nobody_wants_it(definition, log) {
        return log.waited_in_vain();
    }
    log.claimed_after_wait(run)
}

/// The log once the fire at `at`, and the ones before it nobody dealt with,
/// wait.
pub(super) fn joined(
    definition: &Definition,
    log: &Log,
    at: i64,
    begins: Option<Waiting>,
) -> Option<Log> {
    log.held(at, gap(definition, log, instant(at - 1)), begins)
}

/// When a schedule that waits `until` then looks next: a moment after that, or
/// at the next whole minute, which may be before. `turn` is how long it leaves
/// to the ones that waited longer. Did it look since its time came, and could
/// not start, the minute counts.
fn next_look(
    until: DateTime<Utc>,
    turn: TimeDelta,
    looked: DateTime<Utc>,
    now: DateTime<Utc>,
    patience: &Patience,
) -> DateTime<Utc> {
    let every = patience.look.num_milliseconds().max(1);
    let past = now.timestamp_millis().rem_euclid(every);
    let minute = now + TimeDelta::milliseconds(every - past) + turn;
    let due = until + patience.after;
    // Between the two the chats at the same limit carry on: they go first.
    if due <= looked || minute < until {
        return minute;
    }
    due.max(now) + turn
}

impl Keeper {
    /// Whether a fire of the schedule has to wait. Asks before the claim, and
    /// leaves the fires of a schedule that waits to its own clock.
    pub(super) async fn held_back(&self, entry: &Entry) -> Option<Held> {
        if !self.catch_up_on_a_pause(entry).await {
            return Some(Held::Already);
        }
        let log = entry.log();
        if log.waiting.is_some() {
            return Some(Held::Already);
        }
        match self.asked(entry).await {
            (Answer::Wait(wait), target) => Some(Held::Begins(wait, target)),
            _ => None,
        }
    }

    /// Asks whether the schedule's model can work now, and for which target that
    /// was. One that was changed while it asked is asked about again.
    async fn asked(&self, entry: &Entry) -> (Answer, Work) {
        loop {
            let definition = entry.definition();
            let answer = ready::now(self.bus.as_ref(), &definition, &entry.log()).await;
            if entry.definition().target == definition.target {
                return (answer, definition.target.clone());
            }
        }
    }

    /// Ends a wait that was over with a pause, when State did not take that in.
    /// `false` when it still does not.
    async fn catch_up_on_a_pause(&self, entry: &Entry) -> bool {
        if !entry.unowed.load(Ordering::SeqCst) {
            return true;
        }
        let written = self
            .write_log(entry, on_disk, |_, log| log.waited_in_vain())
            .await;
        if written.is_ok() {
            entry.unowed.store(false, Ordering::SeqCst);
        }
        written.is_ok()
    }

    /// Writes down that the fire at `at` waits. `false` when it does not: it is
    /// dealt with already, or somebody asked to skip it, or nobody wants it.
    /// The claim says which. One that State does not take in time is missed, as
    /// one that cannot be claimed.
    pub(super) async fn hold(
        self: &Arc<Self>,
        entry: &Arc<Entry>,
        at: i64,
        held: &Held,
        late: bool,
        give_up: DateTime<Utc>,
    ) -> bool {
        let id = new_id();
        let mut retry = Retry::new();
        let changed = AtomicBool::new(false);
        loop {
            let written = self
                .write_log(entry, on_disk, |definition, log| {
                    let over = definition.is_past_its_end(now_ms());
                    let unwanted = late && (over || definition.missed != Missed::RunOnce);
                    if unwanted || !entry.expects(definition, log, at) {
                        return None;
                    }
                    let begins = match held {
                        // That wait is over: this fire is none of it.
                        Held::Already if entry.unowed.load(Ordering::SeqCst) => return None,
                        Held::Already => None,
                        Held::Begins(wait, target) => {
                            changed.store(definition.target != *target, Ordering::SeqCst);
                            Some(begins(&id, at, wait, now_ms()))
                        }
                    };
                    let next = joined(definition, log, at, begins)?;
                    let skip_past = late.then(|| past_skip(definition, &next, Utc::now()));
                    Some(skip_past.flatten().unwrap_or(next))
                })
                .await;
            match written {
                Ok(written) => {
                    if written && late {
                        lock(&entry.owed).take();
                    }
                    // Also after a write whose answer was lost. What was
                    // answered for another target is asked again at once.
                    self.keep_waiting(entry, changed.load(Ordering::SeqCst));
                    return written;
                }
                Err(error) if Utc::now() >= give_up => {
                    tracing::warn!(id = %entry.id, at, %error, "a fire was not kept waiting: State did not answer");
                    return true;
                }
                Err(_) => retry.wait().await,
            }
        }
    }

    /// Has the fires that passed until then wait with the others of a schedule
    /// that waits already: the one run it owes is for them too. `false` when it
    /// does not wait, or nothing passed.
    pub(super) async fn hold_missed(
        &self,
        entry: &Arc<Entry>,
        until: DateTime<Utc>,
    ) -> Result<bool, Unavailable> {
        self.write_log(entry, on_disk, |definition, log| {
            log.waiting.as_ref()?;
            let last = entry.passed(definition, log, until)?.last;
            if !entry.expects(definition, log, last) {
                return None;
            }
            let next = joined(definition, log, last, None)?;
            Some(past_skip(definition, &next, until).unwrap_or(next))
        })
        .await
    }

    /// Has a schedule that waits look by its own clock. `at_once` starts it over
    /// and looks before anything else: what it runs, or where, may be another by
    /// now.
    pub(super) fn keep_waiting(self: &Arc<Self>, entry: &Arc<Entry>, at_once: bool) {
        if entry.log().waiting.is_none() {
            return;
        }
        let mut clock = lock(&entry.waits);
        // It goes on: started over by each fire that joins, it would never come
        // to look.
        if !at_once && clock.task.is_some() {
            return;
        }
        clock.nth += 1;
        let task = tokio::spawn(self.clone().wait_out(entry.clone(), clock.nth, at_once));
        if let Some(before) = clock.task.replace(task) {
            before.abort();
        }
    }

    /// Looks again and again whether the run can start, until nothing is owed.
    async fn wait_out(self: Arc<Self>, entry: Arc<Entry>, nth: u64, mut at_once: bool) {
        // Every schedule is there before they are put in a line.
        drop(self.membership.lock().await);
        let mut looked = DateTime::<Utc>::MIN_UTC;
        loop {
            let waiting = entry.log().waiting.clone();
            let Some(waiting) = waiting.filter(|_| !entry.is_deleted()) else {
                if entry.stops_waiting(nth) {
                    return;
                }
                continue;
            };
            if !at_once {
                let until = instant(waiting.until.unwrap_or_default());
                let turn = self.turn_after(&self.longer(&entry, &waiting));
                let next = next_look(until, turn, looked, Utc::now(), &self.patience);
                let _ = sleep_until(next).await;
            }
            looked = Utc::now();
            let (keeper, entry) = (self.clone(), entry.clone());
            let (clock, done) = oneshot::channel();
            // On its own: a clock that starts over does not stop a claim, or
            // the run after it. That one it does not wait for: fires may wait
            // again meanwhile.
            tokio::spawn(async move { keeper.look(&entry, at_once, clock).await });
            let _ = done.await;
            at_once = false;
        }
    }

    /// The schedules that have waited longer until the same time. When nobody
    /// named one, each has a time of its own, and the limit may be the same.
    fn longer(&self, entry: &Entry, waiting: &Waiting) -> Vec<Arc<Entry>> {
        let mut entries = self.entries();
        entries.retain(|other| {
            other.log().waiting.as_ref().is_some_and(|others| {
                let unnamed = !others.provider_named && !waiting.provider_named;
                (unnamed || others.until == waiting.until)
                    && (others.since, &other.id) < (waiting.since, &entry.id)
            })
        });
        entries
    }

    /// How much later than `longer`, which go first, one starts.
    fn turn_after(&self, longer: &[Arc<Entry>]) -> TimeDelta {
        self.patience.apart * i32::try_from(longer.len()).unwrap_or(i32::MAX)
    }

    /// Makes the run a schedule owes, if its model can work now. `at_once`: not
    /// by its clock, which goes on once `clock` is dropped.
    async fn look(self: &Arc<Self>, entry: &Arc<Entry>, at_once: bool, clock: oneshot::Sender<()>) {
        // Another one is about to, behind a run in progress perhaps. What was
        // changed meanwhile is looked at after it.
        let looking = match entry.looking.try_lock() {
            Ok(looking) => looking,
            Err(_) if at_once => entry.looking.lock().await,
            Err(_) => return,
        };
        let over = self
            .write_log(entry, on_disk, |definition, log| {
                nobody_wants_it(definition, log).then(|| log.waited_in_vain())?
            })
            .await;
        if !matches!(over, Ok(false)) || !self.may_go_on(entry).await {
            return;
        }
        let Some(waiting) = entry.log().waiting.clone() else {
            return;
        };
        let due = instant(waiting.until.unwrap_or_default()) + self.patience.after;
        if Utc::now() < due {
            // The limit is back early, and this one found it: the ones that
            // have waited longer look too, and go first.
            let longer = self.longer(entry, &waiting);
            if !at_once {
                for other in &longer {
                    self.keep_waiting(other, true);
                }
            }
            let turn = self.turn_after(&longer).to_std();
            tokio::time::sleep(turn.unwrap_or_default()).await;
        }
        // After a restart the workers come back one by one.
        let patience = self.patience.grace.to_std().unwrap_or_default();
        target_is_there(self.bus.as_ref(), &entry.definition(), patience).await;
        let _turn = entry.turn.lock().await;
        // The run before it may have met the limit again.
        if !self.may_go_on(entry).await {
            return;
        }
        let give_up = Utc::now() + self.patience.grace;
        let claim = self.claim(entry, &Cause::Owed, give_up).await;
        // Fires may wait for the limit again while this one runs.
        drop((looking, clock));
        if let Claim::Taken(started) = claim {
            self.carry_out(entry, Cause::Owed, *started).await;
        }
    }

    /// Asks again. Is the limit still used up, the wait goes on as was
    /// answered.
    async fn may_go_on(&self, entry: &Entry) -> bool {
        if !self.catch_up_on_a_pause(entry).await {
            return false;
        }
        let log = entry.log();
        let Some(waiting) = &log.waiting else {
            return false;
        };
        let (answer, target) = self.asked(entry).await;
        match answer {
            Answer::Ready => true,
            // The time it was told stands: the harness may be restarting too.
            Answer::Unknown => waiting.until.is_none_or(|until| until <= now_ms()),
            Answer::Wait(wait) => {
                // Not written: it asks again in a minute.
                let _ = self
                    .write_log(entry, on_disk, |definition, log| {
                        if definition.target != target {
                            return None;
                        }
                        let waiting = put_off(log.waiting.as_ref()?, &wait, now_ms())?;
                        Some(Log {
                            waiting: Some(waiting),
                            ..log.clone()
                        })
                    })
                    .await;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::Reason;

    const MINUTE: i64 = 60_000;

    fn wait(until: Option<i64>, provider_named: bool) -> Wait {
        Wait {
            reason: Reason::Limit,
            until,
            provider_named,
        }
    }

    #[test]
    fn a_limit_nobody_names_a_time_for_is_tried_less_and_less_often() {
        let unnamed = wait(None, false);
        let mut now = 5 * MINUTE;
        let mut waiting = begins("w", now, &unnamed, now);
        for gap in [2, 5, 15, 30, 60, 60, 60] {
            assert_eq!(waiting.until, Some(now + gap * MINUTE));
            assert!(!waiting.provider_named);
            // Looked at in between, it stays as it is.
            let between = now + gap * MINUTE - 1;
            assert_eq!(put_off(&waiting, &unnamed, between), None);
            now += gap * MINUTE;
            waiting = put_off(&waiting, &unnamed, now).unwrap();
        }
        // A new time from the provider counts, and the tries start over.
        let named = wait(Some(now + 7), true);
        let told = put_off(&waiting, &named, now).unwrap();
        assert_eq!((told.until, told.provider_named), (Some(now + 7), true));
        assert_eq!(put_off(&told, &named, now), None);
        let after = put_off(&told, &unnamed, now + 7).unwrap();
        assert_eq!(after.until, Some(now + 7 + 2 * MINUTE));
    }

    #[test]
    fn it_looks_every_minute_and_a_moment_after_its_time() {
        let patience = Patience::default();
        let at = |ms: i64| instant(1_700_000_040_000 + ms);
        let never = DateTime::<Utc>::MIN_UTC;
        let look = |until: i64, turn: i64, looked: DateTime<Utc>, now: i64| {
            let turn = TimeDelta::seconds(turn);
            let next = next_look(at(until), turn, looked, at(now), &patience);
            (next - at(0)).num_milliseconds()
        };
        assert_eq!(at(0).timestamp() % 60, 0);
        // Long before: the next whole minute, one after the other.
        assert_eq!(look(10 * MINUTE, 0, never, 20_000), MINUTE);
        assert_eq!(look(10 * MINUTE, 6, never, 20_000), MINUTE + 6_000);
        // The minute it is due, it leaves the first moment to the chats.
        assert_eq!(look(MINUTE, 0, never, 20_000), MINUTE + 10_000);
        assert_eq!(look(MINUTE, 6, never, 20_000), MINUTE + 16_000);
        // Its time passed while nothing ran: now, one after the other.
        assert_eq!(look(-MINUTE, 0, never, 20_000), 20_000);
        assert_eq!(look(-MINUTE, 6, never, 20_000), 26_000);
        // It looked, and State did not answer.
        assert_eq!(look(0, 0, at(10_500), 11_000), MINUTE);
    }
}
