//! What a chat does at its usage limit. No clock and no store: everything it
//! depends on is handed in, so every rule is tested as it stands.

use super::{
    AskedBy, Early, Ended, How, Limit, LimitWait, Moved, NotReady, Trier, Wait, WaitState,
};

const MINUTE_MS: i64 = 60_000;

/// Without a time from the provider, the limit is tried again after these,
/// one after the other; refused after the last, the chat gives up.
const STEPS_MS: [i64; 3] = [2 * MINUTE_MS, 5 * MINUTE_MS, 15 * MINUTE_MS];
/// The same where a send asked for it: nobody is there to start the chat, so it
/// goes on every hour after the last, for [`SEND_WAITS_MS`].
const SEND_STEPS_MS: [i64; 4] = [2 * MINUTE_MS, 5 * MINUTE_MS, 15 * MINUTE_MS, 30 * MINUTE_MS];
const SEND_EVERY_MS: i64 = 60 * MINUTE_MS;
/// How long such a chat tries without a time from the provider.
const SEND_WAITS_MS: i64 = 24 * 60 * MINUTE_MS;
/// A time the provider names counts only from this far ahead: one that is
/// past, or as good as past, would send the chat round in circles.
const MIN_AHEAD_MS: i64 = 2 * MINUTE_MS;
/// And only up to this far: no plan's limit lasts longer than a month.
pub(super) const MAX_AHEAD_MS: i64 = 32 * 24 * 60 * MINUTE_MS;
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
/// How often a chat looks before its time, at most: an answer in one chat is no promise
/// for the next.
const EARLY_EVERY_MS: i64 = 30 * MINUTE_MS;
/// A wait that is over within this is not worth a word to the conversation above.
const TELL_FROM_MS: i64 = 5 * MINUTE_MS;

/// The chat's record after a turn of it `ended`: `None` when it stands at no
/// limit, and waits for nothing else. `carry_on` is the Chat setting.
pub(super) fn next(
    previous: Option<&Wait>,
    ended: &Ended,
    carry_on: bool,
    now: i64,
) -> Option<Wait> {
    let waits_for_send =
        |wait: &&Wait| wait.shown.state == WaitState::Waiting && wait.shown.by == AskedBy::Send;
    // Somebody ended the wait since that was asked.
    let ended_since = previous.is_some_and(|wait| wait.ended_since(ended.asked_at, ended.by_news));
    let waited_already =
        previous.filter(|wait| ended.by_news && waits_without_a_send(wait, ended, now));
    let ended = &Ended {
        asked_by_send: ended.asked_by_send && !ended_since && waited_already.is_none(),
        by_news: waited_already.is_some(),
        ..ended.clone()
    };
    if let Some(wait) = previous.and_then(|wait| too_early(wait, ended, now)) {
        return Some(wait);
    }
    if let Some(wait) = waited_already.and_then(|wait| news_in_vain(wait, ended, now)) {
        return Some(wait);
    }
    let told = previous.and_then(|wait| told_of(wait, ended));
    // What the chat did about an earlier message is not what this one's send asked for.
    let previous = previous.filter(|wait| !ended.asked_by_send || waits_for_send(wait));
    if ended.asked_by_send || previous.is_some_and(|wait| waits_for_send(&wait)) {
        if let Some(reason) = away(&ended.how) {
            return without_provider(previous, ended, reason, now);
        }
        // Nobody is there to see that it never passes.
        if ended.how == How::Unexplained {
            return None;
        }
    }
    match &ended.how {
        How::Limit(limit) => Some(match previous {
            Some(wait) if !ended.worked || wait.person_said_no || wait.asked_meanwhile => {
                refused(wait.clone(), ended, limit, now)
            }
            _ => {
                let mut wait = first_hit(ended, limit, carry_on, now);
                keep_told(&mut wait, ended, told);
                wait
            }
        }),
        How::Unreached => unreached(previous?.clone(), ended, now),
        How::Unclear | How::Unexplained => unclear(previous?.clone(), ended, now),
        How::Compact => {
            let mut wait = previous?.clone();
            wait.shown.turn_id = ended.turn_id.clone();
            wait.shown.trying = None;
            Some(wait)
        }
        How::SignedOut | How::Over => None,
    }
}

/// Whether the chat waits already, and no send asked for it: news that meets the same
/// limit then changes nothing of why it waits, and so of what ends it. Not where the
/// harness tried at its time and a sign-in is missing: the limit is over, and the news
/// waits for that.
fn waits_without_a_send(wait: &Wait, ended: &Ended, now: i64) -> bool {
    let by_harness = wait.shown.trying == Some(Trier::Harness);
    let ahead = (wait.early).is_some_and(|was| was.due_at_ms > now && is_same(&wait.shown, ended));
    wait.shown.state == WaitState::Waiting
        && wait.shown.by != AskedBy::Send
        && !(by_harness && ended.how == How::SignedOut && !ahead)
}

