//! Who is active, what people say of themselves, and of what a person is told.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use iii_chat_client::now_ms;
use iii_chat_client::people::{USED_FOR_MS, set_status, set_title};
use iii_chat_client::personal::{LEVEL, Level, PREFS, Quiet};
use iii_chat_client::session::{Note, text};
use iii_chat_client::view::{self, PersonStatus, PersonView};
use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::{Content, Text};
use iii_chat_server::people::JOIN_MS;
use serde_json::json;
use support::{Device, Hub, pair, people};

const MINUTE: i64 = 60_000;

fn notes(device: &Device) -> Vec<Note> {
    let mut notes = device.notes.lock().unwrap();
    std::iter::from_fn(|| notes.try_recv().ok()).collect()
}

fn see(device: &Device, name: &str) -> PersonView {
    view::person(&device.session.core(), name).unwrap()
}

/// Everybody looks around once, the server tells what is new, and they hear it. The server has a clock of its own, on
/// which some seconds are over each time.
async fn around(hub: &Hub, devices: &[&Device], now: i64) {
    static LATER: AtomicI64 = AtomicI64::new(0);
    for device in devices {
        device.session.follow_people(now).await.unwrap();
    }
    let later = LATER.fetch_add(JOIN_MS, Ordering::Relaxed) % (5 * MINUTE);
    hub.tell_of_people(now_ms() + later + JOIN_MS);
    for device in devices {
        device.hear().await;
    }
}

/// What the person keeps goes out, and their other machine hears it.
async fn synced(from: &Device, to: &Device) {
    let later = now_ms() + 2_000;
    from.session.personal().send(later).await.unwrap();
    to.hear().await;
}

fn busy(words: &str, until: Option<i64>) -> Option<PersonStatus> {
    Some(PersonStatus {
        emoji: "📅".into(),
        text: words.into(),
        until,
    })
}

async fn ana_twice_and_bia(hub: &Arc<Hub>) -> (Device, Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    let (bia, _) = hub.person("bia").await;
    for device in [&ana, &desktop, &bia] {
        device.session.sync().await.unwrap();
        device.hear().await;
    }
    (ana, desktop, bia)
}

#[tokio::test]
async fn a_person_is_active_while_any_of_their_machines_is_used() {
    let hub = Hub::new();
    let (ana, desktop, bia) = ana_twice_and_bia(&hub).await;
    let all = [&ana, &desktop, &bia];
    let now = now_ms();
    around(&hub, &all, now).await;
    assert!(!see(&bia, "ana").active_now, "nobody touched it yet");

    ana.session.used(Some("America/Sao_Paulo"), now).unwrap();
    // They see it of themselves before the server heard it.
    assert!(see(&ana, "ana").active_now);
    around(&hub, &all, now).await;
    for device in all {
        assert!(see(device, "ana").active_now, "{}", device.name);
        assert_eq!(see(device, "ana").zone.unwrap(), "America/Sao_Paulo");
        assert!(!see(device, "bia").active_now);
    }

    // Later at the other one, elsewhere. The first is left alone for ten minutes.
    let later = now + 5 * MINUTE;
    desktop.session.used(Some("Europe/Lisbon"), later).unwrap();
    around(&hub, &all, later).await;
    assert_eq!(see(&bia, "ana").zone.unwrap(), "Europe/Lisbon");
    let alone = now + USED_FOR_MS + 1;
    around(&hub, &all, alone).await;
    assert!(see(&bia, "ana").active_now, "the desktop is in use");
    let alone = later + USED_FOR_MS + 1;
    around(&hub, &all, alone).await;
    for device in all {
        let seen = device.session.core().seen("ana", alone);
        assert!(!seen.active, "{}", device.name);
    }

    // A machine that goes away without a word.
    let again = later + 2 * USED_FOR_MS;
    ana.session.used(None, again).unwrap();
    around(&hub, &all, again).await;
    assert!(see(&bia, "ana").active_now);
    ana.disconnect();
    around(&hub, &[&bia], again).await;
    assert!(!see(&bia, "ana").active_now);
    // Without the server nobody knows who is there, but they are at this one.
    let now = now_ms();
    ana.session.used(None, now).unwrap();
    assert!(see(&ana, "ana").active_now);
}

