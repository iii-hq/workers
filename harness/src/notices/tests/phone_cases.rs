//! The phone: what goes there, what comes back, and what is tried again.

use super::*;
use iii_sdk::errors::Error;
use serde_json::json;

/// Nobody is there, and the phone was just asked for a question of `a`.
fn asked() -> World {
    let mut w = with_phone(PhoneChoice::All);
    w.waits("a", &["q1"]).at(2 * SECOND);
    assert_eq!(w.phoned(), [(2 * SECOND, Op::Send)]);
    w
}

/// Every further call is refused; the times after the first one, in seconds.
pub(super) fn refuse_until(w: &mut World, until: i64) -> Vec<i64> {
    let first = w.calls()[0].0;
    loop {
        let before = w.calls().len();
        w.phone_says(Answer::Refused);
        while w.calls().len() == before {
            match w.state.next_due() {
                Some(due) if due <= T0 + until => w.at(due - T0),
                _ => {
                    let calls = w.calls();
                    return calls[1..]
                        .iter()
                        .map(|(at, _)| (at - first) / SECOND)
                        .collect();
                }
            };
        }
    }
}

#[test]
fn n19_a_lost_answer_is_never_sent_again() {
    let mut w = asked();
    w.phone_says(Answer::Unknown).at(HOUR);
    assert_eq!(w.phoned().len(), 1);
}

/// "Unknown" must not end in silence while a console is open.
#[test]
fn n19_n36_a_lost_answer_leaves_it_to_the_consoles() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[])
        .waits("a", &["q1"])
        .at(17 * SECOND);
    w.phone_says(Answer::Unknown).at(HOUR);
    assert_eq!(w.rings(), [(17 * SECOND, "desk", Kind::NeedsYou)]);
    assert!(w.last_shown().2, "on every console");
    assert_eq!(w.phoned().len(), 1);
}

/// Something new is a new revision, and that may be sent.
#[test]
fn n19_a_new_question_is_sent_after_a_lost_answer() {
    let mut w = asked();
    w.phone_says(Answer::Unknown).at(MINUTE);
    w.waits("a", &["q1", "q2"]).at(2 * MINUTE);
    let calls = w.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1.id, calls[1].1.id);
    assert!(calls[0].1.revision < calls[1].1.revision);
}

#[test]
fn n37_what_was_refused_is_tried_again_with_growing_pauses() {
    let mut w = asked();
    let pauses = refuse_until(&mut w, HOUR);
    assert_eq!(
        pauses,
        [
            20, 40, 60, 80, 100, 120, 160, 240, 400, 720, 1_320, 1_920, 2_520, 3_120
        ]
    );
    // The same notice each time.
    let calls = w.calls();
    assert!(calls.iter().all(|(_, call)| *call == calls[0].1));
}

#[test]
fn n37_done_is_worth_ten_minutes_and_the_rest_a_day() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    refuse_until(&mut w, HOUR);
    assert!(w.calls().last().unwrap().0 < 10 * MINUTE);

    let mut w = asked();
    refuse_until(&mut w, 30 * HOUR);
    let last = w.calls().last().unwrap().0;
    assert!((23 * HOUR..24 * HOUR).contains(&last), "{last}");
}

/// A repeat carries what waits by then, with the same revision.
#[test]
fn n37_a_repeat_names_what_waits_now() {
    let mut w = with_phone(PhoneChoice::All);
    w.waits("a", &["q1", "q2"]).at(2 * SECOND);
    w.phone_says(Answer::Refused).at(10 * SECOND);
    w.waits("a", &["q2"]).at(30 * SECOND);
    let calls = w.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1.revision, calls[1].1.revision);
    let ids = |call: &phone::Call| -> Vec<String> {
        let items = call.items.as_ref().unwrap();
        items.iter().map(|item| item.id.clone()).collect()
    };
    assert_eq!(ids(calls[0].1), ["q1", "q2"]);
    assert_eq!(ids(calls[1].1), ["q2"]);
}

