//! What a person comes back to: saved messages and reminders, on every machine of theirs.

mod support;

use std::sync::Arc;

use iii_chat_client::events::ChatEvent;
use iii_chat_client::now_ms;
use iii_chat_client::personal::Reminder;
use iii_chat_client::remind::Reminders;
use iii_chat_client::saved::{self, Later};
use iii_chat_client::view;
use iii_chat_client::when::Clock;
use support::{Device, Hub, pair, people};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

async fn send(device: &Device) {
    let personal = device.session.personal();
    personal.send(now_ms() + 2_000).await.unwrap();
}

async fn two_machines(hub: &Arc<Hub>) -> (Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    desktop.hear().await;
    (ana, desktop)
}

fn list_at(device: &Device, now: i64, done: bool) -> Later {
    let clock = Clock::new(now, "America/Sao_Paulo", false).unwrap();
    saved::list(&device.session.core(), &clock, done, None, 50).unwrap()
}

fn list(device: &Device, done: bool) -> Later {
    list_at(device, now_ms(), done)
}

/// Its words, or why it can not be read.
fn words(later: &Later) -> Vec<String> {
    let of = |it: &saved::LaterView| {
        let message = it.message.as_ref().map(|m| m.text.clone());
        message.or(it.gone.clone()).or(it.text.clone()).unwrap()
    };
    later.items.iter().map(of).collect()
}

fn remind(device: &Device, message: &str, at: i64) {
    let reminder = Reminder {
        message: Some(message.to_owned()),
        at,
        ..Reminder::default()
    };
    device.session.remind(reminder, None).unwrap();
}

fn note(device: &Device, words: &str, at: i64) -> String {
    let reminder = Reminder {
        text: Some(words.to_owned()),
        at,
        ..Reminder::default()
    };
    device.session.remind(reminder, None).unwrap()
}

/// What a machine tells at a time, as if it looked for the first time since it is on.
async fn told(device: &Device, now: i64, alone: bool) -> Vec<String> {
    let mut reminders = Reminders::default();
    let events = reminders.due(&device.session, now, alone).await.unwrap();
    let words = events.into_iter().map(|event| match event {
        ChatEvent::Reminded { item, .. } => {
            assert!(item.reminder.is_some());
            item.message.map(|m| m.text).or(item.text).unwrap()
        }
        other => panic!("{other:?}"),
    });
    words.collect()
}

#[tokio::test]
async fn what_is_kept_is_in_one_list_and_done_on_one_machine_is_done_on_all() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let mut ids = Vec::new();
    for text in ["first", "second", "third", "fourth"] {
        ids.push(ana.say(&general, text).await);
    }
    let now = now_ms();
    ana.session.save(&ids[0], Some(now - DAY)).unwrap();
    ana.session.save(&ids[1], Some(now)).unwrap();
    ana.session.save(&ids[2], Some(now - 2 * DAY)).unwrap();
    remind(&ana, &ids[2], now + HOUR);
    remind(&ana, &ids[3], now - MINUTE);
    let own = note(&ana, " call the bank ", now + 2 * HOUR);
    send(&ana).await;
    desktop.hear().await;
    for device in [&ana, &desktop] {
        let later = list_at(device, now, false);
        assert_eq!(
            words(&later),
            ["fourth", "third", "call the bank", "second", "first"]
        );
        assert_eq!((later.todo, later.due, later.next.clone()), (5, 1, None));
        let says: Vec<_> = later.items.iter().map(|it| it.says.as_str()).collect();
        assert!(says[0].starts_with("Due "), "{says:?}");
        assert_eq!(&says[3..], ["Saved today", "Saved yesterday"]);
        assert_eq!(list(device, true).items.len(), 0);
        assert_eq!(saved::due(&device.session.core(), now).unwrap(), 1);
    }
    // A message shows both.
    let one = view::one(&desktop.session.core(), &general, &ids[2])
        .unwrap()
        .unwrap();
    assert_eq!((one.saved, one.reminder), (true, Some(now + HOUR)));

    // Page after page, also when the last one of a page is gone.
    let clock = Clock::new(now, "UTC", false).unwrap();
    let page = |after: Option<&str>| {
        saved::list(&desktop.session.core(), &clock, false, after, 2).unwrap()
    };
    let first = page(None);
    assert_eq!(first.next.as_deref(), Some(ids[2].as_str()));
    assert_eq!(
        words(&page(first.next.as_deref())),
        ["call the bank", "second"]
    );

    // Both parts of one are done together, and come back together.
    desktop.session.done_with(&ids[2], true).unwrap();
    desktop.session.done_with(&own, true).unwrap();
    send(&desktop).await;
    ana.hear().await;
    assert_eq!(words(&list(&ana, false)), ["fourth", "second", "first"]);
    let mut done = words(&list(&ana, true));
    done.sort();
    assert_eq!(done, ["call the bank", "third"]);
    let one = view::one(&ana.session.core(), &general, &ids[2])
        .unwrap()
        .unwrap();
    assert_eq!((one.saved, one.reminder), (false, None));
    ana.session.done_with(&ids[2], false).unwrap();
    assert_eq!(list(&ana, false).items[1].reminder, Some(now + HOUR));
    // Taken out, nothing of it is left.
    ana.session.no_longer_later(&ids[2]).unwrap();
    send(&ana).await;
    desktop.hear().await;
    assert_eq!(list(&desktop, false).todo, 3);
    assert_eq!(list(&desktop, true).items.len(), 1);
    assert!(ana.session.done_with(&ids[2], true).is_err());
    assert!(
        ana.session
            .save("8b0f6c1e-0000-4000-8000-000000000000", None)
            .is_err()
    );
}

