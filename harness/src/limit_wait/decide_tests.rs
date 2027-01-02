//! Every rule of [`super::next`], on a clock of its own.
use super::*;
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 60 * MINUTE_MS;

fn at_limit(resets_at_ms: Option<i64>) -> How {
    How::Limit(Limit {
        window: Some("five_hour".into()),
        resets_at_ms,
    })
}

fn ended(how: How) -> Ended {
    Ended {
        session_id: "s".into(),
        turn_id: "t_next".into(),
        harness: None,
        provider: Some("p".into()),
        model: Some("m".into()),
        account: Some("work".into()),
        can_carry_on: true,
        asked_by_send: false,
        by_news: false,
        asked_at: Some(NOW),
        parent: None,
        why: None,
        worked: false,
        known_since: None,
        how,
    }
}

/// A chat that hit its limit an hour ago, the setting on.
fn waiting(resets_at_ms: Option<i64>) -> Wait {
    next(None, &ended(at_limit(resets_at_ms)), true, NOW - HOUR).unwrap()
}

fn tried_by(mut wait: Wait, by: Trier) -> Wait {
    wait.shown.trying = Some(by);
    wait
}

/// The wait, its limit met again `now`.
fn again(wait: &Wait, resets_at_ms: Option<i64>, now: i64) -> Wait {
    next(Some(wait), &ended(at_limit(resets_at_ms)), true, now).unwrap()
}

fn stands(wait: &Wait) -> (WaitState, Option<i64>, Option<u8>) {
    (wait.shown.state, wait.shown.due_at_ms, wait.shown.step)
}

#[test]
fn the_first_hit_waits_for_the_named_time_when_the_setting_is_on() {
    let at = NOW + HOUR;
    let wait = next(None, &ended(at_limit(Some(at))), true, NOW).unwrap();
    assert_eq!(stands(&wait), (WaitState::Waiting, Some(at), None));
    assert_eq!(wait.shown.by, AskedBy::Setting);
    assert_eq!(wait.shown.since_ms, NOW);
    assert_eq!(wait.shown.resets_at_ms, Some(at));
    assert_eq!(wait.shown.turn_id, "t_next");
    assert_eq!(wait.shown.account.as_deref(), Some("work"));
    assert_eq!((wait.refused, wait.shown.trying), (0, None));
}

#[test]
fn the_first_hit_only_says_when_the_limit_is_back_when_the_setting_is_off() {
    let at = NOW + HOUR;
    let wait = next(None, &ended(at_limit(Some(at))), false, NOW).unwrap();
    assert_eq!(stands(&wait), (WaitState::Off, None, None));
    assert_eq!(wait.shown.resets_at_ms, Some(at));
    assert!(wait.shown.can_carry_on);
}

/// It never says it will carry on and then doesn't.
#[test]
fn a_harness_that_cannot_run_the_answer_again_never_waits() {
    let mut turn = ended(at_limit(Some(NOW + HOUR)));
    turn.can_carry_on = false;
    let wait = next(None, &turn, true, NOW).unwrap();
    assert_eq!(stands(&wait), (WaitState::Off, None, None));
    assert!(!wait.shown.can_carry_on);
}

/// A time that is past, or as good as past, counts as none: no circles.
#[test]
fn a_named_time_counts_only_from_two_minutes_ahead() {
    for named in [None, Some(NOW - HOUR), Some(NOW + MIN_AHEAD_MS - 1)] {
        let wait = next(None, &ended(at_limit(named)), true, NOW).unwrap();
        let step = (WaitState::Waiting, Some(NOW + STEPS_MS[0]), Some(0));
        assert_eq!(stands(&wait), step, "{named:?}");
    }
    let past = next(None, &ended(at_limit(Some(NOW - 1))), true, NOW).unwrap();
    assert_eq!(past.shown.resets_at_ms, None, "a past time was wrong");
    let just = Some(NOW + MIN_AHEAD_MS);
    let wait = next(None, &ended(at_limit(just)), true, NOW).unwrap();
    assert_eq!(stands(&wait), (WaitState::Waiting, just, None));
}

#[test]
fn a_refused_try_waits_for_the_newly_named_time() {
    let wait = tried_by(waiting(None), Trier::Harness);
    let at = NOW + 5 * HOUR;
    let wait = again(&wait, Some(at), NOW);
    assert_eq!(stands(&wait), (WaitState::Waiting, Some(at), None));
    assert_eq!(wait.shown.resets_at_ms, Some(at));
    assert_eq!(wait.shown.since_ms, NOW - HOUR, "still the same limit");
    assert_eq!(wait.shown.last_tried_at_ms, Some(NOW));
    assert_eq!((wait.refused, wait.shown.trying), (1, None));
}

/// After the named time: 2, 5 and 15 minutes, then it gives up.
#[test]
fn refused_without_a_time_it_tries_three_times_and_gives_up() {
    let mut wait = waiting(Some(NOW));
    for (step, pause) in STEPS_MS.into_iter().enumerate() {
        wait = again(&tried_by(wait, Trier::Harness), None, NOW);
        let expected = (WaitState::Waiting, Some(NOW + pause), Some(step as u8));
        assert_eq!(stands(&wait), expected);
    }
    wait = again(&tried_by(wait, Trier::Harness), None, NOW);
    assert_eq!(stands(&wait), (WaitState::GaveUp, None, None));
    assert_eq!(wait.shown.last_tried_at_ms, Some(NOW));
}

