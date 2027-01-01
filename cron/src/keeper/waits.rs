//! A schedule whose model cannot work waits, says so, and then runs once.
//!
//! **No run waits.** A fire asks first ([`ready`]). Is the model at its limit,
//! the write that deals with the fire says so in the log ([`Waiting`]), and
//! nothing is claimed. The fires after it join it there.
//!
//! **One run is owed.** A task of the schedule's own looks when the time comes,
//! on news of a change, and less and less often in between. The run is
//! claimed as any other, by the compare-and-set that ends the wait, so a
//! restart in between finds the one or the other.

use tokio::sync::oneshot;

mod checks;

use super::*;
use crate::definition::Work;
use crate::log::Waiting;
use crate::ready::{self, Answer, Wait};
use checks::Checks;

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
        revision: 0,
        armed_at: 0,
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

impl Keeper {
    /// Whether a fire of the schedule has to wait. Asks before the claim, and
    /// leaves the fires of a schedule that waits to its own clock.
    pub(super) async fn held_back(&self, entry: &Entry) -> Option<Held> {
        if entry.waiting().is_some() {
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
                        Held::Already => None,
                        Held::Begins(wait, target) => {
                            changed.store(definition.target != *target, Ordering::SeqCst);
                            Some(Waiting {
                                revision: definition.revision,
                                armed_at: definition.armed_at,
                                ..begins(&id, at, wait, now_ms())
                            })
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
        let mut clock = lock(&entry.waits);
        if entry.log().waiting.is_none() {
            return;
        }
        // It goes on: started over by each fire that joins, it would never come
        // to look.
        if !at_once && clock.task.is_some() {
            return;
        }
        clock.nth += 1;
        let checks = Checks::new(self.bus.chat_changes(), &self.patience);
        let task = tokio::spawn(
            self.clone()
                .wait_out(entry.clone(), clock.nth, at_once, checks),
        );
        if let Some(before) = clock.task.replace(task) {
            before.abort();
        }
    }

    /// Looks again and again whether the run can start, until nothing is owed.
    async fn wait_out(
        self: Arc<Self>,
        entry: Arc<Entry>,
        nth: u64,
        mut at_once: bool,
        mut checks: Checks,
    ) {
        // Every schedule is there before they are put in a line.
        drop(self.membership.lock().await);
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
                let turn = || self.turn_after(&self.longer(&entry, &waiting));
                checks.wait(Utc::now, until, turn, &self.patience).await;
            }
            checks.looked = Utc::now();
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
        if entry.log().waiting.is_none() {
            return;
        }
        let over = self
            .write_log(entry, on_disk, |definition, log| {
                match log.waiting {
                    Some(_) => nobody_wants_it(definition, log).then(|| log.waited_in_vain())?,
                    // A pause ended it: that is written down now.
                    None => Some(log.clone()),
                }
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
        let Some(waiting) = entry.waiting() else {
            return false;
        };
        let (answer, target) = self.asked(entry).await;
        match answer {
            Answer::Ready => true,
            // The time it was told stands: the harness may be restarting too.
            Answer::Unknown => waiting.until.is_none_or(|until| until <= now_ms()),
            Answer::Wait(wait) => {
                // Not written: the next check asks again.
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
}