#[test]
fn n37_what_is_settled_meanwhile_is_not_repeated() {
    let mut w = asked();
    w.phone_says(Answer::Refused).at(10 * SECOND);
    w.waits("a", &[]).at(HOUR);
    assert_eq!(w.phoned(), [(2 * SECOND, Op::Send)]);
}

/// Answered while the call is under way: it goes as soon as it is there.
#[test]
fn n17_settled_while_a_send_is_under_way() {
    for (answer, taken_back) in [
        (Answer::Sent, true),
        (Answer::Unknown, true),
        (Answer::Refused, false),
    ] {
        let mut w = asked();
        w.at(5 * SECOND).waits("a", &[]).at(9 * SECOND);
        assert_eq!(w.phoned().len(), 1, "one call at a time");
        w.phone_says(answer).at(HOUR);
        let calls = w.calls();
        assert_eq!(calls.len(), if taken_back { 2 } else { 1 }, "{answer:?}");
        if taken_back {
            assert_eq!(calls[1].0, 9 * SECOND);
            assert_eq!(calls[1].1.op, Op::TakeBack);
            assert_eq!(calls[1].1.id, calls[0].1.id);
            assert!(calls[1].1.revision > calls[0].1.revision);
            assert_eq!(calls[1].1.items, None);
        }
    }
}

#[test]
fn n17_a_take_back_that_was_refused_is_tried_again() {
    let mut w = asked();
    w.phone_says(Answer::Sent).waits("a", &[]);
    w.phone_says(Answer::Refused).at(30 * SECOND);
    let send = (2 * SECOND, Op::Send);
    let first = (2 * SECOND, Op::TakeBack);
    assert_eq!(w.phoned(), [send, first, (22 * SECOND, Op::TakeBack)]);
    w.phone_says(Answer::Sent).at(HOUR);
    assert_eq!(w.phoned().len(), 3);
    assert!(w.state.phone.is_empty(), "nothing is left of it");
}

/// Another question comes while the first call is under way.
#[test]
fn n16_something_new_while_a_send_is_under_way() {
    let mut w = asked();
    w.at(3 * SECOND).waits("a", &["q1", "q2"]).at(10 * SECOND);
    assert_eq!(w.phoned().len(), 1);
    // The answer is of the first, whatever is wanted by now.
    w.phone_says(Answer::Refused);
    let calls = w.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].0, 10 * SECOND);
    assert!(calls[1].1.revision > calls[0].1.revision);
}

/// An answer heard twice, or of a call long over.
#[test]
fn an_answer_that_comes_twice_counts_once() {
    let mut w = asked();
    let call = w.calls()[0].1.clone();
    w.phone_says(Answer::Sent);
    let told = w.log.len();
    for answer in [Answer::Sent, Answer::Refused, Answer::Unknown] {
        w.hear(Event::Phone {
            id: call.id.clone(),
            call: (call.op, call.revision),
            answer,
        });
    }
    w.at(HOUR);
    assert_eq!(w.log.len(), told);
}

/// The phone's worker is away. The consoles do its part, and it gets what still
/// waits when it is back.
#[test]
fn n37_the_function_is_away_for_a_while() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.rules.there = false;
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[]).waits("a", &["q1"]).at(MINUTE);
    assert_eq!(w.rings(), [(2 * SECOND, "desk", Kind::NeedsYou)]);
    assert!(w.last_shown().2);
    assert!(w.phoned().is_empty());
    w.rules.there = true;
    w.at(10 * MINUTE);
    assert_eq!(w.phoned().len(), 1);
}

/// Somebody saw it on a console before the phone was back.
#[test]
fn n34_noticed_before_the_phone_is_back() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.rules.there = false;
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[]).waits("a", &["q1"]).at(MINUTE);
    w.present("desk", 0, &[]);
    w.rules.there = true;
    w.at(HOUR);
    assert!(w.phoned().is_empty());
}