/// A provider that names a new time every time is not believed for ever.
#[test]
fn it_gives_up_after_twenty_refusals_whatever_times_are_named() {
    let mut wait = waiting(None);
    let at = Some(NOW + HOUR);
    for _ in 1..MAX_REFUSED {
        wait = again(&tried_by(wait, Trier::Harness), at, NOW);
        assert_eq!(wait.shown.state, WaitState::Waiting);
    }
    wait = again(&tried_by(wait, Trier::Harness), at, NOW);
    assert_eq!(wait.shown.state, WaitState::GaveUp);
}

/// Work between two limits is what waiting is for: nothing counts on.
#[test]
fn a_limit_after_real_work_is_a_new_one() {
    let mut wait = tried_by(waiting(None), Trier::Harness);
    wait.refused = MAX_REFUSED;
    wait.shown.step = Some(2);
    wait.shown.by = AskedBy::Person;
    let mut turn = ended(at_limit(None));
    turn.worked = true;
    let anew = next(Some(&wait), &turn, true, NOW).unwrap();
    let first = (WaitState::Waiting, Some(NOW + STEPS_MS[0]), Some(0));
    assert_eq!(stands(&anew), first);
    assert_eq!((anew.refused, anew.shown.since_ms), (0, NOW));
    assert_eq!(anew.shown.by, AskedBy::Setting);
    // What the person asked for was the limit before: this one is up to the
    // setting again.
    let off = next(Some(&wait), &turn, false, NOW).unwrap();
    assert_eq!(off.shown.state, WaitState::Off);
}

// Prevents: "Don't wait" pressed while the chat works, and a start hours later;
// and a "Carry on" of that moment lost.
#[test]
fn what_the_person_says_during_the_work_counts_for_the_limit_it_meets() {
    let mut turn = ended(at_limit(Some(NOW + HOUR)));
    turn.worked = true;
    let mut no = tried_by(waiting(None), Trier::Harness);
    end_wait(&mut no, WaitState::Off);
    no.person_said_no = true;
    let left = next(Some(&no), &turn, true, NOW).unwrap();
    assert_eq!(left.shown.state, WaitState::Off);

    let mut asked = tried_by(waiting(Some(NOW + HOUR)), Trier::Person);
    asked.shown.by = AskedBy::Person;
    asked.asked_meanwhile = true;
    let waits = next(Some(&asked), &turn, false, NOW).unwrap();
    assert_eq!(stands(&waits), (WaitState::Waiting, Some(NOW + HOUR), None));
}

#[test]
fn a_persons_refused_try_uses_up_none_of_the_chats_own() {
    // The time from before still counts.
    let due = Some(NOW + HOUR);
    let wait = again(&tried_by(waiting(due), Trier::Person), None, NOW);
    assert_eq!(stands(&wait), (WaitState::Waiting, due, None));
    // A newly named one goes before it.
    let new = Some(NOW + 3 * HOUR);
    let wait = again(&tried_by(wait, Trier::Person), new, NOW);
    assert_eq!(stands(&wait), (WaitState::Waiting, new, None));
    // On a step whose time has passed meanwhile: the same step again.
    let mut wait = waiting(None);
    wait_step(&mut wait, 1, NOW - HOUR);
    let wait = again(&tried_by(wait, Trier::Person), None, NOW);
    let same = (WaitState::Waiting, Some(NOW + STEPS_MS[1]), Some(1));
    assert_eq!(stands(&wait), same);
    // Whoever tried, the refusals count.
    assert_eq!(wait.refused, 1);
}

#[test]
fn a_persons_refused_try_starts_no_waiting_they_did_not_ask_for() {
    for state in [WaitState::Off, WaitState::GaveUp, WaitState::Late] {
        let mut wait = waiting(None);
        end_wait(&mut wait, state);
        let at = Some(NOW + HOUR);
        let wait = again(&tried_by(wait, Trier::Person), at, NOW);
        assert_eq!(stands(&wait), (WaitState::Off, None, None), "{state:?}");
        assert_eq!(wait.shown.resets_at_ms, at, "but it says when");
    }
    // Also when they said so while the harness was trying.
    let mut wait = tried_by(waiting(None), Trier::Harness);
    end_wait(&mut wait, WaitState::Off);
    assert_eq!(again(&wait, None, NOW).shown.state, WaitState::Off);
}

/// Completed, stopped, or failed for a reason of its own.
#[test]
fn any_other_end_is_the_end_of_the_wait() {
    let over = ended(How::Over);
    for by in [Trier::Harness, Trier::Person] {
        let wait = tried_by(waiting(None), by);
        assert_eq!(next(Some(&wait), &over, true, NOW), None);
    }
    assert_eq!(next(None, &over, true, NOW), None);
}

#[test]
fn a_try_that_never_got_through_is_none() {
    let unreached = ended(How::Unreached);
    let mut wait = tried_by(waiting(None), Trier::Harness);
    wait_step(&mut wait, 1, NOW - STEPS_MS[1]);
    let kept = next(Some(&wait), &unreached, true, NOW).unwrap();
    assert_eq!(stands(&kept), stands(&wait), "no step used");
    assert_eq!((kept.refused, kept.shown.trying), (0, None));
    assert_eq!(kept.shown.turn_id, "t_next");
    assert_eq!(kept.met_at_ms(), NOW - HOUR, "nor the limit met");
    assert_eq!(again(&kept, None, NOW).met_at_ms(), NOW);
    assert_eq!(look_at(&kept, NOW), Some(NOW + LOOK_AGAIN_MS));
    // For a day, then the chat says so instead.
    let day_later = NOW + MAX_LATE_MS + 1;
    let late = next(Some(&wait), &unreached, true, day_later).unwrap();
    assert_eq!(stands(&late), (WaitState::Late, None, None));
    // A person sees their own try fail, and a chat that never waited fails too.
    let person = tried_by(wait.clone(), Trier::Person);
    assert_eq!(next(Some(&person), &unreached, true, NOW), None);
    assert_eq!(next(None, &unreached, true, NOW), None);
    end_wait(&mut wait, WaitState::Off);
    assert_eq!(next(Some(&wait), &unreached, true, NOW), None);
}