#[tokio::test]
async fn two_machines_at_once_and_one_that_was_away() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let id = ana.say(&general, "look at this").await;
    desktop.hear().await;
    let now = now_ms();
    // Both set one, of the same message: it is one, and both agree on when.
    remind(&ana, &id, now + HOUR);
    remind(&desktop, &id, now + 2 * HOUR);
    send(&ana).await;
    send(&desktop).await;
    ana.hear().await;
    desktop.hear().await;
    for device in [&ana, &desktop] {
        let later = list(device, false);
        assert_eq!(later.items.len(), 1);
        assert_eq!(later.items[0].reminder, Some(now + 2 * HOUR));
    }
    // One is away, and what was done there counts once it is back.
    desktop.disconnect();
    desktop.session.done_with(&id, true).unwrap();
    assert_eq!(list(&desktop, false).todo, 0);
    assert_eq!(list(&ana, false).todo, 1);
    desktop.connect();
    desktop.session.enter().await.unwrap();
    send(&desktop).await;
    ana.hear().await;
    assert_eq!(list(&ana, false).todo, 0);
}

#[tokio::test]
async fn a_message_that_is_gone_or_can_not_be_read_any_more() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let deleted = bia.say(&general, "a mistake").await;
    let private = bia
        .session
        .create_channel("private", "", true, &people(&["ana"]))
        .await
        .unwrap();
    let left = bia.say(&private, "for us alone").await;
    ana.hear().await;
    let now = now_ms();
    ana.session.save(&deleted, None).unwrap();
    remind(&ana, &left, now + MINUTE);
    bia.session.delete(&deleted).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    let leave = iii_chat_protocol::conversation::Op::Leave;
    ana.session
        .change_conversation(&private, leave)
        .await
        .unwrap();
    ana.hear().await;
    let later = list(&ana, false);
    assert_eq!(words(&later), ["left", "deleted"]);
    let who = |at: usize| later.items[at].person.as_ref().map(|p| p.name.as_str());
    assert_eq!((who(0), who(1)), (None, Some("bia")));
    // Its words are nowhere in it.
    let text = serde_json::to_string(&later).unwrap();
    assert!(!text.contains("a mistake") && !text.contains("for us alone"));
    assert!(!text.contains("\"private\""), "{text}");
    // It is due all the same, and can be done or removed.
    let events = Reminders::default()
        .due(&ana.session, now + 2 * MINUTE, true)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    ana.session.done_with(&left, true).unwrap();
    ana.session.no_longer_later(&deleted).unwrap();
    assert_eq!(list(&ana, false).items.len(), 0);
}

#[tokio::test]
async fn a_reminder_waits_until_notices_are_taken_again() {
    let hub = Hub::new();
    let (ana, _) = two_machines(&hub).await;
    let now = now_ms();
    note(&ana, "stand up", now + MINUTE);
    let pause = Some(now + HOUR);
    ana.session.set_prefs(|p| p.paused_until = pause).unwrap();
    let mut reminders = Reminders::default();
    let mut look = async |at: i64| reminders.due(&ana.session, at, true).await.unwrap();
    // The lists are read once more: it counts in Later.
    assert!(matches!(look(now + MINUTE).await[..], [ChatEvent::Lists]));
    assert!(look(now + 2 * MINUTE).await.is_empty());
    assert_eq!(list_at(&ana, now + MINUTE, false).due, 1);
    let told = look(now + HOUR).await;
    assert!(matches!(
        told[..],
        [ChatEvent::Reminded { sound: true, .. }]
    ));
    assert!(look(now + HOUR + 1_000).await.is_empty());
}