/// News came into a chat that waits for its limit, and failed for a reason that may pass:
/// it goes on waiting as it did. `None` where that is not what happened.
fn news_in_vain(wait: &Wait, ended: &Ended, now: i64) -> Option<Wait> {
    let passes = away(&ended.how).is_some() || ended.how == How::Unexplained;
    if !passes || wait.shown.trying == Some(Trier::Harness) {
        return None;
    }
    let mut wait = wait.clone();
    wait.shown.turn_id = ended.turn_id.clone();
    wait.shown.trying = None;
    wait.shown.last_tried_at_ms = Some(now);
    Some(wait)
}

/// The limit still holds for a chat that looked before its time: it goes back to
/// that, as if it had not looked. `None` where that is not what happened, or the time
/// has come meanwhile.
fn too_early(wait: &Wait, ended: &Ended, now: i64) -> Option<Wait> {
    let was = wait.early?;
    let shown = &wait.shown;
    let by_harness = shown.trying == Some(Trier::Harness);
    let by_send = shown.by == AskedBy::Send;
    // Another limit, or a new message whose own send asked to be carried on. What the
    // chat's own try answers was asked before that try.
    let since = shown.last_tried_at_ms;
    let anew = !by_harness || (since.is_some() && ended.asked_at > since);
    if !is_same(shown, ended) || ended.asked_by_send && !by_send && anew {
        return None;
    }
    let limit = match &ended.how {
        How::Limit(limit) if !ended.worked && ended.can_carry_on => Some(limit),
        How::Unreached | How::Unclear | How::Unexplained
            if by_harness || by_send || ended.by_news =>
        {
            None
        }
        How::SignedOut if ended.by_news => None,
        _ => return None,
    };
    let mut wait = wait.clone();
    if let Some(limit) = limit {
        describe(&mut wait, ended, limit, now);
    }
    wait.shown.turn_id = ended.turn_id.clone();
    wait.shown.trying = None;
    wait.shown.last_tried_at_ms = ended.known_since.or(Some(now));
    match limit.and_then(|limit| waits_until(ended, limit, now)) {
        // One that moves on each time is a refusal like any other, or it never ends.
        Some(at) if at > was.due_at_ms && ended.known_since.is_none() => {
            wait.refused = wait.refused.saturating_add(1);
            match by_harness && wait.refused >= MAX_REFUSED {
                true => end_wait(&mut wait, WaitState::GaveUp),
                false => wait_until(&mut wait, at, None),
            }
        }
        Some(at) => wait_until(&mut wait, at, None),
        None => {
            let due = Some(was.due_at_ms).filter(|due| *due > now)?;
            wait_until(&mut wait, due, was.step);
        }
    }
    Some(wait)
}

/// Why a turn that ended so got no answer, when that may pass.
fn away(how: &How) -> Option<NotReady> {
    match how {
        How::Unreached | How::Unclear => Some(NotReady::ProviderAway),
        How::SignedOut => Some(NotReady::SignedOut),
        How::Limit(_) | How::Unexplained | How::Compact | How::Over => None,
    }
}

/// The provider gave no answer to a message whose send asked to be carried on.
/// `None` once it gives up: the turn's failure is then what came of it.
fn without_provider(
    previous: Option<&Wait>,
    ended: &Ended,
    reason: NotReady,
    now: i64,
) -> Option<Wait> {
    if !ended.can_carry_on {
        return None;
    }
    let mut wait = previous.cloned().unwrap_or_else(|| new_wait(ended, now));
    let by_harness = wait.shown.trying == Some(Trier::Harness);
    let step = wait.shown.step.map(usize::from);
    describe(&mut wait, ended, &Limit::default(), now);
    (wait.shown.window, wait.shown.resets_at_ms) = (None, None);
    wait.shown.reason = reason;
    wait.shown.by = AskedBy::Send;
    if previous.is_none() {
        wait_step(&mut wait, 0, now);
        return Some(wait);
    }
    wait.shown.last_tried_at_ms = Some(now);
    if by_harness {
        wait.shown.tries = wait.shown.tries.saturating_add(1);
        wait_step(&mut wait, step.map_or(0, |step| step + 1), now);
    } else if wait.shown.due_at_ms.is_none_or(|due| due <= now) {
        // A person's try uses up none of the chat's own.
        wait_step(&mut wait, step.unwrap_or(0), now);
    }
    (wait.shown.state == WaitState::Waiting).then_some(wait)
}

