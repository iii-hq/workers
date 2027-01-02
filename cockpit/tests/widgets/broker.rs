//! `widget::call`: what runs, for whom, and what is refused.

use std::sync::Arc;
use std::time::Duration;

use crate::support::{Bench, TALK, bench, done, ids, payload, writing};
use cockpit::widgets::broker::{Asked, At, DATA};
use cockpit::widgets::others::{Called, Outcome};
use cockpit::widgets::worker::{Worker, Writing};
use serde_json::{Value, json};

const READS: &str = "orders::by-day";
const CHANGES: &str = "photos::pause";
/// Asks a service outside each time, by its worker's own word.
const SPENDS: &str = "parcels::where-is";

/// A widget on a screen, with what its app calls for it.
struct Screen {
    bench: Bench,
    id: String,
    pass: String,
}

async fn screen(calls: &[&str]) -> Screen {
    let bench = bench();
    let written = bench.worker.write(writing(calls)).await;
    let written = written.unwrap_or_else(|refusal| panic!("{refusal}"));
    let id = written.widget.id;
    let pass = bench.worker.open(id.clone(), At::Chat).await.unwrap().pass;
    // From here on, time goes on when a test says so.
    tokio::time::pause();
    Screen { bench, id, pass }
}

impl Screen {
    fn asked(&self, function_id: &str, tap: Option<&str>) -> Asked {
        Asked {
            pass: self.pass.clone(),
            function_id: function_id.to_string(),
            payload: payload(),
            tap: tap.map(str::to_string),
            yes: None,
        }
    }

    async fn call(&self, function_id: &str, tap: Option<&str>) -> Called {
        call(&self.bench.worker, self.asked(function_id, tap)).await
    }

    fn made(&self) -> usize {
        self.bench.fake.made().len()
    }
}

async fn call(worker: &Worker, asked: Asked) -> Called {
    let called = worker.call(asked).await;
    called.unwrap_or_else(|refusal| panic!("{refusal}"))
}

#[track_caller]
fn refused(called: &Called, code: &str) {
    assert_eq!(called.outcome, Outcome::Refused, "{called:?}");
    assert_eq!(called.code.as_deref(), Some(code), "{called:?}");
}

#[tokio::test]
async fn it_reads_by_itself_and_changes_at_a_touch() {
    let screen = screen(&[READS, CHANGES]).await;
    assert_eq!(screen.call(READS, None).await, done(payload()));
    refused(&screen.call(CHANGES, None).await, "needs_a_tap");
    assert_eq!(screen.made(), 1);
    assert_eq!(
        screen.call(CHANGES, Some("tap-1")).await.outcome,
        Outcome::Done
    );

    let made = screen.bench.fake.made();
    // Who called, for the trace and for the harness's question.
    assert_eq!(made[1].by, format!("widget:{}@1", screen.id));
    assert_eq!(made[1].session_id, TALK);
    assert_eq!(made[1].arguments, payload());
    assert!(!made[0].may_ask && made[1].may_ask);
}

/// By the table (GitHub's `fresh` takes from what the person may ask in an hour) and
/// by the word of the function's own worker.
#[tokio::test]
async fn a_read_that_is_given_more_to_do_needs_a_touch() {
    const LIST: &str = "orders::list";
    const PENDING: &str = "github::pending";
    let screen = screen(&[LIST, PENDING]).await;
    let asked = |id: &str, payload: Value, tap| Asked {
        payload,
        ..screen.asked(id, tap)
    };
    let worker = &screen.bench.worker;
    for (id, given) in [
        (PENDING, json!({ "fresh": true })),
        (PENDING, json!({ "fresh": "true" })),
        (PENDING, json!({ "Fresh": true })),
        (PENDING, json!({ "options": [{ "fresh": true }] })),
        (LIST, json!({ "noCache": 1 })),
    ] {
        let called = call(worker, asked(id, given.clone(), None)).await;
        refused(&called, "needs_a_tap");
        let why = called.message.unwrap();
        assert!(why.contains(id) && why.contains("does more"), "{why}");
        assert_eq!(screen.made(), 0, "{given}");
    }
    for (id, given) in [
        (PENDING, json!({ "fresh": false })),
        (LIST, json!({ "fresh": true })),
    ] {
        let called = call(worker, asked(id, given, None)).await;
        assert_eq!(called.outcome, Outcome::Done);
    }
    let called = call(
        worker,
        asked(PENDING, json!({ "fresh": true }), Some("tap-1")),
    )
    .await;
    assert_eq!(called.outcome, Outcome::Done);
    assert!(screen.bench.fake.made()[2].may_ask);
}