#[tokio::test]
async fn who_shows_themselves_as_away_is_away_on_every_machine() {
    let hub = Hub::new();
    let (ana, desktop, bia) = ana_twice_and_bia(&hub).await;
    let all = [&ana, &desktop, &bia];
    let now = now_ms();
    ana.session.used(None, now).unwrap();
    desktop.session.used(None, now).unwrap();
    around(&hub, &all, now).await;
    assert!(see(&bia, "ana").active_now);

    ana.session.set_prefs(|prefs| prefs.away = true).unwrap();
    assert!(!see(&ana, "ana").active_now);
    synced(&ana, &desktop).await;
    around(&hub, &all, now).await;
    for device in all {
        assert!(!see(device, "ana").active_now, "{}", device.name);
    }
    // Whatever they do, until they change it, from the other machine.
    ana.session.used(None, now + MINUTE).unwrap();
    around(&hub, &all, now + MINUTE).await;
    assert!(!see(&bia, "ana").active_now);
    desktop
        .session
        .set_prefs(|prefs| prefs.away = false)
        .unwrap();
    synced(&desktop, &ana).await;
    around(&hub, &all, now + MINUTE).await;
    assert!(see(&bia, "ana").active_now);
}

#[tokio::test]
async fn a_status_is_seen_by_the_team_until_it_is_over_and_moves_no_list() {
    let hub = Hub::new();
    let (ana, desktop, bia) = ana_twice_and_bia(&hub).await;
    let all = [&ana, &desktop, &bia];
    let now = now_ms();
    around(&hub, &all, now).await;
    let version = bia.session.core().version;
    for device in all {
        notes(device);
    }

    let until = now + 30 * MINUTE;
    set_status(&ana.session, busy("In a  meeting ", Some(until)))
        .await
        .unwrap();
    set_title(&ana.session, "Product designer").await.unwrap();
    around(&hub, &all, now).await;
    for device in all {
        let ana = see(device, "ana");
        assert_eq!(ana.status, busy("In a meeting", Some(until)));
        assert_eq!(ana.title.unwrap(), "Product designer");
        let mut told = notes(device);
        told.dedup();
        let of_ana = Note::People {
            people: vec!["ana".into()],
        };
        assert!(told.iter().all(|note| *note == of_ana), "{told:?}");
        assert!(!told.is_empty());
    }
    assert_eq!(bia.session.core().version, version);

    // Over by the clock alone, also while the server is away.
    bia.disconnect();
    notes(&bia);
    let over = |now: i64| bia.session.core().seen("ana", now).about.status.is_none();
    assert!(!over(until - 1) && over(until));
    bia.session.follow_people(until).await.unwrap();
    let told = notes(&bia);
    assert!(matches!(&told[..], [Note::People { .. }]), "{told:?}");

    // Another one meanwhile: who was away finds it.
    set_status(&ana.session, busy("Lunch", None)).await.unwrap();
    let bia = bia.restart(true);
    assert_eq!(see(&bia, "ana").status, None);
    bia.session.enter().await.unwrap();
    bia.session.follow_people(now).await.unwrap();
    assert_eq!(see(&bia, "ana").status, busy("Lunch", None));
    set_status(&desktop.session, None).await.unwrap();
    around(&hub, &[&ana, &desktop, &bia], now).await;
    assert_eq!(see(&bia, "ana").status, None);
    assert_eq!(see(&ana, "ana").status, None);

    for (status, code) in [
        (busy(&"x".repeat(101), None), "INVALID"),
        (busy("Lunch", Some(now - 1)), "INVALID"),
    ] {
        assert_eq!(
            set_status(&ana.session, status).await.unwrap_err().code,
            code
        );
    }
    let long = "x".repeat(101);
    assert_eq!(
        set_title(&ana.session, &long).await.unwrap_err().code,
        "INVALID"
    );
    // Words alone are a status, too.
    let words = PersonStatus {
        emoji: String::new(),
        text: "Lunch".into(),
        until: None,
    };
    set_status(&ana.session, Some(words)).await.unwrap();
    assert_eq!(see(&ana, "ana").status.unwrap().emoji, "💬");
    ana.disconnect();
    let offline = set_status(&ana.session, None).await.unwrap_err();
    assert_eq!(offline.code, "OFFLINE");
}