fn new_wait(ended: &Ended, now: i64) -> Wait {
    Wait {
        shown: LimitWait {
            session_id: ended.session_id.clone(),
            turn_id: String::new(),
            harness: None,
            provider: None,
            model: None,
            account: None,
            reason: NotReady::Limit,
            window: None,
            since_ms: now,
            resets_at_ms: None,
            state: WaitState::Off,
            by: AskedBy::Setting,
            due_at_ms: None,
            step: None,
            trying: None,
            tries: 0,
            last_tried_at_ms: None,
            can_carry_on: false,
        },
        refused: 0,
        person_said_no: false,
        asked_meanwhile: false,
        ended_at_ms: None,
        picked: None,
        met_at_ms: None,
        untimed_since_ms: None,
        room_at_ms: None,
        early: None,
        early_tries: 0,
        moved: None,
        to_tell: None,
        told: None,
    }
}

/// Whether the turn `ended` on what the chat stands at its limit with.
fn is_same(shown: &LimitWait, ended: &Ended) -> bool {
    shown.harness == ended.harness
        && shown.provider == ended.provider
        && shown.model == ended.model
        && shown.account == ended.account
}

/// Who has heard of the limit the turn `ended` at, when it is still the same one.
fn told_of(wait: &Wait, ended: &Ended) -> Option<String> {
    let told = wait.told.clone();
    told.filter(|_| !ended.worked && is_same(&wait.shown, ended))
}

/// The conversation above is to hear of the wait, unless it has (`told`).
fn keep_told(wait: &mut Wait, ended: &Ended, told: Option<String>) {
    let parent = ended.parent.clone();
    wait.to_tell = parent.filter(|parent| told.as_ref() != Some(parent));
    wait.told = told;
}

