//! What a watch tells, what it does not, what it holds while nothing observes
//! it, and which requests are refused.

#[path = "common/imap.rs"]
mod imap;
#[path = "common/watched.rs"]
mod watched;

use std::sync::atomic::Ordering;

use chrono::{Duration, Utc};
use email::watch::event::{Kind, StoppedBecause};
use email::watch::functions::{LooksFor, WaitsFor, WatchId, WatchRequest};
use email::watch::record::Status;
use imap::Mail;
use serde_json::{Value, json};
use watched::{ANNA, ASKED, OWN, World, code, uids};

#[tokio::test]
async fn a_reply_is_told_once_and_ends_the_watch() {
    let mut world = World::new().await;
    world.deliver(1, ANNA, &[]);
    let started = world
        .watch(json!({ "reply_to": "<asked@example.com>" }))
        .await;
    assert_eq!(started.status, Status::Active);
    assert_eq!(started.looks_for, LooksFor::Reply);
    assert_eq!(started.title, format!("a reply to {}", started.account));
    assert_eq!(started.health.waits_for, Some(WaitsFor::Mail));

    world.deliver(2, ANNA, &["In-Reply-To: <another@example.com>"]);
    world.deliver(
        3,
        ANNA,
        &["References: <first@example.com> <asked@example.com>"],
    );
    world.pass(300).await;
    let events = world.events();
    assert_eq!(world.uids(), vec![vec![3]], "{events:?}");
    let event = &events[0];
    assert_eq!(event.items[0].kind, Kind::Reply);
    assert_eq!(event.items[0].event_id, "w/support/INBOX/7/3");
    assert!(
        json!(event).get("kind").is_none(),
        "only its items have one"
    );
    assert!(event.final_event);
    assert_eq!(event.stopped_because, Some(StoppedBecause::Done));
    assert_eq!(event.read_with, "email::get");
    let status = world.status();
    assert_eq!(status.status, Status::Completed);
    assert_eq!((status.snapshot.told, status.snapshot.waiting), (1, 0));

    // It is over for good, and asks the server nothing.
    let looks = world.mailbox.looks.load(Ordering::SeqCst);
    let again = world
        .watch(json!({ "reply_to": "asked@example.com" }))
        .await;
    assert_eq!(again.status, Status::Completed);
    world.pass(300).await;
    assert_eq!(world.mailbox.looks.load(Ordering::SeqCst), looks);
    assert_eq!(world.events().len(), 1);
}

#[tokio::test]
async fn a_reply_that_is_there_already_is_told() {
    let mut world = World::new().await;
    world.deliver(1, ANNA, &[ASKED]);
    for uid in 2..60 {
        world.deliver(uid, ANNA, &[]);
    }
    world
        .watch(json!({ "reply_to": "asked@example.com" }))
        .await;
    world.pass(20).await;
    assert_eq!(world.uids(), vec![vec![1]]);
}

#[tokio::test]
async fn a_machines_answer_has_its_own_kind_and_the_watch_goes_on() {
    let mut world = World::new().await;
    world
        .watch(json!({ "reply_to": "asked@example.com" }))
        .await;
    world.deliver(1, ANNA, &[ASKED, "Auto-Submitted: auto-replied"]);
    world.pass(120).await;
    // A delivery report that names the mail only in its text.
    let report = "Content-Type: multipart/report; report-type=delivery-status; boundary=b";
    let bounce = |uid, text| {
        Mail::new(uid, "MAILER-DAEMON@mx.example.com", "Failed", &[report]).with_body(text)
    };
    world
        .server
        .deliver(bounce(2, "Message-ID: <asked@example.com>\r\n"));
    world
        .server
        .deliver(bounce(3, "Message-ID: <another@example.com>\r\n"));
    world.pass(120).await;
    let events = world.events();
    let kinds: Vec<Kind> = events.iter().map(|e| e.items[0].kind).collect();
    assert_eq!(kinds, vec![Kind::AutomaticReply, Kind::Bounce]);
    assert_eq!(world.uids(), vec![vec![1], vec![2]]);
    assert!(world.events().iter().all(|event| !event.final_event));

    world.deliver(4, ANNA, &[ASKED]);
    world.pass(120).await;
    assert_eq!(world.events()[2].items[0].kind, Kind::Reply);
    assert!(world.events()[2].final_event);
}

#[tokio::test]
async fn a_sender_a_subject_and_a_mailbox_tell_what_they_look_for() {
    let mut world = World::new().await;
    world.deliver(1, ANNA, &[]);
    for (id, what) in [
        ("sender", json!({ "from": "Anna <ANNA@example.com>" })),
        ("subject", json!({ "subject": "offer" })),
        ("mailbox", json!({})),
    ] {
        world.ask(id, what).await.unwrap();
    }
    world.deliver(2, "ben@example.com", &[]);
    world.deliver(3, ANNA, &[]);
    world.server.deliver(Mail::new(4, ANNA, "Lunch", &[]));
    // The account's own mail is nobody's news.
    world.deliver(5, &format!("Help <{OWN}>"), &[]);
    let fetched = world.server.asked("UID FETCH");
    world.pass(120).await;
    assert_eq!(
        world.server.asked("UID FETCH") - fetched,
        4,
        "read once for all three"
    );
    let of = |id: &str| {
        let events = world.events();
        let mut told = events.into_iter().filter(|event| event.watch_id == id);
        let event = told.next().unwrap();
        assert!(told.next().is_none(), "a burst is one event");
        assert!(!event.final_event);
        uids(&event.items)
    };
    assert_eq!(of("sender"), vec![3, 4]);
    assert_eq!(of("subject"), vec![2, 3]);
    assert_eq!(of("mailbox"), vec![2, 3, 4]);
}