#[tokio::test]
async fn an_older_server_is_asked_nothing_of_it() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    ana.session.set_features(&["unknown".into()]).unwrap();
    let now = now_ms();
    ana.session.used(Some("Europe/Lisbon"), now).unwrap();
    ana.session.follow_people(now).await.unwrap();
    assert_eq!(hub.tell_of_people(now + JOIN_MS), 0);
    let refused = set_status(&ana.session, busy("Lunch", None)).await;
    assert_eq!(refused.unwrap_err().code, "SERVER_OLD");
    // One's own pause needs no server.
    let until = now + MINUTE;
    ana.session
        .set_prefs(|prefs| prefs.paused_until = Some(until))
        .unwrap();
    assert_eq!(see(&ana, "ana").paused_until, Some(until));
}

#[tokio::test]
async fn others_see_a_pause_whichever_machine_it_was_set_or_ended_on() {
    let hub = Hub::new();
    let (ana, desktop, bia) = ana_twice_and_bia(&hub).await;
    let all = [&ana, &desktop, &bia];
    let now = now_ms();
    around(&hub, &all, now).await;
    assert!(!see(&bia, "ana").paused);

    // Set without the server, it holds here, and the others see it when the machine is back.
    let until = now + 30 * MINUTE;
    ana.disconnect();
    ana.session
        .set_prefs(|prefs| prefs.paused_until = Some(until))
        .unwrap();
    assert!(see(&ana, "ana").paused);
    around(&hub, &[&desktop, &bia], now).await;
    assert!(!see(&bia, "ana").paused);
    ana.connect();
    ana.session.enter().await.unwrap();
    ana.session.follow_people(now).await.unwrap();
    // The other machine hears from the server that the person paused before it hears it from the person, and does not
    // take it back.
    hub.tell_of_people(now_ms() + 10 * MINUTE);
    for device in [&desktop, &bia] {
        device.hear().await;
        device.session.follow_people(now).await.unwrap();
    }
    hub.tell_of_people(now_ms() + 11 * MINUTE);
    bia.hear().await;
    assert_eq!(see(&bia, "ana").paused_until, Some(until));
    synced(&ana, &desktop).await;
    assert!(see(&desktop, "ana").paused);

    // Ended on the other one.
    desktop
        .session
        .set_prefs(|prefs| prefs.paused_until = None)
        .unwrap();
    synced(&desktop, &ana).await;
    around(&hub, &all, now).await;
    for device in all {
        assert!(!see(device, "ana").paused, "{}", device.name);
    }
    // The server knows of the pause, and not of the hours, the words or the level.
    ana.session
        .set_prefs(|prefs| {
            prefs.keywords = vec!["a rare word".into()];
            prefs.level = Some(Level::Nothing);
        })
        .unwrap();
    synced(&ana, &desktop).await;
    assert!(!hub.holds("a rare word"));
}