// Prevents: a model held back by the time of the one the chat ran on before.
#[test]
fn a_time_is_kept_only_for_the_limit_it_was_said_of() {
    let week = NOW + 72 * HOUR;
    let wait = waiting(Some(week));
    assert_eq!(again(&wait, None, NOW).shown.resets_at_ms, Some(week));
    let changes: [fn(&mut Ended); 4] = [
        |ended| ended.model = Some("other".into()),
        |ended| ended.provider = Some("other".into()),
        |ended| ended.account = Some("other".into()),
        |ended| ended.harness = Some("other".into()),
    ];
    for change in changes {
        let mut ended = ended(at_limit(None));
        change(&mut ended);
        let next = next(Some(&wait), &ended, true, NOW).unwrap();
        assert_eq!(next.shown.resets_at_ms, None, "{ended:?}");
    }
}

/// Three tries as for a limit without a time, then it is a failure like any
/// other: a sign-in that expired is not tried every minute for a day.
#[test]
fn a_failure_nobody_can_place_is_tried_three_times() {
    let unclear = ended(How::Unclear);
    let mut wait = waiting(Some(NOW));
    for (step, pause) in STEPS_MS.into_iter().enumerate() {
        let tried = tried_by(wait, Trier::Harness);
        wait = next(Some(&tried), &unclear, true, NOW).unwrap();
        let expected = (WaitState::Waiting, Some(NOW + pause), Some(step as u8));
        assert_eq!(stands(&wait), expected);
        assert_eq!((wait.refused, wait.shown.trying), (0, None));
        assert_eq!(wait.shown.turn_id, "t_next");
    }
    let tried = tried_by(wait.clone(), Trier::Harness);
    assert_eq!(next(Some(&tried), &unclear, true, NOW), None);
    // A person sees their own try fail.
    let person = tried_by(wait, Trier::Person);
    assert_eq!(next(Some(&person), &unclear, true, NOW), None);
    assert_eq!(next(None, &unclear, true, NOW), None);
}

#[test]
fn a_compaction_neither_starts_nor_changes_a_wait() {
    let compact = ended(How::Compact);
    assert_eq!(next(None, &compact, true, NOW), None);
    let before = waiting(Some(NOW + HOUR));
    let tried = tried_by(before.clone(), Trier::Person);
    let mut after = next(Some(&tried), &compact, true, NOW).unwrap();
    // The chat's last failed turn is another one now: that one is run again.
    assert_eq!(after.shown.turn_id, "t_next");
    after.shown.turn_id = before.shown.turn_id.clone();
    assert_eq!(after, before);
}

#[test]
fn it_looks_when_due_but_not_within_a_minute_of_the_last_try() {
    let due = NOW + HOUR;
    let mut wait = waiting(Some(due));
    assert_eq!(look_at(&wait, NOW), Some(due));
    assert!(!is_due(&wait, due - 1) && is_due(&wait, due));
    wait.shown.last_tried_at_ms = Some(due - 1);
    assert!(!is_due(&wait, due));
    assert!(is_due(&wait, due - 1 + LOOK_AGAIN_MS));
    // A clock that was set back does not hold it for ever.
    wait.shown.last_tried_at_ms = Some(due + 10 * HOUR);
    assert!(is_due(&wait, due));
    assert!(!is_late(&wait, due + MAX_LATE_MS) && is_late(&wait, due + MAX_LATE_MS + 1));
    end_wait(&mut wait, WaitState::Off);
    assert_eq!(look_at(&wait, due), None);
}

/// What a chat waits for is said without what only the harness needs.
#[test]
fn the_stored_record_reads_back_and_the_shown_one_keeps_its_own_counsel() {
    let wait = tried_by(waiting(Some(NOW + HOUR)), Trier::Harness);
    let stored = serde_json::to_value(&wait).unwrap();
    assert_eq!(stored["state"], "waiting");
    assert_eq!(stored["refused"], 0);
    assert_eq!(serde_json::from_value::<Wait>(stored).unwrap(), wait);
    let shown = serde_json::to_value(&wait.shown).unwrap();
    assert_eq!(shown["by"], "setting");
    assert_eq!(shown["trying"], "harness");
    assert_eq!(shown["window"], json!("five_hour"));
    for internal in [
        "refused",
        "person_said_no",
        "asked_meanwhile",
        "picked",
        "to_tell",
        "told",
    ] {
        assert!(shown.get(internal).is_none(), "{internal}");
    }
}

/// `how`, for a message whose send asked to be carried on.
fn sent(how: How) -> Ended {
    Ended {
        asked_by_send: true,
        ..ended(how)
    }
}

