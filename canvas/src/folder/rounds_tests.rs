use super::super::model::{ChangeKind, Kind};
use super::super::testing::*;
use super::super::watched::{Heard, Trouble};
use super::*;

fn trouble(box_: &Box_, n: u32) -> Option<Trouble> {
    box_.with(|canvas| {
        let watch = canvas.watch();
        Ok(canvas.round(n)?.trouble(watch))
    })
    .unwrap()
}

fn note(box_: &Box_, board: &str, words: &str) -> String {
    let note = Note {
        board: Some(board.into()),
        words: words.into(),
        ..Note::default()
    };
    box_.with(|canvas| canvas.add_note(note)).unwrap().id
}

#[test]
fn drawing_opens_a_round_that_ends_by_itself() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.store.pass(9 * MINUTE);
    box_.draw("cart", "<p>2");
    box_.store.pass(9 * MINUTE);
    box_.draw("pay", "<p>1");
    let wrote = box_.store.now();
    box_.store.pass(10 * MINUTE);
    let round = box_.round(1);
    assert_eq!(
        (round.status, round.title().as_str()),
        (Status::Done, "First drawing")
    );
    assert_eq!(round.changed.len(), 2);
    assert!(
        round.done_at.unwrap() - wrote < MINUTE,
        "it ended with the last write"
    );
    box_.draw("cart", "<p>3");
    assert_eq!(box_.round(2).title(), "In the conversation");
}

#[test]
fn finish_says_what_changed() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.draw("old", "<p>1");
    box_.finish();
    box_.with(|canvas| canvas.start_round("A tip step", None, None))
        .unwrap();
    box_.draw("cart", "<p>2");
    box_.draw("cart", "<p>1");
    box_.draw("tip", "<p>1");
    box_.with(|canvas| canvas.remove_boards(&["old".into()]))
        .unwrap();
    let changed = box_.finish();
    let told: Vec<_> = changed.iter().map(|c| (c.board.as_str(), c.what)).collect();
    // The cart was drawn again and is as it was.
    assert_eq!(told, [("tip", ChangeKind::New), ("old", ChangeKind::Gone)]);
    let round = box_.round(2);
    assert_eq!(round.title(), "A tip step");
    assert_eq!(round.before.unwrap().boards.len(), 2);
}

#[test]
fn a_round_that_was_announced_waits_to_be_ended() {
    let box_ = canvas();
    box_.with(|canvas| canvas.start_round("A tip step", None, None))
        .unwrap();
    let again = box_.with(|canvas| canvas.start_round("Another", None, None));
    assert_eq!(again.unwrap_err().code, codes::ROUND_OPEN);
    assert_eq!(trouble(&box_, 1), None);
    box_.store.pass(60 * MINUTE);
    assert_eq!(box_.round(1).status, Status::Drawing);
    assert_eq!(trouble(&box_, 1), Some(Trouble::Stopped));
    let finish = || box_.with(|canvas| canvas.finish(None, None)).unwrap();
    assert!(matches!(finish(), Finish::Closed(_)));
    assert!(matches!(finish(), Finish::Already(round) if round.n == 1));
}

#[test]
fn notes_wait_for_who_draws_and_not_for_long() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    note(&box_, "cart", "Bigger");
    let sent = box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    assert_eq!(sent, (2, 1));
    assert_eq!(box_.round(1).status, Status::Drawing, "it was just writing");
    let start = box_.with(|canvas| canvas.start_round("More", None, None));
    assert_eq!(start.unwrap_err().code, codes::NOTES_WAIT);
    // More notes before anybody read the first join them.
    note(&box_, "cart", "Bolder");
    assert_eq!(
        box_.with(|canvas| canvas.send_notes(None, None)).unwrap(),
        (2, 2)
    );
    box_.store.pass(MINUTE);
    assert_eq!(box_.round(1).status, Status::Done);
    // Whoever draws now draws for the notes.
    box_.draw("cart", "<p>2");
    let round = box_.round(2);
    assert_eq!((round.status, round.drawn.len()), (Status::Drawing, 1));
    assert_eq!(trouble(&box_, 2), None);
}