#[test]
fn n29_in_quiet_hours_only_what_needs_the_person_goes_there() {
    let mut w = with_phone(PhoneChoice::All);
    w.rules.quiet = true;
    w.ended("a", Kind::Done).ended("b", Kind::Failed);
    w.waits("c", &["q"]).at(HOUR);
    let kinds: Vec<Kind> = w.calls().iter().map(|(_, call)| call.kind).collect();
    assert_eq!(kinds.len(), 2);
    assert!(!kinds.contains(&Kind::Done));
}

/// Ids and kinds, whatever the items were.
#[test]
fn n21_the_phone_gets_no_words() {
    let mut w = with_phone(PhoneChoice::All);
    w.waits("a", &["q1"]).at(MINUTE);
    let call = serde_json::to_value(w.calls()[0].1).unwrap();
    assert_eq!(
        call,
        serde_json::json!({
            "op": "send", "id": call["id"], "revision": call["revision"],
            "kind": "needs-you", "session_id": "a",
            "items": [{ "id": "q1", "kind": "question", "raised_at": 123_456_789 }],
        })
    );
}

#[test]
fn a_bundle_says_how_many() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).ended("b", Kind::Done).at(MINUTE);
    assert_eq!(w.calls().len(), 1);
    assert_eq!(w.calls()[0].1.count, Some(2));
    assert_eq!(w.calls()[0].1.items, None);
}

#[test]
fn n37_what_the_phone_function_may_answer() {
    let remote = |code: &str| {
        Err(Error::Remote {
            code: code.into(),
            message: String::new(),
            stacktrace: None,
        })
    };
    for (result, answer) in [
        (Ok(json!({ "result": "sent" })), Answer::Sent),
        (Ok(json!({ "result": "refused" })), Answer::Refused),
        (Ok(json!({ "result": "unknown" })), Answer::Unknown),
        (Ok(json!({ "result": "perhaps" })), Answer::Unknown),
        (Ok(json!({ "ok": true })), Answer::Unknown),
        (Ok(json!("sent")), Answer::Unknown),
        (Ok(Value::Null), Answer::Unknown),
        (remote("function_not_found"), Answer::Refused),
        (remote("NOT_FOUND"), Answer::Unknown),
        (Err(Error::Timeout), Answer::Unknown),
        (Err(Error::NotConnected), Answer::Unknown),
    ] {
        let said = format!("{result:?}");
        assert_eq!(phone::read_answer(result), answer, "{said}");
    }
}

#[test]
fn n29_quiet_hours_are_the_persons_own() {
    // 2026-07-01, 21:30 UTC: 22:30 in Lisbon, 06:30 of the next day in Tokyo.
    let now = 1_782_941_400_000;
    let hours = |from: &str, to: &str, zone: &str| QuietHours {
        from: from.into(),
        to: to.into(),
        time_zone: zone.into(),
    };
    for (hours, quiet) in [
        (hours("22:00", "07:00", "Europe/Lisbon"), true),
        (hours("22:30", "07:00", "Europe/Lisbon"), true),
        (hours("23:00", "07:00", "Europe/Lisbon"), false),
        (hours("22:00", "22:30", "Europe/Lisbon"), false),
        (hours("22:00", "07:00", "Asia/Tokyo"), true),
        (hours("22:00", "06:30", "Asia/Tokyo"), false),
        // What nobody can read holds nothing back.
        (hours("22:00", "07:00", "Atlantis/Main"), false),
        (hours("ten", "07:00", "Asia/Tokyo"), false),
    ] {
        assert_eq!(hours.hold(now), quiet, "{hours:?}");
    }
}

