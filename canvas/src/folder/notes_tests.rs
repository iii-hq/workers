use super::super::testing::*;
use super::*;

fn note(board: &str, words: &str) -> Note {
    Note {
        board: Some(board.into()),
        x: Some(0.5),
        y: Some(0.25),
        words: words.into(),
        ..Note::default()
    }
}

#[test]
fn a_note_waits_can_be_changed_and_is_sent_once() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let first = box_
        .with(|canvas| canvas.add_note(note("cart", " Bigger \n")))
        .unwrap();
    assert_eq!(first.words, "Bigger");
    let second = box_
        .with(|canvas| canvas.add_note(note("cart", "No")))
        .unwrap();
    let at = Some((Some(1.0), Some(0.0)));
    let moved = box_
        .with(|canvas| canvas.edit_note(&first.id, Some("Much bigger".into()), at))
        .unwrap();
    assert_eq!((moved.words.as_str(), moved.x), ("Much bigger", Some(1.0)));
    box_.with(|canvas| canvas.remove_note(&second.id)).unwrap();
    box_.heard();
    assert_eq!(
        box_.with(|canvas| canvas.send_notes(None, None)).unwrap(),
        (2, 1)
    );
    assert!(box_.heard().contains(&Event::Notes {
        canvas_id: box_.id.clone(),
        title: "Checkout in one page".into(),
        round: 2,
        count: 1,
    }));
    let late = box_.with(|canvas| canvas.edit_note(&first.id, None, None));
    assert!(late.unwrap_err().message.contains("sent already"));
    let nothing = box_.with(|canvas| canvas.send_notes(None, None));
    assert_eq!(nothing.unwrap_err().code, codes::BAD_REQUEST);
    // It can be told again while nobody read it.
    assert_eq!(
        box_.with(|canvas| canvas.send_notes(Some(2), None))
            .unwrap(),
        (2, 1)
    );
    box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert!(
        box_.with(|canvas| canvas.send_notes(Some(2), None))
            .is_err()
    );
    assert_eq!(box_.round(2).notes, [moved]);
}

#[test]
fn what_isnt_a_note_is_refused() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    let place = |x, y| Note {
        x,
        y,
        ..note("cart", "x")
    };
    for (note, code) in [
        (note("nowhere", "x"), codes::NOT_FOUND),
        (note("cart", " \n\u{0} "), codes::BAD_REQUEST),
        (note("cart", &"x".repeat(MOST_WORDS + 1)), codes::TOO_BIG),
        (place(Some(1.5), Some(0.0)), codes::BAD_REQUEST),
        (place(Some(f64::NAN), Some(0.0)), codes::BAD_REQUEST),
        (place(Some(0.5), None), codes::BAD_REQUEST),
        (
            Note {
                board: None,
                ..note("cart", "x")
            },
            codes::BAD_REQUEST,
        ),
        (
            Note {
                reply_to: Some("nobody".into()),
                ..note("cart", "x")
            },
            codes::NOT_FOUND,
        ),
    ] {
        let words = note.words.len();
        let refused = box_.with(|canvas| canvas.add_note(note)).unwrap_err();
        assert_eq!(refused.code, code, "{words} {refused}");
    }
    let whole = Note {
        board: None,
        x: None,
        y: None,
        ..note("", "Calmer")
    };
    assert!(
        box_.with(|canvas| canvas.add_note(whole)).is_ok(),
        "about all of it"
    );
}

#[test]
fn a_question_is_answered_by_another_note() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let first = box_
        .with(|canvas| canvas.add_note(note("cart", "Add a tip")))
        .unwrap();
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    let early = box_.with(|canvas| canvas.answer(&first.id, Some("Done"), None));
    assert_eq!(early.unwrap_err().code, codes::NOTES_WAIT);
    box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    let reply = Note {
        words: "10 %".into(),
        reply_to: Some(first.id.clone()),
        ..Note::default()
    };
    assert!(
        box_.with(|canvas| canvas.add_note(reply.clone())).is_err(),
        "nothing was asked"
    );
    let (n, asked) = box_
        .with(|canvas| canvas.answer(&first.id, None, Some("How much?")))
        .unwrap();
    assert_eq!((n, asked.question.unwrap().text.as_str()), (2, "How much?"));
    let reply = box_.with(|canvas| canvas.add_note(reply)).unwrap();
    assert_eq!((reply.board.as_deref(), reply.x), (Some("cart"), Some(0.5)));
    box_.with(|canvas| canvas.answer(&first.id, Some("Added"), None))
        .unwrap();
    assert_eq!(box_.round(2).notes[0].question, None);
    // Both: what is done, and what it still asks.
    box_.with(|canvas| canvas.answer(&first.id, Some("Added"), Some("In reais?")))
        .unwrap();
    let both = box_.round(2).notes[0].clone();
    assert!(both.answer.is_some() && both.question.is_some());
    assert!(
        box_.with(|canvas| canvas.answer(&first.id, None, None))
            .is_err()
    );
}