#[tokio::test]
async fn it_reaches_only_what_is_in_its_list() {
    let screen = screen(&[READS]).await;
    refused(&screen.call(CHANGES, Some("tap-1")).await, "not_listed");
    refused(&screen.call("", Some("tap-1")).await, "not_listed");
    // As its worker writes ids, and in no other way.
    refused(
        &screen.call("Orders::by-day", Some("tap-1")).await,
        "not_listed",
    );
    assert_eq!(screen.made(), 0);
    // And its agent, which is at work, hears of it once.
    let told = screen.bench.fake.say(|said| said.told.clone());
    assert_eq!(told.len(), 1);
    assert!(told[0].1.contains("photos::pause"), "{}", told[0].1);
}

/// A list that was written before this worker knew a function, or by hand.
#[tokio::test]
async fn a_list_gives_nothing_that_no_widget_has() {
    let screen = screen(&[CHANGES]).await;
    let about = screen.bench.about(&screen.id);
    let written = std::fs::read_to_string(&about).unwrap();
    for id in ["session::get", "harness::outside::answer", "fp::pipe"] {
        std::fs::write(&about, written.replace(CHANGES, id)).unwrap();
        let worker = screen.bench.again();
        let pass = worker.open(screen.id.clone(), At::Chat).await.unwrap().pass;
        let asked = Asked {
            pass,
            ..screen.asked(id, Some("tap-1"))
        };
        refused(&call(&worker, asked).await, "not_allowed");
    }
    assert_eq!(screen.made(), 0);
}

#[tokio::test]
async fn a_function_that_says_nothing_of_itself_needs_a_touch() {
    let screen = screen(&["photos::somewhere-else"]).await;
    // Its worker isn't here, so nobody says that it reads.
    let called = screen.call("photos::somewhere-else", None).await;
    refused(&called, "needs_a_tap");
}

#[tokio::test]
async fn a_pass_is_of_one_widget_at_one_version() {
    let screen = screen(&[READS]).await;
    let worker = &screen.bench.worker;
    let guessed = Asked {
        pass: "wp_guessed".to_string(),
        ..screen.asked(READS, None)
    };
    refused(&call(worker, guessed).await, "pass_gone");

    let again = cockpit::widgets::worker::Writing {
        widget_id: Some(screen.id.clone()),
        version: Some(1),
        ..writing(&[READS])
    };
    tokio::time::resume();
    assert!(worker.write(again).await.is_ok());
    refused(&screen.call(READS, None).await, "old_version");
    let pass = worker.open(screen.id.clone(), At::Chat).await.unwrap().pass;
    let now = Asked {
        pass,
        ..screen.asked(READS, None)
    };
    assert_eq!(call(worker, now.clone()).await.outcome, Outcome::Done);

    worker.remove(screen.id.clone()).await.unwrap();
    refused(&call(worker, now).await, "pass_gone");
}

#[tokio::test]
async fn a_pass_nobody_uses_is_forgotten() {
    let screen = screen(&[READS]).await;
    tokio::time::advance(Duration::from_secs(11 * 60 * 60)).await;
    assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
    tokio::time::advance(Duration::from_secs(11 * 60 * 60)).await;
    assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
    tokio::time::advance(Duration::from_secs(12 * 60 * 60)).await;
    refused(&screen.call(READS, None).await, "pass_gone");
}

#[tokio::test]
async fn a_touch_told_twice_runs_once() {
    let screen = Arc::new(screen(&[CHANGES]).await);
    let one = screen.call(CHANGES, Some("tap-1")).await;
    let two = screen.call(CHANGES, Some("tap-1")).await;
    assert_eq!((one.outcome, screen.made()), (Outcome::Done, 1));
    assert_eq!(one, two);
    // Another touch is another call, and so is another payload.
    screen.call(CHANGES, Some("tap-2")).await;
    let other = Asked {
        payload: json!({ "weeks": 1 }),
        ..screen.asked(CHANGES, Some("tap-2"))
    };
    call(&screen.bench.worker, other).await;
    assert_eq!(screen.made(), 3);
}