#[test]
fn the_end_of_a_turn_ends_what_was_drawn_in_it() {
    let box_ = canvas();
    box_.with(|canvas| canvas.may_draw(Some("s-1"))).unwrap();
    let draw = |page: &str| {
        let draw = crate::folder::boards::Draw {
            id: "cart".into(),
            bytes: page.into(),
            ..Default::default()
        };
        box_.with(|canvas| {
            canvas.may_draw(Some("s-1"))?;
            canvas.draw(draw)
        })
        .unwrap();
    };
    draw("<p>1");
    let hear = |drawer: Talk| {
        let heard = Heard {
            drawer,
            ..Heard::default()
        };
        box_.store.hear(&box_.id, heard);
    };
    let open = &box_.store.open_ones()[0];
    assert_eq!(
        open.stranger.as_deref(),
        Some("s-1"),
        "nobody has the canvas"
    );
    let drawing = open.drawing.as_ref().unwrap();
    assert_eq!(
        (drawing.announced, drawing.session.as_deref()),
        (false, Some("s-1"))
    );
    // While its turn goes on, no silence ends it.
    for _ in 0..30 {
        box_.store.pass(MINUTE);
        hear(Talk::Busy);
        assert_eq!(box_.round(1).status, Status::Drawing);
    }
    draw("<p>2");
    let end = || box_.with(|canvas| canvas.end_unannounced(1)).unwrap();
    assert!(!end(), "it wrote this very moment");
    box_.store.pass(BREATH);
    assert!(end());
    assert_eq!(box_.round(1).status, Status::Done);
    box_.store.judged(&box_.id);
    assert!(box_.store.open_ones().is_empty());
    // One that was announced waits for whoever announced it.
    box_.with(|canvas| canvas.start_round("A tip step", None, None))
        .unwrap();
    box_.store.pass(MINUTE);
    assert!(!box_.with(|canvas| canvas.end_unannounced(2)).unwrap());
}

#[test]
fn a_note_without_an_answer_holds_the_end_once() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let (first, second) = (note(&box_, "cart", "Bigger"), note(&box_, "cart", "Why?"));
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    box_.with(|canvas| canvas.answer(&first, Some("Done"), None))
        .unwrap();
    let end = || box_.with(|canvas| canvas.finish(None, None)).unwrap();
    let Finish::Unanswered(2, open) = end() else {
        panic!("it closed");
    };
    assert_eq!(open[0].id, second);
    assert!(matches!(end(), Finish::Closed(_)));
    assert_eq!(box_.round(2).unanswered().len(), 1);
}

#[test]
fn the_person_sees_how_far_it_is() {
    let steps = |round: &Round| -> Vec<StepState> {
        round.steps().into_iter().map(|(_, state)| state).collect()
    };
    use StepState::*;
    let box_ = canvas();
    box_.with(|canvas| canvas.plan(vec![outline("a"), outline("b"), outline("c")]))
        .unwrap();
    assert_eq!(steps(&box_.round(1)), [Drawing, Waiting, Waiting]);
    box_.draw("b", "<p>1");
    assert_eq!(steps(&box_.round(1)), [Drawing, Done, Waiting]);
    box_.draw("a", "<p>1");
    assert_eq!(steps(&box_.round(1)), [Done, Done, Drawing]);
    // Named again, another order; what isn't named stays, and none is lost.
    box_.with(|canvas| canvas.plan(vec![outline("d"), outline("b")]))
        .unwrap();
    let ids =
        |round: &Round| -> Vec<String> { round.steps().into_iter().map(|(id, _)| id).collect() };
    assert_eq!(ids(&box_.round(1)), ["a", "d", "b", "c"]);
    assert_eq!(steps(&box_.round(1)), [Done, Drawing, Done, Waiting]);
    // One nobody said would come, and an outline that is taken off.
    box_.draw("e", "<p>1");
    box_.with(|canvas| canvas.remove_boards(&["d".into()]))
        .unwrap();
    assert_eq!(ids(&box_.round(1)), ["a", "b", "c", "e"]);
    assert_eq!(steps(&box_.round(1)), [Done, Done, Drawing, Done]);
    box_.finish();
    assert_eq!(
        ids(&box_.round(1)),
        ["a", "b", "e"],
        "nothing waits in one that is over"
    );
    let first = note(&box_, "b", "Bigger");
    note(&box_, "a", "Smaller");
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    assert_eq!(steps(&box_.round(2)), [Waiting, Waiting]);
    box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
    assert_eq!(steps(&box_.round(2)), [Drawing, Waiting]);
    box_.with(|canvas| canvas.answer(&first, Some("Done"), None))
        .unwrap();
    assert_eq!(steps(&box_.round(2)), [Done, Drawing]);
    // Drawn for the same notes.
    box_.draw("c", "<p>1");
    assert_eq!(steps(&box_.round(2)), [Done, Drawing, Done]);
}

#[test]
fn a_drawn_screen_that_is_planned_is_going_to_change() {
    let box_ = canvas();
    let was = box_.draw("cart", "<p>1");
    box_.finish();
    box_.with(|canvas| canvas.plan(vec![outline("cart")]))
        .unwrap();
    assert_eq!(
        box_.round(2).steps(),
        [("cart".to_string(), StepState::Drawing)]
    );
    assert_eq!(
        box_.board("cart").version,
        was.version,
        "it stays till then"
    );
    box_.draw("cart", "<p>2");
    assert_eq!(
        box_.round(2).steps(),
        [("cart".to_string(), StepState::Done)]
    );
}

