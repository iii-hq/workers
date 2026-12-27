//! What a chat does at its usage limit. No clock and no store: everything it
//! depends on is handed in, so every rule is tested as it stands.

use super::{AskedBy, Ended, How, Limit, LimitWait, Trier, Wait, WaitState};

const MINUTE_MS: i64 = 60_000;

/// Without a time from the provider, the limit is tried again after these,
/// one after the other; refused after the last, the chat gives up.
const STEPS_MS: [i64; 3] = [2 * MINUTE_MS, 5 * MINUTE_MS, 15 * MINUTE_MS];
/// A time the provider names counts only from this far ahead: one that is
/// past, or as good as past, would send the chat round in circles.
const MIN_AHEAD_MS: i64 = 2 * MINUTE_MS;
/// How late a chat may still start by itself.
const MAX_LATE_MS: i64 = 24 * 60 * MINUTE_MS;
/// Tries refused in a row before the chat gives up, whatever times the
/// provider goes on naming.
const MAX_REFUSED: u32 = 20;
/// A turn that ran this long and wrote something was no refused try: the limit
/// it ends at is a new one, unless the person has said meanwhile what the chat
/// is to do. As long as the last step: were it shorter, a chat that gets a line
/// out each time would go round without ever giving up.
pub(super) const WORKED_MS: i64 = STEPS_MS[2];
/// How soon it looks again at what could not start, and how often at the clock.
pub(super) const LOOK_AGAIN_MS: i64 = MINUTE_MS;

/// The chat's record after a turn of it `ended`: `None` when it stands at no
/// limit. `carry_on` is the Chat setting.
pub(super) fn next(
    previous: Option<&Wait>,
    ended: &Ended,
    carry_on: bool,
    now: i64,
) -> Option<Wait> {
    match &ended.how {
        How::Limit(limit) => Some(match previous {
            Some(wait) if !ended.worked || wait.person_said_no || wait.asked_meanwhile => {
                refused(wait.clone(), ended, limit, now)
            }
            _ => first_hit(ended, limit, carry_on, now),
        }),
        How::Unreached => unreached(previous?.clone(), ended, now),
        How::Unclear => unclear(previous?.clone(), ended, now),
        How::Compact => {
            let mut wait = previous?.clone();
            wait.shown.turn_id = ended.turn_id.clone();
            wait.shown.trying = None;
            Some(wait)
        }
        How::Over => None,
    }
}

fn first_hit(ended: &Ended, limit: &Limit, carry_on: bool, now: i64) -> Wait {
    let mut wait = Wait {
        shown: LimitWait {
            session_id: ended.session_id.clone(),
            turn_id: String::new(),
            harness: None,
            provider: None,
            model: None,
            account: None,
            window: None,
            since_ms: now,
            resets_at_ms: None,
            state: WaitState::Off,
            by: AskedBy::Setting,
            due_at_ms: None,
            step: None,
            trying: None,
            last_tried_at_ms: None,
            can_carry_on: false,
        },
        refused: 0,
        person_said_no: false,
        asked_meanwhile: false,
        picked: None,
        met_at_ms: None,
    };
    describe(&mut wait, ended, limit, now);
    if carry_on && ended.can_carry_on {
        match named(limit, now) {
            Some(at) => wait_until(&mut wait, at, None),
            None => wait_step(&mut wait, 0, now),
        }
    }
    wait
}

/// The limit still holds.
fn refused(mut wait: Wait, ended: &Ended, limit: &Limit, now: i64) -> Wait {
    let by_harness = wait.shown.trying == Some(Trier::Harness);
    describe(&mut wait, ended, limit, now);
    wait.shown.last_tried_at_ms = Some(now);
    wait.refused = wait.refused.saturating_add(1);
    if wait.shown.state != WaitState::Waiting || !ended.can_carry_on {
        // A person's own try starts no waiting they have not asked for.
        end_wait(&mut wait, WaitState::Off);
        return wait;
    }
    if by_harness && wait.refused >= MAX_REFUSED {
        end_wait(&mut wait, WaitState::GaveUp);
        return wait;
    }
    let step = wait.shown.step.map(usize::from);
    if let Some(at) = named(limit, now) {
        wait_until(&mut wait, at, None);
    } else if by_harness {
        wait_step(&mut wait, step.map_or(0, |step| step + 1), now);
    } else if wait.shown.due_at_ms.is_none_or(|due| due <= now) {
        // A person's try uses up none of the chat's own.
        wait_step(&mut wait, step.unwrap_or(0), now);
    }
    wait
}