#[tokio::test]
async fn a_touch_told_again_while_the_first_runs_waits_for_its_answer() {
    let screen = Arc::new(screen(&[CHANGES]).await);
    let fake = screen.bench.fake.clone();
    fake.gate
        .forget_permits(tokio::sync::Semaphore::MAX_PERMITS);
    let begin = |tap: &'static str| {
        let screen = screen.clone();
        tokio::spawn(async move { screen.call(CHANGES, Some(tap)).await })
    };
    let one = begin("tap-1");
    while screen.made() == 0 {
        tokio::task::yield_now().await;
    }
    let two = begin("tap-1");
    // The same button, touched again before it answered.
    refused(&begin("tap-2").await.unwrap(), "still_running");
    fake.gate.add_permits(1);
    assert_eq!(one.await.unwrap(), done(payload()));
    assert_eq!(two.await.unwrap(), done(payload()));
    assert_eq!(screen.made(), 1);
    // It answered, so the button works again.
    fake.gate.add_permits(1);
    assert_eq!(begin("tap-3").await.unwrap().outcome, Outcome::Done);
}

#[tokio::test]
async fn a_long_answer_is_told_once() {
    let screen = screen(&[CHANGES]).await;
    let long = json!("x".repeat(70 << 10));
    screen.bench.fake.answer(CHANGES, done(long.clone()));
    assert_eq!(screen.call(CHANGES, Some("tap-1")).await.value, Some(long));
    let again = screen.call(CHANGES, Some("tap-1")).await;
    assert_eq!(again.outcome, Outcome::Failed);
    assert_eq!(again.code.as_deref(), Some("too_big"));
    assert_eq!(screen.made(), 1);
}

#[tokio::test]
async fn a_touch_is_short_and_does_a_few_things() {
    let screen = screen(&[CHANGES]).await;
    for at in 0..8 {
        let asked = Asked {
            payload: json!(at),
            ..screen.asked(CHANGES, Some("tap-1"))
        };
        let called = call(&screen.bench.worker, asked).await;
        assert_eq!(called.outcome, Outcome::Done);
    }
    refused(&screen.call(CHANGES, Some("tap-1")).await, "too_often");
    assert_eq!(
        screen.call(CHANGES, Some("tap-2")).await.outcome,
        Outcome::Done
    );
    tokio::time::advance(Duration::from_secs(11)).await;
    let late = Asked {
        payload: Value::Null,
        ..screen.asked(CHANGES, Some("tap-2"))
    };
    refused(&call(&screen.bench.worker, late).await, "needs_a_tap");
}

#[tokio::test]
async fn it_reads_about_once_a_second() {
    let screen = screen(&[READS]).await;
    for _ in 0..8 {
        assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
    }
    refused(&screen.call(READS, None).await, "too_often");
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
}

/// `called` has to wait, for `seconds` or the last bit of them.
#[track_caller]
fn waits(called: &Called, seconds: u64) {
    refused(called, "too_soon");
    let left = called.retry_ms.expect("for how long");
    assert!(
        (seconds * 1_000 - 999..=seconds * 1_000).contains(&left),
        "{left}"
    );
    let said = called.message.as_deref().unwrap();
    assert!(said.contains(&format!(" {seconds} s.")), "{said}");
}

#[tokio::test]
async fn what_spends_a_quota_is_read_once_as_it_opens_and_once_a_minute_from_there() {
    let mut screen = screen(&[READS, SPENDS, "github::pr::list"]).await;
    for reads in [SPENDS, "github::pr::list"] {
        assert_eq!(screen.call(reads, None).await.outcome, Outcome::Done);
        waits(&screen.call(reads, None).await, 60);
        // With something else to look for it is another read.
        let other = Asked {
            payload: json!({ "of": "another" }),
            ..screen.asked(reads, None)
        };
        let called = call(&screen.bench.worker, other).await;
        assert_eq!(called.outcome, Outcome::Done);
    }
    // A touch isn't held back, and what spends nothing isn't either.
    assert_eq!(
        screen.call(SPENDS, Some("tap-1")).await.outcome,
        Outcome::Done
    );
    assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
    tokio::time::advance(Duration::from_secs(50)).await;
    assert_eq!(screen.call(READS, None).await.outcome, Outcome::Done);
    waits(&screen.call(SPENDS, None).await, 10);
    // The app opens it again, or shows it in another place.
    let before = screen.pass.clone();
    screen.pass = screen
        .bench
        .worker
        .open(screen.id.clone(), At::Chat)
        .await
        .unwrap()
        .pass;
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Done);
    waits(&screen.call(SPENDS, None).await, 60);
    // Which makes the first one wait no longer.
    screen.pass = before;
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Done);
}