/// What a person is told of what came in since the last time, by its words.
fn told(device: &Device) -> Vec<String> {
    let arrived = notes(device).into_iter().filter_map(|note| match note {
        Note::Arrived { ids } => Some(ids),
        _ => None,
    });
    let ids: Vec<String> = arrived.flatten().collect();
    let events = view::news(&device.session.core(), &ids, 0).unwrap();
    let events = events.into_iter().map(|event| json!(event));
    events
        .map(|event| event["message"]["text"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_person_is_told_of_what_they_want_and_the_rest_still_counts() {
    let hub = Hub::new();
    let (ana, desktop, bia) = ana_twice_and_bia(&hub).await;
    let general = ana.general();
    let direct = bia.session.open_direct(&people(&["ana"])).await.unwrap();
    let hear = async |device: &Device| {
        device.hear().await;
        told(device)
    };
    let say = async |words: &str| {
        bia.say(&general, words).await;
    };
    ana.hear().await;
    notes(&ana);

    say("plain").await;
    bia.say_in(&general, "named", None, &["ana"]).await;
    bia.say_in(&general, "all", None, &["*"]).await;
    let here = |words: &str| {
        Content::Text(Text {
            here: true,
            text: words.into(),
            mentions: vec!["*".into()],
            ..Text::default()
        })
    };
    bia.send(&general, here("nobody is here")).await;
    bia.say(&direct, "direct").await;
    assert_eq!(hear(&ana).await, ["named", "all", "direct"]);
    ana.session.used(None, now_ms()).unwrap();
    bia.send(&general, here("they are here")).await;
    assert_eq!(hear(&ana).await, ["they are here"]);

    // A thread they are in, and one they are not.
    let own = ana.say(&general, "mine").await;
    let theirs = bia.say(&general, "theirs").await;
    bia.say_in(&general, "to me", Some(&own), &[]).await;
    bia.say_in(&general, "to nobody", Some(&theirs), &[]).await;
    assert_eq!(hear(&ana).await, ["to me"]);

    // A word of theirs, not inside another and not in code.
    let words = vec!["pay".to_owned()];
    ana.session
        .set_prefs(|prefs| prefs.keywords = words)
        .unwrap();
    say("When do they PAY?").await;
    say("a payment, `pay` and\n```\npay\n```").await;
    assert_eq!(hear(&ana).await, ["When do they PAY?"]);

    // The level of the one conversation, and on the other machine the same.
    let level = |level: Option<Level>| {
        let key = format!("{LEVEL}{general}");
        let level = level.map(|level| json!(level));
        ana.session.personal().set(&key, level).unwrap();
    };
    level(Some(Level::All));
    synced(&ana, &desktop).await;
    notes(&desktop);
    say("everything").await;
    assert_eq!(hear(&ana).await, ["everything"]);
    assert_eq!(hear(&desktop).await, ["everything"]);
    level(Some(Level::Nothing));
    let (_, mentions) = ana.unread(&general);
    bia.say_in(&general, "named again", None, &["ana"]).await;
    assert!(hear(&ana).await.is_empty(), "nothing is nothing");
    assert_eq!(ana.unread(&general).1, mentions + 1, "it still counts");
    level(None);

    // A mute lets a mention through, and what is muted does not count.
    ana.session.mute(&general, true).await.unwrap();
    say("they pay").await;
    bia.say_in(&general, "but you", None, &["ana"]).await;
    assert_eq!(hear(&ana).await, ["but you"]);
    ana.session.mute(&general, false).await.unwrap();

    // Paused, then again.
    let pause = |until| ana.session.set_prefs(|prefs| prefs.paused_until = until);
    pause(Some(now_ms() + MINUTE)).unwrap();
    let before = ana.unread(&direct).0;
    bia.say(&direct, "psst").await;
    assert!(hear(&ana).await.is_empty());
    assert_eq!(ana.unread(&direct).0, before + 1, "it counts in the list");
    pause(None).unwrap();
    bia.say(&direct, "back?").await;
    assert_eq!(hear(&ana).await, ["back?"]);

    // Quiet every hour of every day, and not any more.
    let quiet = |off| {
        let quiet = Quiet {
            days: (1..=7).collect(),
            from: "00:00".into(),
            to: "00:00".into(),
            zone: "Europe/Lisbon".into(),
            off,
        };
        ana.session.set_prefs(|prefs| prefs.quiet = Some(quiet))
    };
    quiet(false).unwrap();
    bia.say(&direct, "at night").await;
    assert!(hear(&ana).await.is_empty());
    quiet(true).unwrap();
    bia.say(&direct, "in the morning").await;
    assert_eq!(hear(&ana).await, ["in the morning"]);

    // Nothing of one's own, not from the other machine either, and not of what happened.
    desktop.say(&general, "me again").await;
    let hidden = text("me too", None, vec![], people(&["ana"]), false);
    desktop.send(&general, hidden).await;
    let topic = Op::Topic {
        topic: "Friday".into(),
    };
    bia.session
        .change_conversation(&general, topic)
        .await
        .unwrap();
    assert!(hear(&ana).await.is_empty());
}

#[tokio::test]
async fn what_another_version_wrote_as_preferences_is_as_if_nothing_was_set() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let personal = ana.session.personal();
    personal.set(PREFS, Some(json!("later"))).unwrap();
    let strange = json!({ "days": [0, 9], "from": "late", "to": "", "zone": "Mars", "more": 1 });
    let direct = bia.session.open_direct(&people(&["ana"])).await.unwrap();
    ana.hear().await;
    notes(&ana);
    bia.say(&direct, "one").await;
    ana.hear().await;
    assert_eq!(told(&ana), ["one"]);
    personal
        .set(PREFS, Some(json!({ "quiet": strange, "later": true })))
        .unwrap();
    bia.say(&direct, "two").await;
    ana.hear().await;
    assert_eq!(told(&ana), ["two"]);
}