/// The wait after a turn that failed without a word from the limit. Only one
/// the harness started itself goes on waiting; a person sees their own fail.
fn tried_in_vain(mut wait: Wait, ended: &Ended, now: i64) -> Option<Wait> {
    let by_harness = wait.shown.trying == Some(Trier::Harness);
    if !by_harness || wait.shown.state != WaitState::Waiting {
        return None;
    }
    wait.shown.turn_id = ended.turn_id.clone();
    wait.shown.trying = None;
    // From the end of the turn, so the next look is a minute after it.
    wait.shown.last_tried_at_ms = Some(now);
    Some(wait)
}

/// The provider was never asked: no try.
fn unreached(wait: Wait, ended: &Ended, now: i64) -> Option<Wait> {
    let mut wait = tried_in_vain(wait, ended, now)?;
    if is_late(&wait, now) {
        end_wait(&mut wait, WaitState::Late);
    }
    Some(wait)
}

/// A failure that may pass, or may not: a sign-in that has expired looks like
/// a lost connection from here, and a provider that was busy may have been
/// asked. As often as a limit without a time, then it is the failure it says
/// it is.
fn unclear(wait: Wait, ended: &Ended, now: i64) -> Option<Wait> {
    let mut wait = tried_in_vain(wait, ended, now)?;
    let step = wait.shown.step.map_or(0, |step| usize::from(step) + 1);
    wait_step(&mut wait, step, now);
    (wait.shown.state == WaitState::Waiting).then_some(wait)
}

/// What the ended turn and its failure say, whatever follows from it.
fn describe(wait: &mut Wait, ended: &Ended, limit: &Limit, now: i64) {
    let shown = &mut wait.shown;
    if shown.harness != ended.harness
        || shown.provider != ended.provider
        || shown.model != ended.model
        || shown.account != ended.account
    {
        // Another limit: what was said about the last one is not about it.
        (shown.window, shown.resets_at_ms) = (None, None);
    }
    shown.turn_id = ended.turn_id.clone();
    shown.harness = ended.harness.clone();
    shown.provider = ended.provider.clone();
    shown.model = ended.model.clone();
    shown.account = ended.account.clone();
    shown.can_carry_on = ended.can_carry_on;
    shown.trying = None;
    if limit.window.is_some() {
        shown.window = limit.window.clone();
    }
    // The limit holds now, so a time that is past was wrong.
    let ahead = |at: &i64| *at > now;
    shown.resets_at_ms = limit
        .resets_at_ms
        .filter(ahead)
        .or(shown.resets_at_ms.filter(ahead));
    wait.picked = ended.account.clone();
    wait.met_at_ms = Some(now);
}

fn named(limit: &Limit, now: i64) -> Option<i64> {
    limit.resets_at_ms.filter(|at| at - now >= MIN_AHEAD_MS)
}

fn wait_until(wait: &mut Wait, at: i64, step: Option<u8>) {
    wait.shown.state = WaitState::Waiting;
    wait.shown.due_at_ms = Some(at);
    wait.shown.step = step;
}

/// Wait `step` (from 0) out, or give up when there is no such step.
fn wait_step(wait: &mut Wait, step: usize, now: i64) {
    match (STEPS_MS.get(step), u8::try_from(step)) {
        (Some(pause), Ok(step)) => wait_until(wait, now + pause, Some(step)),
        _ => end_wait(wait, WaitState::GaveUp),
    }
}

/// Wait for the time the provider named, for `by`. False, and nothing
/// changed, when there is none ahead.
pub(super) fn wait_for_reset(wait: &mut Wait, by: AskedBy, now: i64) -> bool {
    let Some(at) = wait.shown.resets_at_ms.filter(|at| *at > now) else {
        return false;
    };
    wait_until(wait, at, None);
    wait.shown.by = by;
    true
}

/// Nothing starts by itself any more: `state` says why.
pub(super) fn end_wait(wait: &mut Wait, state: WaitState) {
    wait.shown.state = state;
    wait.shown.due_at_ms = None;
    wait.shown.step = None;
}

/// When the harness looks at a waiting chat next: when it is due, but never
/// within a minute of its last try. `None` when it does not wait.
pub(super) fn look_at(wait: &Wait, now: i64) -> Option<i64> {
    let due = match wait.shown.state {
        WaitState::Waiting => wait.shown.due_at_ms?,
        _ => return None,
    };
    // A try ahead of the clock says the clock was set back: it counts for nothing.
    let tried = wait.shown.last_tried_at_ms.filter(|at| *at <= now);
    Some(tried.map_or(due, |at| due.max(at + LOOK_AGAIN_MS)))
}

pub(super) fn is_due(wait: &Wait, now: i64) -> bool {
    look_at(wait, now).is_some_and(|at| at <= now)
}

pub(super) fn is_late(wait: &Wait, now: i64) -> bool {
    let due = wait.shown.due_at_ms;
    due.is_some_and(|due| now - due > MAX_LATE_MS)
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