/// It is opened by the app alone: what a script writes of it is one more thing that
/// the function is given.
#[tokio::test]
async fn a_widget_can_not_say_that_it_was_opened_again() {
    let screen = screen(&[SPENDS]).await;
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Done);
    let opened = "cockpit::widgets::open";
    let never = screen.call(opened, None).await;
    refused(&never, "not_listed");
    waits(&screen.call(SPENDS, None).await, 60);
    let made_up = Asked {
        pass: "wp_made_up".to_string(),
        ..screen.asked(SPENDS, None)
    };
    refused(&call(&screen.bench.worker, made_up).await, "pass_gone");
    assert_eq!(screen.made(), 1);
}

#[tokio::test]
async fn a_conversation_has_so_many_of_them_whichever_of_its_widgets_asks() {
    let mut screen = screen(&[SPENDS]).await;
    // The compiler is a process, which takes real time.
    tokio::time::resume();
    let another = screen.bench.worker.write(writing(&[SPENDS])).await;
    tokio::time::pause();
    let ids = [screen.id.clone(), another.unwrap().widget.id];
    // Each time with other arguments, from a widget opened anew.
    for n in 0..30 {
        let id = ids[n % 2].clone();
        screen.pass = screen.bench.worker.open(id, At::Chat).await.unwrap().pass;
        let asked = Asked {
            payload: json!({ "parcel": n }),
            ..screen.asked(SPENDS, None)
        };
        let called = call(&screen.bench.worker, asked).await;
        assert_eq!(called.outcome, Outcome::Done, "{n}");
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    screen.pass = screen
        .bench
        .worker
        .open(ids[0].clone(), At::Chat)
        .await
        .unwrap()
        .pass;
    waits(&screen.call(SPENDS, None).await, 270);
    assert_eq!(
        screen.call(SPENDS, Some("tap-1")).await.outcome,
        Outcome::Done
    );
    // The first of them is five minutes old, and the second isn't.
    tokio::time::advance(Duration::from_secs(270)).await;
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Done);
    let other = Asked {
        payload: json!({}),
        ..screen.asked(SPENDS, None)
    };
    waits(&call(&screen.bench.worker, other).await, 1);
}

/// Nothing went out, so nothing is counted: the reason is what it hears the next time
/// as well.
#[tokio::test]
async fn a_read_that_was_refused_spent_nothing() {
    let screen = screen(&[SPENDS]).await;
    let fake = &screen.bench.fake;
    fake.answer(SPENDS, Called::refused("not_allowed", "the rules say so"));
    for _ in 0..2 {
        refused(&screen.call(SPENDS, None).await, "not_allowed");
    }
    fake.answer(SPENDS, done(json!("on its way")));
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Done);
    // It ran and failed, or nobody knows: it may have been counted.
    let failed = Called {
        outcome: Outcome::Failed,
        ..Called::refused("no_answer", "It may have run.")
    };
    fake.answer(SPENDS, failed);
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(screen.call(SPENDS, None).await.outcome, Outcome::Failed);
    waits(&screen.call(SPENDS, None).await, 60);
}

#[tokio::test]
async fn the_person_is_asked_and_the_call_goes_again_with_their_yes() {
    let screen = screen(&[READS, CHANGES]).await;
    let fake = &screen.bench.fake;
    let asks = Called {
        outcome: Outcome::Asks,
        value: None,
        ask_id: Some("ask-1".to_string()),
        expires_ms: Some(1),
        ..done(Value::Null)
    };
    fake.answer(CHANGES, asks.clone());
    assert_eq!(screen.call(CHANGES, Some("tap-1")).await, asks);
    // Minutes later: the touch is old, and it is the same one.
    tokio::time::advance(Duration::from_secs(120)).await;
    fake.answer(CHANGES, done(json!("paused")));
    let yes = Asked {
        yes: Some("ask-1".to_string()),
        ..screen.asked(CHANGES, Some("tap-1"))
    };
    let called = call(&screen.bench.worker, yes).await;
    assert_eq!(called, done(json!("paused")));
    assert_eq!(fake.made()[1].yes.as_deref(), Some("ask-1"));

    // Nobody is there to ask when it reads by itself.
    fake.answer(READS, Called::refused("would_ask", "it would ask"));
    refused(&screen.call(READS, None).await, "needs_a_tap");
}