#[tokio::test]
async fn nothing_of_a_mail_or_an_address_is_in_an_event() {
    let mut world = World::new().await;
    world.watch(json!({ "from": "anna@example.com" })).await;
    let mail = Mail::new(1, ANNA, "Secret offer", &[]).with_body("Private text.\r\n");
    world.server.deliver(mail);
    world.pass(120).await;
    let event = json!(world.events()[0]).to_string().to_lowercase();
    let status = json!(world.status()).to_string().to_lowercase();
    for private in ["anna", "offer", "private"] {
        assert!(!event.contains(private), "{private}: {event}");
        assert!(!status.contains(private), "{private}: {status}");
    }
    // `state` has the address, in a field the SDK keeps out of traces.
    let mut record = world.state.values.lock().unwrap()["w"].clone();
    let target = record.as_object_mut().unwrap().remove("target_secret");
    assert_eq!(target.unwrap()["value"], "anna@example.com");
    assert!(!record.to_string().contains("anna"), "{record}");
}

#[tokio::test]
async fn what_happens_while_nothing_observes_is_told_once_as_one_event() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.deliver(1, ANNA, &[]);
    world.pass(120).await;
    assert_eq!(world.uids(), vec![vec![1]]);

    world.observe(false);
    world.pass(20).await;
    world.deliver(2, ANNA, &[]);
    world.pass(300).await;
    world.deliver(3, ANNA, &[]);
    world.pass(300).await;
    assert_eq!(world.events().len(), 1, "held");
    let status = world.status();
    assert_eq!(status.snapshot.waiting, 2);
    assert_eq!(status.health.waits_for, Some(WaitsFor::Observer));

    world.observe(true);
    world.pass(300).await;
    assert_eq!(world.uids(), vec![vec![1], vec![2, 3]]);
    let ids: Vec<String> = world.events().into_iter().map(|e| e.event_id).collect();
    assert_ne!(ids[0], ids[1], "two changes have two ids");
}

#[tokio::test]
async fn mail_the_listener_saw_is_read_at_once() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.pass(10).await;
    world.deliver(1, ANNA, &[]);
    world.watches.arrived("support", "INBOX");
    assert_eq!(world.watches.due(world.now).len(), 1, "not in a minute");
}

#[tokio::test]
async fn a_request_that_cannot_work_is_refused() {
    let world = World::new().await;
    let too_long = Utc::now() + Duration::days(31);
    for (id, more) in [
        ("w", json!({ "expires_at": too_long })),
        (
            "w",
            json!({ "expires_at": Utc::now() - Duration::hours(1) }),
        ),
        ("a b", json!({})),
        (
            "w",
            json!({ "from": "anna@example.com", "subject": "Offer" }),
        ),
        ("w", json!({ "from": "anna" })),
        ("w", json!({ "subject": " " })),
        ("w", json!({ "reply_to": "a@b\" ALL" })),
        ("w", json!({ "reply_to": "a@b\r\nx DELETE INBOX" })),
    ] {
        assert_eq!(
            code(world.ask(id, more.clone()).await.unwrap_err()),
            "E631",
            "{more}"
        );
    }
    assert_eq!(world.mailbox.looks.load(Ordering::SeqCst), 0);

    // The same id again: the running watch, or a refusal.
    world.watch(json!({ "from": "anna@example.com" })).await;
    let longer = Utc::now() + Duration::days(9);
    let again = world
        .watch(json!({ "from": "anna@example.com", "expires_at": longer }))
        .await;
    assert_eq!(again.expires_at, longer);
    assert_eq!(code(world.ask("w", json!({})).await.unwrap_err()), "E632");

    // A folder that cannot be read leaves no watch behind.
    world.server.folder().down = true;
    assert_eq!(code(world.ask("new", json!({})).await.unwrap_err()), "E614");
    assert!(world.watches.get("new").is_none());
    assert!(!world.state.values.lock().unwrap().contains_key("new"));
}

#[test]
fn a_request_may_carry_what_the_engine_adds_and_nothing_else_unknown() {
    fn takes<R: serde::de::DeserializeOwned>(request: &Value, more: &str) -> bool {
        let mut request = request.clone();
        request[more] = json!("made-up");
        serde_json::from_value::<R>(request).is_ok()
    }
    let id = json!({ "watch_id": "w" });
    let watch = json!({ "watch_id": "w", "account": "support", "expires_at": Utc::now() });
    assert!(takes::<WatchId>(&id, "_caller_worker_id"));
    assert!(takes::<WatchRequest>(&watch, "_caller_worker_id"));
    // A misspelt field is refused instead of watching the whole folder.
    assert!(!takes::<WatchId>(&id, "sender"));
    assert!(!takes::<WatchRequest>(&watch, "sender"));
    for schema in [
        schemars::schema_for!(WatchId),
        schemars::schema_for!(WatchRequest),
    ] {
        assert!(!json!(schema).to_string().contains("_caller"));
    }
}

#[tokio::test]
async fn only_so_many_watches_run() {
    let world = World::new().await;
    for at in 0..100 {
        world.ask(&format!("w{at}"), json!({})).await.unwrap();
    }
    assert_eq!(
        code(world.ask("one-more", json!({})).await.unwrap_err()),
        "E634"
    );
    world.watches.unwatch("w0").await.unwrap();
    world.ask("one-more", json!({})).await.unwrap();
}