fn first_hit(ended: &Ended, limit: &Limit, carry_on: bool, now: i64) -> Wait {
    let mut wait = new_wait(ended, now);
    describe(&mut wait, ended, limit, now);
    if ended.asked_by_send {
        wait.shown.by = AskedBy::Send;
    }
    if (carry_on || ended.asked_by_send) && ended.can_carry_on {
        match waits_until(ended, limit, now) {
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
    // The provider was asked last when somebody met the limit.
    wait.shown.last_tried_at_ms = ended.known_since.or(Some(now));
    wait.refused = wait
        .refused
        .saturating_add(ended.known_since.is_none().into());
    if by_harness {
        wait.shown.tries = wait.shown.tries.saturating_add(1);
    }
    if wait.shown.state != WaitState::Waiting || !ended.can_carry_on {
        // A person's own try starts no waiting they have not asked for.
        end_wait(&mut wait, WaitState::Off);
        return wait;
    }
    // Without a time, a send's tries end by the clock.
    let by_clock = wait.shown.by == AskedBy::Send && named(limit, now).is_none();
    if by_harness && !by_clock && wait.refused >= MAX_REFUSED {
        end_wait(&mut wait, WaitState::GaveUp);
        return wait;
    }
    let step = wait.shown.step.map(usize::from);
    if let Some(at) = waits_until(ended, limit, now) {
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
    let told = told_of(wait, ended);
    let shown = &mut wait.shown;
    if !is_same(shown, ended)
        || !shown.reason.is_limit()
        || limit.window.is_some() && limit.window != shown.window
        || shown.resets_at_ms.is_some_and(|at| at <= now)
    {
        wait.early_tries = 0;
    }
    if !is_same(shown, ended) {
        // Another limit: what was said about the last one is not about it.
        (shown.window, shown.resets_at_ms) = (None, None);
    }
    shown.turn_id = ended.turn_id.clone();
    shown.harness = ended.harness.clone();
    shown.provider = ended.provider.clone();
    shown.model = ended.model.clone();
    shown.account = ended.account.clone();
    shown.can_carry_on = ended.can_carry_on;
    shown.reason = NotReady::Limit;
    shown.trying = None;
    if limit.window.is_some() {
        shown.window = limit.window.clone();
    }
    // The limit holds now, so a time that is past was wrong.
    let ahead = |at: &i64| (1..=MAX_AHEAD_MS).contains(&(at - now));
    shown.resets_at_ms = limit
        .resets_at_ms
        .filter(ahead)
        .or(shown.resets_at_ms.filter(ahead));
    wait.picked = ended.account.clone();
    wait.moved = None;
    wait.met_at_ms = ended.known_since.or(Some(now));
    keep_told(wait, ended, told);
}

fn named(limit: &Limit, now: i64) -> Option<i64> {
    let ahead = MIN_AHEAD_MS..=MAX_AHEAD_MS;
    limit.resets_at_ms.filter(|at| ahead.contains(&(at - now)))
}

/// [`named`], and how near it may be: no provider has refused a turn that asked none,
/// so its time still holds.
fn waits_until(ended: &Ended, limit: &Limit, now: i64) -> Option<i64> {
    match ended.known_since {
        Some(_) => limit
            .resets_at_ms
            .filter(|at| (1..=MAX_AHEAD_MS).contains(&(at - now))),
        None => named(limit, now),
    }
}

fn wait_until(wait: &mut Wait, at: i64, step: Option<u8>) {
    wait.early = None;
    wait.moved = None;
    wait.shown.state = WaitState::Waiting;
    wait.shown.due_at_ms = Some(at);
    wait.shown.step = step;
}

/// Wait `step` (from 0) out, or give up when there is no such step.
fn wait_step(wait: &mut Wait, step: usize, now: i64) {
    // The day begins anew behind a time the provider named: that can be days ahead.
    let since = match (step, wait.untimed_since_ms) {
        (1.., Some(since)) => since,
        _ => *wait.untimed_since_ms.insert(now),
    };
    let at = match wait.shown.by {
        AskedBy::Send => Some(now + SEND_STEPS_MS.get(step).copied().unwrap_or(SEND_EVERY_MS))
            .filter(|at| at - since <= SEND_WAITS_MS),
        AskedBy::Setting | AskedBy::Person => STEPS_MS.get(step).map(|pause| now + pause),
    };
    match (at, u8::try_from(step)) {
        (Some(at), Ok(step)) => wait_until(wait, at, Some(step)),
        _ => end_wait(wait, WaitState::GaveUp),
    }
}

/// Whether the person's automatic rule may take the chat to another account.
pub(super) fn can_move(wait: &Wait) -> bool {
    let shown = &wait.shown;
    shown.state == WaitState::Waiting
        && shown.reason.is_limit()
        && shown.can_carry_on
        && shown.trying.is_none()
        && shown.due_at_ms.is_some()
        && wait.picked.is_some()
}

/// The rule took the chat to the account `to`: it looks there now, and what the old one
/// refused doesn't count.
pub(super) fn move_to(wait: &mut Wait, to: &str, now: i64) {
    if wait.moved.as_ref().is_some_and(|moved| moved.from == to) {
        return move_back(wait);
    }
    let shown = &mut wait.shown;
    let early = wait.early.take();
    let (due_at_ms, step) = match early {
        Some(early) => (Some(early.due_at_ms), early.step),
        None => (shown.due_at_ms, shown.step),
    };
    let (Some(from), Some(due_at_ms)) = (wait.picked.replace(to.into()), due_at_ms) else {
        return;
    };
    // Moved once more before it started, it still comes from the first.
    let mut moved = wait.moved.take().unwrap_or(Moved {
        from,
        due_at_ms,
        step,
        refused: wait.refused,
        told: false,
    });
    moved.told = false;
    // At its own time it starts as it would have.
    wait.moved = Some(moved).filter(|moved| moved.due_at_ms > now);
    wait.refused = 0;
    wait.untimed_since_ms = None;
    shown.due_at_ms = Some(due_at_ms.min(now));
    shown.step = None;
    // The last try was on the old account.
    shown.last_tried_at_ms = None;
}

/// The rule's switch was undone before the chat started: it waits as it did before.
pub(super) fn move_back(wait: &mut Wait) {
    if let Some(moved) = wait.moved.take() {
        wait.picked = Some(moved.from);
        wait.refused = moved.refused;
        wait.shown.due_at_ms = Some(moved.due_at_ms);
        wait.shown.step = moved.step;
    }
}

/// Somebody signed in: a chat that waits for that looks again now.
pub(super) fn signed_in(wait: &mut Wait, now: i64) {
    if wait.shown.state == WaitState::Waiting && wait.shown.reason == NotReady::SignedOut {
        wait.shown.due_at_ms = wait.shown.due_at_ms.map(|due| due.min(now));
    }
}

/// Another chat's turn, begun at `began`, got an answer where this one met its limit:
/// there is room again, so it looks now. Not every time: see [`EARLY_EVERY_MS`].
pub(super) fn room_again(wait: &mut Wait, began: i64, now: i64) {
    if wait.shown.reason != NotReady::Limit || began <= wait.met_at_ms() {
        return;
    }
    if !wait.has_room() {
        wait.room_at_ms = Some(began);
    }
    look_early(wait, now);
}

/// How often a chat looks early because of a reading, for each limit: one can show room
/// that the provider doesn't give yet.
const MAX_READ: u32 = 3;

/// The account whose usage can tell this chat that there is room again.
pub(super) fn reading_for(wait: &Wait, now: i64) -> Option<&str> {
    let shown = &wait.shown;
    let id = shown.account.as_deref()?;
    (can_move(wait)
        && !id.trim().is_empty()
        && id != crate::accounts_facade::tmux::GLOBAL
        && wait.picked == shown.account
        && wait.moved.is_none()
        && wait.early.is_none()
        && wait.early_tries < MAX_READ
        && shown.due_at_ms > Some(now)
        && matches!(shown.window.as_deref(), Some("five_hour" | "week")))
    .then_some(id)
}

/// A reading can warrant a try. Only an answer lifts the limit for other chats.
pub(super) fn read_usage(
    wait: &mut Wait,
    usage: &crate::accounts_facade::wire::AccountUsage,
    now: i64,
) {
    use crate::accounts_facade::wire::WindowKind;
    if reading_for(wait, now).is_none()
        || usage.error.is_some()
        || !matches!(i64::try_from(usage.as_of_ms), Ok(at) if at > wait.met_at_ms() && at <= now)
    {
        return;
    }
    let kind = match wait.shown.window.as_deref() {
        Some("five_hour") => WindowKind::FiveHour,
        Some("week") => WindowKind::Week,
        _ => return,
    };
    let mut found = false;
    for window in &usage.windows {
        if window.kind != kind {
            continue;
        }
        if window.reset_since_read == Some(true)
            || window
                .resets_at_ms
                .is_some_and(|reset| reset <= usage.as_of_ms)
            || !(0.0..100.0).contains(&window.used_percent)
        {
            return;
        }
        found |= window.model.is_none() && window.group.is_none();
    }
    if found && look_early(wait, now) {
        wait.early_tries += 1;
    }
}

/// Whether the chat looks now, before its time.
fn look_early(wait: &mut Wait, now: i64) -> bool {
    let tried = wait.shown.last_tried_at_ms.filter(|at| *at <= now);
    if wait.shown.state != WaitState::Waiting
        || wait.shown.trying.is_some()
        || tried.is_some_and(|at| now - at < EARLY_EVERY_MS)
    {
        return false;
    }
    let Some(due_at_ms) = wait.shown.due_at_ms.filter(|due| *due > now) else {
        return false;
    };
    let step = wait.shown.step;
    wait.early = Some(Early { due_at_ms, step });
    wait.shown.due_at_ms = Some(now);
    true
}
/// Wait for the time the provider named, for `by`. False, and nothing
/// changed, when there is none ahead.
pub(super) fn wait_for_reset(wait: &mut Wait, by: AskedBy, now: i64) -> bool {
    let Some(at) = wait.shown.resets_at_ms.filter(|at| *at > now) else {
        return false;
    };
    stay(wait);
    wait_until(wait, at, None);
    wait.shown.by = by;
    true
}

/// It has not started where the rule took it, and what is said of its limit is about the
/// account it came from.
fn stay(wait: &mut Wait) {
    if let Some(moved) = wait.moved.take().filter(|moved| !moved.told) {
        wait.picked = Some(moved.from);
    }
}

/// Nothing starts by itself any more: `state` says why.
pub(super) fn end_wait(wait: &mut Wait, state: WaitState) {
    wait.early = None;
    stay(wait);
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

/// The conversation that is to hear now that the chat, its sub-agent, waits for its
/// usage limit.
pub(super) fn to_tell(wait: &Wait, now: i64) -> Option<&str> {
    let shown = &wait.shown;
    if shown.state != WaitState::Waiting || shown.trying.is_some() || !shown.reason.is_limit() {
        return None;
    }
    let long = shown.due_at_ms.is_some_and(|due| due - now > TELL_FROM_MS);
    wait.to_tell.as_deref().filter(|_| long)
}

/// That conversation is `told`, or the news is dropped until the limit is met again.
pub(super) fn heard(wait: &mut Wait, told: bool) {
    let parent = wait.to_tell.take();
    if told {
        wait.told = parent;
    }
}

pub(super) fn is_due(wait: &Wait, now: i64) -> bool {
    look_at(wait, now).is_some_and(|at| at <= now)
}

pub(super) fn is_late(wait: &Wait, now: i64) -> bool {
    let moved = wait.moved.as_ref().map(|moved| moved.due_at_ms);
    let early = wait.early.map(|early| early.due_at_ms);
    moved
        .or(early)
        .or(wait.shown.due_at_ms)
        .is_some_and(|due| now - due > MAX_LATE_MS)
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