#[test]
fn what_is_announced_takes_the_round_that_only_has_a_plan() {
    let box_ = canvas();
    box_.with(|canvas| canvas.plan(vec![outline("cart"), outline("pay")]))
        .unwrap();
    let start = |about: &str, title: Option<&str>| {
        let title = title.map(str::to_string);
        box_.with(|canvas| canvas.start_round(about, title, None))
    };
    assert_eq!(start("A checkout for bikes", None).unwrap(), 1);
    let round = box_.round(1);
    assert_eq!(
        (round.kind, round.about.as_deref()),
        (Kind::Asked, Some("A checkout for bikes"))
    );
    assert_eq!(round.steps().len(), 2);
    // It waits to be ended, as any that was announced.
    assert_eq!(start("Another", None).unwrap_err().code, codes::ROUND_OPEN);
    box_.draw("cart", "<p>1");
    box_.with(|canvas| canvas.finish(Some("One page".into()), None))
        .unwrap();
    assert_eq!(box_.round(1).title(), "One page");
    // With something drawn, what comes is another.
    box_.draw("cart", "<p>2");
    assert_eq!(start("A tip step", Some("Tips")).unwrap(), 3);
    assert_eq!(box_.round(2).status, Status::Done);
}

#[test]
fn a_crash_between_the_two_files_loses_no_round() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    note(&box_, "cart", "Bigger");
    let before = std::fs::read(box_.path("canvas.json")).unwrap();
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    // The round is on disk and what points at it isn't.
    std::fs::write(box_.path("canvas.json"), before).unwrap();
    let box_ = box_.again();
    let round = box_
        .with(|canvas| Ok(canvas.waiting().cloned()))
        .unwrap()
        .unwrap();
    assert_eq!((round.n, round.notes.len()), (2, 1));
    assert!(
        box_.with(|canvas| Ok(canvas.file.notes.is_empty()))
            .unwrap(),
        "sent once"
    );
    // And one that can't be read holds nobody.
    std::fs::write(box_.path("rounds/002.json"), "{").unwrap();
    std::fs::write(box_.path("rounds/9.json"), "{}").unwrap();
    assert!(box_.with(|canvas| Ok(canvas.waiting().is_none())).unwrap());
    assert_eq!(box_.draw("cart", "<p>2").id, "cart");
    assert_eq!(box_.round(3).status, Status::Drawing);
}

/// The machine's clock is set back by an hour while the worker is down.
#[test]
fn a_moment_still_to_come_counts_as_now() {
    let box_ = canvas();
    box_.store.pass(60 * MINUTE);
    let words = Note {
        words: "Where is the tip?".into(),
        ..Note::default()
    };
    box_.with(|canvas| canvas.add_note(words)).unwrap();
    box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
    box_.store.pass(-60 * MINUTE);
    // As it was sent now: two minutes go by, and the person is told.
    assert_eq!(trouble(&box_, 1), None);
    assert!(box_.round(1).created_at <= box_.store.now());
    box_.store.pass(3 * MINUTE);
    assert_eq!(trouble(&box_, 1), Some(Trouble::NoAgent));
    // One that was drawn in the time to come is still being drawn.
    box_.store.pass(60 * MINUTE);
    box_.draw("cart", "<p>1");
    box_.store.pass(-60 * MINUTE);
    assert_eq!(trouble(&box_, 1), None);
    box_.store.pass(16 * MINUTE);
    assert_eq!(trouble(&box_, 1), Some(Trouble::Stopped));
}

/// What was asked of an open round is answered with how it is so far.
#[test]
fn an_open_round_shows_how_far_it_is() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    box_.with(|canvas| canvas.start_round("A tip step", None, None))
        .unwrap();
    box_.draw("tip", "<p>Tip");
    let (scene, changed) = box_.with(|canvas| canvas.shown_in(2)).unwrap();
    assert_eq!(scene.boards.len(), 2);
    assert_eq!((changed.len(), changed[0].what), (1, ChangeKind::New));
    let (scene, changed) = box_.with(|canvas| canvas.shown_in(1)).unwrap();
    assert_eq!((scene.boards.len(), changed.len()), (1, 1));
    // To bring it back it has to be over: it is what is there.
    let back = box_.with(|canvas| canvas.bring_back(2, None, None));
    let back = back.unwrap_err();
    assert_eq!(back.code, codes::ROUND_OPEN);
    assert!(back.message.contains("canvas::rounds::finish"), "{back}");
}