// Prevents: a night's worth of failed runs because a provider was away for hours,
// and a chat that tries for ever.
#[test]
fn what_a_send_asked_for_is_tried_for_a_day() {
    let mut wait = next(None, &sent(How::Unclear), false, NOW).unwrap();
    assert_eq!(wait.shown.reason, NotReady::ProviderAway);
    assert_eq!((wait.shown.by, wait.shown.tries), (AskedBy::Send, 0));
    let mut gaps = Vec::new();
    let mut now = NOW;
    let last = loop {
        let due = wait.shown.due_at_ms.unwrap();
        gaps.push((due - now) / MINUTE_MS);
        now = due;
        let tried = tried_by(wait.clone(), Trier::Harness);
        match next(Some(&tried), &sent(How::Unclear), false, now) {
            Some(next) => wait = next,
            None => break now,
        }
        assert_eq!(wait.shown.since_ms, NOW);
        assert_eq!(wait.shown.tries as usize, gaps.len());
    };
    assert_eq!(gaps[..6], [2, 5, 15, 30, 60, 60]);
    assert!(last - NOW <= 24 * HOUR && last - NOW > 23 * HOUR);
    // A limit without a time goes by the same clock, not by a number of tries.
    let mut limited = next(None, &sent(at_limit(None)), false, NOW).unwrap();
    limited.refused = MAX_REFUSED;
    let tried = tried_by(limited, Trier::Harness);
    let limited = next(Some(&tried), &sent(at_limit(None)), false, NOW + HOUR).unwrap();
    assert_eq!(limited.shown.state, WaitState::Waiting);
}

#[test]
fn a_wait_a_send_asked_for_takes_what_comes() {
    let away = next(None, &sent(How::Unreached), false, NOW).unwrap();
    let tried = tried_by(away.clone(), Trier::Harness);
    // The provider is back, and at its limit; then it wants a sign-in.
    let back = NOW + 9 * HOUR;
    let limited = next(Some(&tried), &sent(at_limit(Some(back))), false, NOW + HOUR).unwrap();
    assert_eq!(limited.shown.reason, NotReady::Limit);
    assert_eq!(stands(&limited), (WaitState::Waiting, Some(back), None));
    assert_eq!((limited.shown.since_ms, limited.shown.tries), (NOW, 1));
    let tried = tried_by(limited, Trier::Harness);
    let mut out = next(Some(&tried), &sent(How::SignedOut), false, back).unwrap();
    assert_eq!(out.shown.reason, NotReady::SignedOut);
    assert_eq!((out.shown.resets_at_ms, out.shown.step), (None, Some(0)));
    signed_in(&mut out, back + 1);
    assert_eq!(out.shown.due_at_ms, Some(back + 1));

    // A person's own try changes no time, and its failure ends no wait.
    let person = tried_by(away.clone(), Trier::Person);
    let after = next(Some(&person), &ended(How::Unclear), false, NOW + 1).unwrap();
    assert_eq!(stands(&after), stands(&away));
    assert_eq!(after.shown.tries, 0);
    assert_eq!(next(Some(&person), &ended(How::Over), false, NOW), None);
}

// Prevents: a chat a person sits in front of that starts by itself for more than a
// limit, and one that goes on although it can't.
#[test]
fn only_a_send_can_ask_for_more_than_a_limit() {
    for how in [How::Unreached, How::Unclear, How::SignedOut] {
        assert_eq!(next(None, &ended(how.clone()), true, NOW), None);
        let mut cannot = sent(how);
        cannot.can_carry_on = false;
        assert_eq!(next(None, &cannot, true, NOW), None);
    }
    // What the person said about an earlier message is not about this one.
    let mut no = waiting(Some(NOW + HOUR));
    end_wait(&mut no, WaitState::Off);
    no.person_said_no = true;
    let wait = next(Some(&no), &sent(How::Unclear), false, NOW).unwrap();
    assert_eq!(wait.shown.state, WaitState::Waiting);
    assert!(!wait.person_said_no);
}

// Prevents: a wait that somebody ended going on for another day, because the harness was
// trying just then.
#[test]
fn a_no_during_a_try_holds_when_that_try_fails() {
    for how in [How::Unclear, How::SignedOut, at_limit(Some(NOW + HOUR))] {
        for by in [Trier::Harness, Trier::Person] {
            let wait = next(None, &sent(How::Unclear), false, NOW).unwrap();
            let mut tried = tried_by(wait, by);
            end_wait(&mut tried, WaitState::Off);
            (tried.person_said_no, tried.ended_at_ms) = (true, Some(NOW));
            let after = next(Some(&tried), &sent(how.clone()), true, NOW);
            let off = after.is_none_or(|wait| wait.shown.state == WaitState::Off);
            assert!(off, "{how:?}, {by:?}");

            // What is asked after that counts.
            let mut anew = sent(how.clone());
            anew.asked_at = Some(NOW + 1);
            let after = next(Some(&tried), &anew, true, NOW + 1).unwrap().shown;
            assert_eq!((after.state, after.by), (WaitState::Waiting, AskedBy::Send));
        }
    }
}

// Prevents: a chat that waited three days for its week to begin, and gives up at the first
// hiccup after it.
#[test]
fn the_day_of_tries_begins_behind_the_time_a_provider_named() {
    let back = NOW + 72 * HOUR;
    let wait = next(None, &sent(at_limit(Some(back))), false, NOW).unwrap();
    let tried = tried_by(wait, Trier::Harness);
    let mut wait = next(Some(&tried), &sent(How::Unclear), false, back).unwrap();
    assert_eq!(wait.shown.due_at_ms, Some(back + 2 * MINUTE_MS));
    assert_eq!(wait.shown.since_ms, NOW);
    let last = loop {
        let due = wait.shown.due_at_ms.unwrap();
        let tried = tried_by(wait, Trier::Harness);
        match next(Some(&tried), &sent(How::Unclear), false, due) {
            Some(next) => wait = next,
            None => break due,
        }
    };
    assert!(last - back <= 24 * HOUR && last - back > 23 * HOUR);
}