/// Whoever wrote them by hand learns which field is wrong, and what it wants.
#[test]
fn n29_quiet_hours_nobody_can_read_say_why() {
    let night = json!({ "from": "22:00", "to": "07:00", "time_zone": "Europe/Lisbon" });
    assert!(QuietHours::from_stored(&night).is_ok());
    for (field, value, wanted) in [
        ("from", json!("10 pm"), "HH:MM"),
        ("from", json!(22), "HH:MM"),
        ("to", json!("7:00"), "HH:MM"),
        ("to", json!("22:00"), "same time"),
        ("time_zone", json!("here"), "IANA"),
        ("time_zone", json!(null), "IANA"),
    ] {
        let mut odd = night.clone();
        odd[field] = value;
        let problem = QuietHours::from_stored(&odd).unwrap_err();
        assert!(problem.contains(&format!("`{field}`")), "{problem}");
        assert!(problem.contains(wanted), "{problem}");
    }
}

#[test]
fn n29_a_device_sets_the_phone_and_the_quiet_hours() {
    let merge = |stored: Value, patch: Value| {
        let mut chat = stored.as_object().cloned().unwrap_or_default();
        super::super::merge(&mut chat, &patch).map(|()| Value::Object(chat))
    };
    let night = json!({ "from": "22:00", "to": "07:00", "time_zone": "Europe/Lisbon" });
    let stored = json!({ "notices": { "phone_function": "phone::notice" }, "folder_preload": [] });
    let on = merge(
        stored.clone(),
        json!({ "phone": "needs-you", "quiet_hours": night }),
    )
    .unwrap();
    assert_eq!(
        on["notices"],
        json!({ "phone_function": "phone::notice", "phone": "needs-you", "quiet_hours": night })
    );
    // Back to the defaults: the entry is as it was.
    let off = merge(on, json!({ "phone": "off", "quiet_hours": null })).unwrap();
    assert_eq!(off, stored);
    assert_eq!(
        merge(json!({}), json!({ "phone": null })).unwrap(),
        json!({})
    );
    for (patch, field) in [
        (json!("all"), "notices"),
        (json!({ "phone": "sometimes" }), "notices.phone"),
        (
            json!({ "phone_function": "x::y" }),
            "notices.phone_function",
        ),
        (
            json!({ "quiet_hours": { "from": "22:00" } }),
            "notices.quiet_hours",
        ),
        (
            json!({ "quiet_hours": { "from": "24:00", "to": "07:00", "time_zone": "Asia/Tokyo" } }),
            "notices.quiet_hours",
        ),
        (
            json!({ "quiet_hours": { "from": "22:00", "to": "07:00", "time_zone": "here" } }),
            "notices.quiet_hours",
        ),
        (
            json!({ "quiet_hours": { "from": "7:00", "to": "7:00", "time_zone": "Asia/Tokyo" } }),
            "notices.quiet_hours",
        ),
    ] {
        let error = merge(json!({}), patch.clone()).unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("bad_setting"));
        assert!(
            error.to_string().contains(&format!("\"{field}\"")),
            "{patch}: {error}"
        );
    }
}

/// It was given up, and is back while the phone is asked again: it rings when
/// that says no.
#[test]
fn a_console_that_is_back_while_the_phone_is_asked() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(12 * SECOND);
    w.phone_says(Answer::Refused).at(32 * SECOND);
    assert_eq!(w.phoned().len(), 2);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(34 * SECOND);
    let rings = w.rings().len();
    w.phone_says(Answer::Refused).at(35 * SECOND);
    assert_eq!(w.rings().len(), rings + 1);
}

/// What a harness without the phone wrote down.
#[test]
fn a_state_from_before_the_phone_is_readable() {
    let mut w = world();
    w.waits("a", &["q1"]).ended("b", Kind::Done).at(MINUTE);
    let mut stored = serde_json::to_value(&w.state).unwrap();
    assert!(stored["phone"].is_object());
    stored.as_object_mut().unwrap().remove("phone");
    for open in stored["open"].as_array_mut().unwrap() {
        for key in ["phoned", "phone_at", "told_at"] {
            assert!(open.as_object_mut().unwrap().remove(key).is_some(), "{key}");
        }
    }
    let read: State = serde_json::from_value(stored).unwrap();
    assert_eq!(read.notices(), w.state.notices());
}