#[tokio::test]
async fn a_reminder_is_told_once_on_each_machine() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let now = now_ms();
    let id = note(&ana, "stand up", now + MINUTE);
    send(&ana).await;
    desktop.hear().await;
    let mut reminders = Reminders::default();
    let mut look = async |at: i64| reminders.due(&ana.session, at, false).await.unwrap().len();
    assert_eq!(look(now).await, 0);
    assert_eq!(look(now + MINUTE).await, 1);
    assert_eq!(look(now + MINUTE + 1_000).await, 0);
    assert_eq!(told(&desktop, now + MINUTE, false).await, ["stand up"]);
    // Nor after a restart, while it still stands in Later.
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    assert_eq!(
        told(&ana, now + 2 * MINUTE, false).await,
        Vec::<String>::new()
    );
    assert_eq!(list_at(&ana, now + 2 * MINUTE, false).due, 1);
    // At another time it is another.
    let again = Reminder {
        text: Some("stand up".into()),
        at: now + HOUR,
        ..Reminder::default()
    };
    ana.session.remind(again, Some(id.clone())).unwrap();
    assert_eq!(
        told(&ana, now + 2 * MINUTE, false).await,
        Vec::<String>::new()
    );
    assert_eq!(told(&ana, now + HOUR, false).await, ["stand up"]);
    // One that is brought back as it was is not told once more.
    ana.session.no_longer_later(&id).unwrap();
    let back = Reminder {
        text: Some("stand up".into()),
        at: now + HOUR,
        ..Reminder::default()
    };
    ana.session.remind(back, Some(id)).unwrap();
    assert_eq!(told(&ana, now + HOUR, false).await, Vec::<String>::new());
}

#[tokio::test]
async fn one_that_came_due_while_a_machine_was_off() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let now = now_ms();
    let done = note(&ana, "done meanwhile", now + MINUTE);
    note(&ana, "still to do", now + 2 * MINUTE);
    note(&ana, "long ago", now - 2 * DAY);
    send(&ana).await;
    desktop.hear().await;
    desktop.disconnect();
    ana.session.done_with(&done, true).unwrap();
    send(&ana).await;
    let late = now + HOUR;
    // On again and not connected yet: it does not know what was done on the other machine.
    assert_eq!(told(&desktop, late, false).await, Vec::<String>::new());
    desktop.connect();
    desktop.session.enter().await.unwrap();
    assert_eq!(told(&desktop, late, false).await, ["still to do"]);
    // Asleep for a while it did not hear that another one was done: it asks before it tells.
    let other = note(&ana, "done, too", now + 3 * MINUTE);
    send(&ana).await;
    desktop.hear().await;
    ana.session.done_with(&other, true).unwrap();
    send(&ana).await;
    assert_eq!(list_at(&desktop, late, false).due, 3);
    assert_eq!(told(&desktop, late, false).await, Vec::<String>::new());
    // The one from long ago only stands there.
    let later = list_at(&desktop, late, false);
    assert_eq!(words(&later), ["long ago", "still to do"]);
    assert_eq!(later.due, 2);
}

#[tokio::test]
async fn without_a_server_it_is_told_too() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let now = now_ms();
    ana.disconnect();
    note(&ana, "in the train", now + MINUTE);
    note(&ana, "slept through", now + 2 * MINUTE);
    assert_eq!(told(&ana, now + MINUTE, false).await, ["in the train"]);
    let late = now + HOUR;
    assert_eq!(told(&ana, late, false).await, Vec::<String>::new());
    // It waited long enough.
    assert_eq!(told(&ana, late, true).await, ["slept through"]);
}

#[tokio::test]
async fn a_reminder_says_something() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    for text in [None, Some(" ".to_owned()), Some("a".repeat(1_001))] {
        let reminder = Reminder {
            text,
            at: now_ms() + HOUR,
            ..Reminder::default()
        };
        assert!(ana.session.remind(reminder, None).is_err());
    }
    let general = ana.general();
    let id = note(&ana, "of a channel", now_ms() + HOUR);
    let later = list(&ana, false);
    assert_eq!(
        (later.items[0].id.as_str(), &later.items[0].title),
        (id.as_str(), &None)
    );
    let of = Reminder {
        text: Some("of a channel".into()),
        conversation: Some(general),
        at: now_ms() + HOUR,
        ..Reminder::default()
    };
    ana.session.remind(of, Some(id)).unwrap();
    assert_eq!(list(&ana, false).items[0].title.as_deref(), Some("general"));
}

/// 9:00 stays 9:00 for the person when the clock is set in between.
#[test]
fn how_a_time_is_said_over_a_clock_change() {
    let at = |utc: &str| {
        let time = chrono::DateTime::parse_from_rfc3339(utc).unwrap();
        time.timestamp_millis()
    };
    let saturday = Clock::new(at("2027-03-27T12:00:00Z"), "Europe/Lisbon", false).unwrap();
    let nine = saturday.tomorrow().at;
    assert_eq!(nine, at("2027-03-28T08:00:00Z"));
    assert_eq!(saturday.words(nine), "tomorrow at 9:00");
    let sunday = Clock::new(nine, "Europe/Lisbon", false).unwrap();
    assert_eq!(sunday.words(nine), "today at 9:00");
}