// Prevents: a prompt that is too long sent again every hour for a day.
#[test]
fn a_failure_nobody_explains_is_final_for_a_send() {
    let unexplained = How::Unexplained;
    assert_eq!(next(None, &sent(unexplained.clone()), true, NOW), None);
    let wait = next(None, &sent(How::Unclear), false, NOW).unwrap();
    let tried = tried_by(wait, Trier::Harness);
    let after = next(Some(&tried), &sent(unexplained.clone()), false, NOW);
    assert_eq!(after, None);
    // A chat that waits for its limit takes it for a try, as ever.
    let limited = tried_by(waiting(None), Trier::Harness);
    assert!(next(Some(&limited), &ended(unexplained), true, NOW).is_some());
}

// Prevents: a chat that waits for hours although another one on the same account gets
// its answers; and one that loses its time, or a try, because it looked in vain.
#[test]
fn a_chat_looks_early_when_there_is_room_and_goes_back_when_not() {
    let reset = NOW + 3 * HOUR;
    let met = waiting(Some(reset));
    let mut wait = met.clone();
    // That turn began before the limit was met here: it says nothing.
    room_again(&mut wait, NOW - HOUR, NOW);
    assert_eq!(wait, met);

    room_again(&mut wait, NOW - 1, NOW);
    assert_eq!(stands(&wait), (WaitState::Waiting, Some(NOW), None));
    assert!(is_due(&wait, NOW) && !is_late(&wait, NOW + MAX_LATE_MS + HOUR));

    let tried = tried_by(wait.clone(), Trier::Harness);
    for how in [
        at_limit(None),
        at_limit(Some(reset)),
        How::Unreached,
        How::Unclear,
        How::Unexplained,
    ] {
        let back = next(Some(&tried), &ended(how), true, NOW + 5).unwrap();
        assert_eq!(stands(&back), (WaitState::Waiting, Some(reset), None));
        assert_eq!((back.refused, back.shown.tries, back.early), (0, 0, None));
    }
    // The provider names another time, and that one counts.
    let later = Some(reset + HOUR);
    let back = again(&tried, later, NOW + 5);
    assert_eq!(stands(&back), (WaitState::Waiting, later, None));
    // A time that moves on each time is no reason to try for ever.
    let mut last = tried.clone();
    last.refused = MAX_REFUSED - 1;
    assert_eq!(again(&last, later, NOW + 5).shown.state, WaitState::GaveUp);
    // It got through.
    assert_eq!(next(Some(&tried), &ended(How::Over), true, NOW + 5), None);

    // Not at each answer another chat gets: a pool can go on refusing this one.
    let mut back = again(&tried, None, NOW + 5);
    room_again(&mut back, NOW + 6, NOW + 10 * MINUTE_MS);
    assert_eq!(back.shown.due_at_ms, Some(reset));
    room_again(&mut back, NOW + 6, NOW + 31 * MINUTE_MS);
    assert_eq!(back.shown.due_at_ms, Some(NOW + 31 * MINUTE_MS));
}

// Prevents: a reset days ahead forgotten, because a message that nobody sat in front of
// looked early, or the person pressed "Try now" just then.
#[test]
fn a_send_that_looked_early_keeps_its_time_too() {
    let reset = NOW + 3 * HOUR;
    let mut sent = ended(at_limit(Some(reset)));
    sent.asked_by_send = true;
    let mut wait = next(None, &sent, false, NOW - HOUR).unwrap();
    room_again(&mut wait, NOW - 1, NOW);
    let mut pressed = wait.clone();
    pressed.shown.by = AskedBy::Person;
    for (wait, by) in [
        (&wait, Trier::Harness),
        (&wait, Trier::Person),
        // Its retry still carries what its send asked for.
        (&pressed, Trier::Harness),
    ] {
        for how in [at_limit(None), How::Unclear, How::Unreached] {
            sent.how = how;
            let tried = tried_by(wait.clone(), by);
            let back = next(Some(&tried), &sent, false, NOW + 5).unwrap();
            assert_eq!(stands(&back), (WaitState::Waiting, Some(reset), None));
            assert_eq!(back.shown.by, wait.shown.by);
        }
    }
}

// Prevents: a chat that nobody asked to wait started because another one got an answer.
#[test]
fn room_starts_no_chat_that_does_not_wait() {
    let limit = ended(at_limit(Some(NOW + HOUR)));
    let mut off = next(None, &limit, false, NOW - HOUR).unwrap();
    room_again(&mut off, NOW - 1, NOW);
    assert_eq!(stands(&off), (WaitState::Off, None, None));
    assert!(off.has_room(), "but a new message may go there");
    // Met again: that is what counts now.
    assert!(!again(&off, None, NOW + 1).has_room());
}