#[test]
fn notes_sent_while_it_draws_wait_for_its_turn_to_end() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let send = |words: &str| {
        box_.with(|canvas| canvas.add_note(note("cart", words)))
            .unwrap();
        box_.with(|canvas| canvas.send_notes(None, None)).unwrap()
    };
    send("Bigger");
    let first = box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert_eq!(first.status, Status::Drawing);
    box_.heard();
    assert_eq!(send("Bolder"), (3, 1));
    let told = |event: &Event| {
        matches!(
            event,
            Event::Notes {
                round: 3,
                count: 1,
                ..
            }
        )
    };
    assert!(!box_.heard().iter().any(told), "it isn't interrupted");
    let next = box_
        .with(|canvas| canvas.read_notes(None, None))
        .unwrap_err();
    assert_eq!(next.code, codes::ROUND_OPEN, "first the one it has");
    let same = box_
        .with(|canvas| canvas.read_notes(Some(2), None))
        .unwrap();
    assert_eq!(same.notes, first.notes);
    box_.heard();
    let id = first.notes[0].id.clone();
    box_.with(|canvas| canvas.answer(&id, Some("Done"), None))
        .unwrap();
    box_.with(|canvas| canvas.finish(None, None)).unwrap();
    assert!(
        !box_.heard().iter().any(told),
        "it was answered that they wait"
    );
    // Its turn ended, and it hadn't read them.
    assert!(box_.with(|canvas| canvas.tell_held(3)).unwrap());
    assert_eq!(box_.heard().iter().filter(|event| told(event)).count(), 1);
    assert!(!box_.with(|canvas| canvas.tell_held(3)).unwrap(), "once");
    assert_eq!(
        box_.with(|canvas| canvas.read_notes(None, None)).unwrap().n,
        3
    );
    let again = box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert_eq!(again.n, 3, "read once more, it is the same");
}

fn events(box_: &Box_) -> usize {
    let heard = box_.heard();
    let notes = heard
        .iter()
        .filter(|event| matches!(event, Event::Notes { .. }));
    notes.count()
}

#[test]
fn more_notes_for_an_agent_on_its_way_are_no_other_turn() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let agent = super::super::model::Agent {
        session_id: "s-1".into(),
        ..Default::default()
    };
    box_.with(|canvas| Ok(canvas.tie(agent))).unwrap();
    let send = || {
        box_.with(|canvas| canvas.add_note(note("cart", "Bigger")))
            .unwrap();
        box_.with(|canvas| canvas.send_notes(None, None)).unwrap()
    };
    box_.heard();
    send();
    send();
    assert_eq!(events(&box_), 1);
    let hear = |agent: Talk| {
        let heard = super::super::watched::Heard {
            agent,
            drawer: agent,
            ..Default::default()
        };
        box_.store.hear(&box_.id, heard);
    };
    box_.store.pass(60_000);
    hear(Talk::Busy);
    send();
    assert_eq!(events(&box_), 0, "it is in the turn it was told in");
    hear(Talk::Idle);
    assert_eq!(send(), (2, 4));
    assert_eq!(events(&box_), 1, "it read nothing");
}

#[test]
fn a_reminder_is_one_message_however_often_it_is_sent() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let agent = super::super::model::Agent {
        session_id: "s-1".into(),
        ..Default::default()
    };
    box_.with(|canvas| Ok(canvas.tie(agent))).unwrap();
    let reminder = || box_.with(|canvas| Ok(canvas.reminder(2))).unwrap();
    box_.with(|canvas| canvas.add_note(note("cart", "Bigger")))
        .unwrap();
    assert_eq!(reminder(), None);
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    let first = reminder().unwrap();
    assert_eq!(first, reminder().unwrap());
    assert_eq!(first.key, format!("canvas-{}-2", box_.id));
    assert!(
        first
            .text
            .starts_with(&format!("1 note waits for you on the canvas {}.", box_.id))
    );
    box_.with(|canvas| canvas.reminded(2)).unwrap();
    assert_eq!(reminder(), None);
    // The person sends them once more.
    box_.with(|canvas| canvas.send_notes(Some(2), None))
        .unwrap();
    assert_eq!(reminder().unwrap().key, format!("canvas-{}-2-2", box_.id));
    box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert_eq!(reminder(), None);
}

/// An agent that goes on drawing takes the round whose notes it didn't
/// read. They are still to be read.
#[test]
fn notes_nobody_read_stay_unread_while_somebody_draws() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    box_.with(|canvas| canvas.add_note(note("cart", "Bigger")))
        .unwrap();
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    box_.draw("cart", "<p>2");
    assert_eq!(box_.round(2).status, Status::Drawing);
    let unread = || {
        box_.store.open_ones()[0]
            .unread
            .clone()
            .map(|unread| unread.round)
    };
    assert_eq!(unread(), Some(2));
    let read = box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert_eq!((read.n, read.notes.len()), (2, 1));
    assert_eq!(unread(), None);
}

/// What is drawn in a conversation has no end that anybody says.
#[test]
fn notes_dont_wait_for_an_end_nobody_says() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    let send = || {
        box_.with(|canvas| canvas.add_note(note("cart", "Bigger")))
            .unwrap();
        box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    };
    let told = || events(&box_);
    send();
    assert_eq!(told(), 0, "it may be drawing");
    box_.store.pass(59_000);
    box_.store.settle_all().unwrap();
    assert_eq!(told(), 0);
    box_.store.pass(2_000);
    box_.store.settle_all().unwrap();
    assert_eq!(told(), 1);
    box_.store.settle_all().unwrap();
    assert_eq!(told(), 0, "once");
}