/// Prevents: a widget of another harness's conversation that gets nothing of what
/// its script pushes, and one that reads what was pushed to another.
#[tokio::test]
async fn what_was_pushed_is_read_without_a_list_and_without_the_harness() {
    let screen = screen(&[]).await;
    let worker = &screen.bench.worker;
    screen.bench.fake.say(|said| said.harness_away = true);
    assert_eq!(screen.call(DATA, None).await, done(Value::Null));
    // The compiler is a process, whose time goes on.
    tokio::time::resume();
    let other = other(worker).await;
    tokio::time::pause();
    for (id, line) in [(screen.id.clone(), "mine"), (other, "another's")] {
        let slot = worker.shelf(move |shelf| shelf.slot(&id)).await.unwrap();
        let said = json!({ "data": { "n": 1 }, "line": line, "state": "done" });
        let push = serde_json::from_value(said).unwrap();
        worker.push(&slot, push).await.unwrap();
    }
    let read = screen.call(DATA, None).await;
    let value = read.value.unwrap();
    assert_eq!(
        (&value["data"], &value["state"]),
        (&json!({ "n": 1 }), &json!("done"))
    );
    assert_eq!(value["line"], "mine");
    assert_eq!(
        (screen.made(), screen.bench.fake.say(|said| said.told.len())),
        (0, 0)
    );
    // It is a read as any other, and counts.
    for _ in 0..6 {
        assert_eq!(screen.call(DATA, None).await.outcome, Outcome::Done);
    }
    refused(&screen.call(DATA, None).await, "too_often");
    tokio::time::advance(Duration::from_secs(8)).await;
    screen.bench.fake.talk(false, true);
    refused(&screen.call(DATA, None).await, "archived");
    // What is pushed meanwhile is kept, for when it is back.
    let id = screen.id.clone();
    let slot = worker.shelf(move |shelf| shelf.slot(&id)).await.unwrap();
    let push = serde_json::from_value(json!({ "line": "meanwhile" })).unwrap();
    worker.push(&slot, push).await.unwrap();
    screen.bench.fake.talk(false, false);
    let read = screen.call(DATA, None).await;
    assert_eq!(read.value.unwrap()["line"], "meanwhile");
}

/// Another widget of the same conversation.
async fn other(worker: &Worker) -> String {
    let written = worker.write(writing(&[])).await;
    written
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id
}

/// Prevents: a name in a list that says to the person what the widget does, and
/// that is nothing it does to them.
#[tokio::test]
async fn what_was_pushed_is_in_no_list() {
    let bench = bench();
    for observes in [false, true] {
        let ids = ids(&[DATA]);
        let draft = match observes {
            true => Writing {
                observes: ids,
                ..writing(&[])
            },
            false => Writing {
                calls: ids,
                ..writing(&[])
            },
        };
        let refusal = bench.worker.write(draft).await.err().unwrap();
        assert!(refusal.message.contains(DATA), "{refusal}");
    }
}

#[tokio::test]
async fn nothing_runs_when_nobody_can_say_that_it_may() {
    let screen = screen(&[READS, CHANGES]).await;
    let fake = &screen.bench.fake;
    fake.talk(false, true);
    refused(&screen.call(CHANGES, Some("tap-1")).await, "archived");
    refused(&screen.call(READS, None).await, "archived");
    assert_eq!(screen.made(), 0);

    fake.say(|said| said.talks = Some(std::collections::HashMap::new()));
    refused(
        &screen.call(CHANGES, Some("tap-2")).await,
        "no_conversation",
    );
    fake.say(|said| said.talks = None);
    refused(&screen.call(CHANGES, Some("tap-3")).await, "gate_away");
    refused(&screen.call(READS, None).await, "gate_away");
    assert_eq!(screen.made(), 0);

    fake.talk(true, false);
    fake.say(|said| said.harness_away = true);
    refused(&screen.call(CHANGES, Some("tap-4")).await, "gate_away");
    refused(&screen.call(READS, None).await, "gate_away");
    // What didn't run is asked again, by the same touch too.
    fake.say(|said| said.harness_away = false);
    let called = screen.call(CHANGES, Some("tap-4")).await;
    assert_eq!(called.outcome, Outcome::Done);
}