// Prevents: a chat that gives up at its first real try, because news it held back
// counted as refusals, or that misses the room another chat found meanwhile.
#[test]
fn a_turn_that_asked_nobody_is_no_refusal() {
    let reset = NOW + HOUR;
    let mut held = ended(at_limit(Some(reset)));
    held.asked_by_send = true;
    let met = NOW - 2 * HOUR;
    held.known_since = Some(met);
    let mut wait = next(None, &held, false, NOW - HOUR).unwrap();
    for _ in 0..=MAX_REFUSED {
        wait = next(Some(&tried_by(wait, Trier::Person)), &held, false, NOW).unwrap();
    }
    assert_eq!((wait.refused, wait.met_at_ms()), (0, met));
    assert_eq!(stands(&wait), (WaitState::Waiting, Some(reset), None));

    assert_eq!(wait.shown.last_tried_at_ms, Some(met));

    // The time holds to the end, where one a provider names just now may be off.
    let near = NOW + 5;
    held.how = at_limit(Some(near));
    let soon = next(None, &held, false, NOW).unwrap();
    assert_eq!(stands(&soon), (WaitState::Waiting, Some(near), None));

    let mut tried = ended(at_limit(Some(reset + HOUR)));
    tried.asked_by_send = true;
    let wait = tried_by(wait, Trier::Harness);
    let wait = next(Some(&wait), &tried, false, reset).unwrap();
    assert_eq!((wait.refused, wait.met_at_ms()), (1, reset));
    assert_eq!(wait.shown.state, WaitState::Waiting);
}

// Prevents: a rule's switch that loses a wait, takes one along that doesn't wait, or
// charges the new account with what the old one refused.
#[test]
fn the_rule_moves_a_wait_and_an_undone_switch_gives_it_back() {
    let mut wait = waiting(Some(NOW + HOUR));
    wait.picked = Some("main".into());
    wait.refused = 3;
    wait.shown.last_tried_at_ms = Some(NOW - 1);
    let before = wait.clone();
    assert!(can_move(&wait));
    move_to(&mut wait, "work", NOW);
    assert!(is_due(&wait, NOW));
    assert_eq!((wait.picked.as_deref(), wait.refused), (Some("work"), 0));
    // On again before it started: it still comes from the first.
    move_to(&mut wait, "third", NOW + 1);
    assert_eq!(wait.moved.as_ref().unwrap().from, "main");
    assert!(!is_late(&wait, NOW + 1));
    for back in [move_back as fn(&mut Wait), |wait| {
        move_to(wait, "main", NOW + 2)
    }] {
        let mut wait = wait.clone();
        back(&mut wait);
        assert_eq!(stands(&wait), stands(&before));
        assert_eq!((&wait.picked, wait.refused), (&before.picked, 3));
        assert!(wait.moved.is_none());
    }
    // Called off and asked for again, it waits with the old one, and can be moved again.
    let mut again = wait.clone();
    end_wait(&mut again, WaitState::Off);
    assert!(wait_for_reset(&mut again, AskedBy::Person, NOW + 1));
    assert_eq!(again.picked, before.picked);
    assert!(can_move(&again));
    // Its own time has come: it starts as it would have, with nothing to tell.
    let mut over = before.clone();
    move_to(&mut over, "work", NOW + HOUR);
    assert!(is_due(&over, NOW + HOUR));
    assert!(over.moved.is_none());
    assert!(!can_move(&tried_by(before.clone(), Trier::Harness)));
    for state in [WaitState::Off, WaitState::GaveUp, WaitState::Late] {
        let mut ended = before.clone();
        end_wait(&mut ended, state);
        assert!(!can_move(&ended));
    }
}

/// `how`, for a turn of a sub-agent of `above`.
fn of_child(how: How) -> Ended {
    Ended {
        parent: Some("above".into()),
        ..ended(how)
    }
}

// Prevents: a parent started for a limit that is as good as over, or one left waiting for
// hours without a word.
#[test]
fn a_parent_hears_of_a_wait_of_more_than_five_minutes() {
    let hit = |ahead: i64| next(None, &of_child(at_limit(Some(NOW + ahead))), true, NOW).unwrap();
    assert_eq!(to_tell(&hit(TELL_FROM_MS), NOW), None);
    let long = hit(TELL_FROM_MS + 1);
    assert_eq!(to_tell(&long, NOW), Some("above"));
    assert_eq!(to_tell(&long, NOW + 1), None, "by now it is nearly over");
    let tried = tried_by(long, Trier::Person);
    assert_eq!(to_tell(&tried, NOW), None, "it runs");

    // Without a time: not for the tries after 2 and 5 minutes, but for the one after 15.
    let mut wait = next(None, &of_child(at_limit(None)), true, NOW).unwrap();
    for told in [None, None, Some("above")] {
        assert_eq!(to_tell(&wait, NOW), told, "{:?}", wait.shown.step);
        let tried = tried_by(wait, Trier::Harness);
        wait = next(Some(&tried), &of_child(at_limit(None)), true, NOW).unwrap();
    }
    assert_eq!(wait.shown.state, WaitState::GaveUp);
    assert_eq!(to_tell(&wait, NOW), None);

    // One that does not wait has failed, and its report says that. Nor has a chat
    // that nobody started as a sub-agent anyone to tell.
    let far = at_limit(Some(NOW + HOUR));
    let off = next(None, &of_child(far.clone()), false, NOW).unwrap();
    assert_eq!(to_tell(&off, NOW), None);
    let own = next(None, &ended(far), true, NOW).unwrap();
    assert_eq!(to_tell(&own, NOW), None);
}

// Prevents: a parent told again at each refused try, or not of the next limit.
#[test]
fn a_parent_hears_once_for_each_limit() {
    let far = |hours: i64| of_child(at_limit(Some(NOW + hours * HOUR)));
    let mut wait = next(None, &far(1), true, NOW).unwrap();
    heard(&mut wait, true);
    assert_eq!(to_tell(&wait, NOW), None);
    let tried = tried_by(wait, Trier::Harness);
    let later = next(Some(&tried), &far(9), true, NOW).unwrap();
    assert_eq!(later.shown.due_at_ms, Some(NOW + 9 * HOUR));
    assert_eq!(to_tell(&later, NOW), None, "the same limit, for longer");
    // A new message in the chat is no new limit either.
    let mut news = far(9);
    news.asked_by_send = true;
    let sent = next(Some(&later), &news, true, NOW).unwrap();
    assert_eq!(sent.shown.by, AskedBy::Send);
    assert_eq!(to_tell(&sent, NOW), None);

    let mut worked = far(9);
    worked.worked = true;
    let anew = next(Some(&later), &worked, true, NOW).unwrap();
    assert_eq!(to_tell(&anew, NOW), Some("above"), "after real work");
    let mut other = far(9);
    other.model = Some("another".into());
    let other = next(Some(&later), &other, true, NOW).unwrap();
    assert_eq!(to_tell(&other, NOW), Some("above"), "another limit");

    // Dropped, it is looked at again once the limit is met again.
    let mut dropped = next(None, &far(1), true, NOW).unwrap();
    heard(&mut dropped, false);
    assert_eq!(to_tell(&dropped, NOW), None);
    let tried = tried_by(dropped, Trier::Harness);
    let again = next(Some(&tried), &far(9), true, NOW).unwrap();
    assert_eq!(to_tell(&again, NOW), Some("above"));
}

// Prevents: a chat that waits for years, because a provider named a time in seconds as
// milliseconds, or none that makes sense.
#[test]
fn a_time_more_than_a_month_ahead_is_none() {
    let day = 24 * HOUR;
    for (ahead, holds) in [(31 * day, true), (32 * day, true), (33 * day, false)] {
        let at = Some(NOW + ahead);
        let wait = next(None, &ended(at_limit(at)), true, NOW).unwrap();
        let steps = (WaitState::Waiting, Some(NOW + STEPS_MS[0]), Some(0));
        let expected = match holds {
            true => (WaitState::Waiting, at, None),
            false => steps,
        };
        assert_eq!(stands(&wait), expected, "{ahead}");
        assert_eq!(wait.shown.resets_at_ms, at.filter(|_| holds));

        let mut held = ended(at_limit(at));
        held.known_since = Some(NOW - HOUR);
        let wait = next(None, &held, true, NOW).unwrap();
        assert_eq!(wait.shown.due_at_ms == at, holds, "known: {ahead}");
    }
}

/// The turn that news started: it is carried on, though no send asked for it.
fn by_news(how: How) -> Ended {
    Ended {
        asked_by_send: true,
        by_news: true,
        ..ended(how)
    }
}

// Prevents: a wait that the setting or a person started, and that outlasts the setting
// or another account, because news came in between.
#[test]
fn news_changes_nothing_of_why_a_chat_waits() {
    let (at, later) = (Some(NOW + HOUR), Some(NOW + 2 * HOUR));
    for by in [AskedBy::Setting, AskedBy::Person] {
        let mut wait = waiting(at);
        wait.shown.by = by;
        let trying = tried_by(wait.clone(), Trier::Person);
        for carry_on in [true, false] {
            let next = |how| next(Some(&trying), &by_news(how), carry_on, NOW).unwrap();
            let met = next(at_limit(later));
            assert_eq!((met.shown.by, met.shown.state), (by, WaitState::Waiting));
            assert_eq!(met.shown.due_at_ms, later);
            for how in [How::Unreached, How::Unclear, How::Unexplained] {
                let after = next(how);
                assert_eq!((after.shown.by, stands(&after)), (by, stands(&wait)));
                assert_eq!((after.shown.trying, after.refused), (None, wait.refused));
            }
        }
    }
    // One that nobody waits in, and one whose send asked.
    let idle = next(None, &by_news(at_limit(at)), false, NOW).unwrap();
    assert_eq!(stands(&idle), (WaitState::Waiting, at, None));
    assert_eq!(idle.shown.by, AskedBy::Send);
    let after = next(Some(&idle), &by_news(at_limit(later)), false, NOW).unwrap();
    assert_eq!(
        (after.shown.by, after.shown.due_at_ms),
        (AskedBy::Send, later)
    );
}

// Prevents: news that turns a wait by the setting into one by a send, or loses it, when a
// look before the time meets a missing sign-in.
#[test]
fn news_that_looked_early_and_found_no_sign_in_goes_back_to_its_time() {
    let reset = NOW + HOUR;
    for (by, ahead) in [
        (Trier::Harness, true),
        (Trier::Person, true),
        (Trier::Harness, false),
        (Trier::Person, false),
    ] {
        let mut wait = waiting(Some(reset));
        room_again(&mut wait, NOW, NOW);
        assert!(wait.early.is_some(), "it looks before its time");
        let now = if ahead { NOW } else { reset + 1 };
        let after = next(
            Some(&tried_by(wait, by)),
            &by_news(How::SignedOut),
            true,
            now,
        );
        let after = after.unwrap().shown;
        let expected = match (by, ahead) {
            (_, true) => (AskedBy::Setting, NotReady::Limit, Some(reset)),
            // The limit is over, and the news waits for the sign-in.
            (Trier::Harness, false) => (AskedBy::Send, NotReady::SignedOut, after.due_at_ms),
            (Trier::Person, false) => (AskedBy::Setting, NotReady::Limit, after.due_at_ms),
        };
        assert_eq!(
            (after.by, after.reason, after.due_at_ms),
            expected,
            "{by:?}"
        );
        assert_eq!(after.state, WaitState::Waiting);
    }
}

// Prevents: a chat that gives up at its first new limit, because the news it worked on for
// hours met the one before it nineteen times.
#[test]
fn a_limit_after_real_work_on_news_is_a_new_one() {
    for carry_on in [true, false] {
        let mut wait = tried_by(waiting(Some(NOW)), Trier::Harness);
        wait.refused = MAX_REFUSED - 1;
        let mut worked = by_news(at_limit(Some(NOW + HOUR)));
        worked.worked = true;
        let after = next(Some(&wait), &worked, carry_on, NOW).unwrap();
        let state = match carry_on {
            true => WaitState::Waiting,
            false => WaitState::Off,
        };
        assert_eq!((after.shown.state, after.refused), (state, 0));
        assert_eq!(after.shown.by, AskedBy::Setting);
    }
}

// Prevents: a limit that is forgotten, or one that costs reads for ever.
#[test]
fn a_limit_matters_to_others_while_it_may_hold() {
    let mut wait = waiting(None);
    assert_eq!(wait.matters_until(), i64::MAX, "it waits");
    end_wait(&mut wait, WaitState::GaveUp);
    assert_eq!(wait.matters_until(), wait.met_at_ms() + MAX_AHEAD_MS);
    wait.room_at_ms = Some(wait.met_at_ms() + 1);
    assert_eq!(wait.matters_until(), 0, "somebody got an answer");

    let mut timed = waiting(Some(NOW + HOUR));
    end_wait(&mut timed, WaitState::Off);
    assert_eq!(timed.matters_until(), NOW + HOUR);

    // A read that began before a write knows less than that write.
    let waits = crate::limit_wait::LimitWaits::default();
    let over = [wait];
    let before = waits.writes();
    waits.note("s", Some(&waiting(None)));
    waits.note_read(&over, before);
    assert!(waits.any());
    waits.note_read(&over, waits.writes());
    assert!(!waits.any() && waits.has("s"));

    // Nor does it bring back what was deleted meanwhile.
    let old = [waiting(None)];
    let before = waits.writes();
    waits.note("s", None);
    waits.note_read(&old, before);
    assert!(!waits.any() && !waits.has("s"));
    waits.note("s", Some(&old[0]));
    waits.note_read(&[], waits.writes());
    assert!(
        !waits.any() && !waits.has("s"),
        "another harness deleted it"
    );
    // A write without an answer may still land.
    waits.note_unsure("s");
    waits.note_read(&[], waits.writes());
    assert!(waits.any() && waits.has("s"));
}

// Prevents: a schedule's word that gets lost, because its message joined the chat's own
// try before the time.
#[test]
fn a_send_that_joins_a_look_before_the_time_counts() {
    for (asked_at, by) in [(NOW - 1, AskedBy::Setting), (NOW + 1, AskedBy::Send)] {
        let mut wait = waiting(Some(NOW + HOUR));
        room_again(&mut wait, NOW, NOW);
        let mut wait = tried_by(wait, Trier::Harness);
        wait.shown.last_tried_at_ms = Some(NOW);
        let mut joined = sent(at_limit(Some(NOW + HOUR)));
        joined.asked_at = Some(asked_at);
        let after = next(Some(&wait), &joined, true, NOW + 2).unwrap().shown;
        assert_eq!((after.state, after.by), (WaitState::Waiting, by));
        assert_eq!(after.due_at_ms, Some(NOW + HOUR));
    }
}

#[test]
fn only_a_new_reading_with_room_in_the_right_window_counts() {
    let reset = NOW + 4 * HOUR;
    let met = waiting(Some(reset));
    for (at, used, week, early) in [
        (NOW, 100, 0, false),
        (NOW - HOUR - 1, 0, 0, false),
        (NOW - HOUR, 0, 0, false),
        (NOW + 1, 0, 0, false),
        (NOW, 20, 30, true),
    ] {
        let usage = serde_json::from_value(json!({"as_of_ms": at, "windows": [
            {"kind":"five_hour", "used_percent":used, "resets_at_ms":reset},
            {"kind":"week", "used_percent":week, "resets_at_ms":reset}
        ]}))
        .unwrap();
        let mut wait = met.clone();
        read_usage(&mut wait, &usage, NOW);
        assert_eq!(is_due(&wait, NOW), early);
        assert!(!wait.has_room());
        if !early {
            assert_eq!(wait, met);
        }
    }
}

#[test]
fn a_reading_cannot_undo_dont_wait_or_move_a_provider_wait() {
    let mut wait = waiting(Some(NOW + HOUR));
    let usage = serde_json::from_value(json!({"as_of_ms":NOW,
        "windows":[{"kind":"five_hour","used_percent":0}]}))
    .unwrap();
    for reason in [NotReady::ProviderAway, NotReady::SignedOut] {
        wait.shown.reason = reason;
        assert_eq!(reading_for(&wait, NOW), None);
    }
    wait.shown.reason = NotReady::Limit;
    end_wait(&mut wait, WaitState::Off);
    wait.person_said_no = true;
    let off = wait.clone();
    read_usage(&mut wait, &usage, NOW);
    assert_eq!(wait, off);
}
