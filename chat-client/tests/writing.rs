//! What was begun and not sent, and what goes out by itself at a time.

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use iii_chat_client::drafts::{self, DraftView};
use iii_chat_client::now_ms;
use iii_chat_client::personal::{LATER, Later};
use iii_chat_client::schedule::{self, NewLater, Scheduled};
use iii_chat_client::session::Stage;
use iii_chat_client::store::{Item, Outgoing};
use iii_chat_client::when::Clock;
use iii_chat_protocol::api::Member;
use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::{Content, Text};
use support::{Device, Hub, pair, people};

const HOUR: i64 = 60 * 60 * 1000;

/// What was changed goes to the person's other machine.
async fn agree(one: &Device, other: &Device) {
    let soon = now_ms() + 2_000;
    one.session.personal().send(soon).await.unwrap();
    other.hear().await;
}

async fn two_machines(hub: &Arc<Hub>) -> (Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    desktop.hear().await;
    (ana, desktop)
}

fn begun(device: &Device) -> Vec<DraftView> {
    drafts::list(&device.session.core()).unwrap()
}

fn waits(device: &Device) -> Vec<Scheduled> {
    let clock = Clock::new(device.session.now(), "America/Sao_Paulo", false).unwrap();
    schedule::list(&device.session.core(), &clock).unwrap()
}

fn problem(device: &Device) -> String {
    waits(device)[0].problem.clone().unwrap()
}

/// A message whose time was `ago`, as the person chose it before that.
fn was_for(device: &Device, conversation: &str, text: &str, ago: i64) -> String {
    let id = uuid();
    let later = Later {
        conversation: conversation.into(),
        text: text.into(),
        at: now_ms() - ago,
        ..Later::default()
    };
    let key = format!("{LATER}{id}");
    device.session.personal().put(&key, &later).unwrap();
    id
}

fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn at(conversation: &str, text: &str, at: i64) -> NewLater {
    NewLater {
        conversation: conversation.into(),
        text: text.into(),
        at,
        ..NewLater::default()
    }
}

#[tokio::test]
async fn a_draft_is_on_every_machine_until_it_is_sent() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let root = ana.say(&general, "which build?").await;
    ana.session
        .set_draft(&general, None, "Olá, começamos com")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(3)).await;
    ana.session
        .set_draft(&general, Some(&root), "the last")
        .unwrap();
    agree(&ana, &desktop).await;
    let shown = begun(&desktop);
    let texts: Vec<_> = shown.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(texts, ["the last", "Olá, começamos com"]);
    assert_eq!(shown[0].place.thread.as_deref(), Some(root.as_str()));
    assert_eq!(shown[1].place.title, "general");
    assert!(!hub.holds("começamos"));

    // The same text again is nothing to tell anybody.
    let before = shown[1].at;
    tokio::time::sleep(Duration::from_millis(3)).await;
    desktop
        .session
        .set_draft(&general, None, "Olá, começamos com")
        .unwrap();
    assert_eq!(begun(&desktop)[1].at, before);

    // Written on without the server, it is there after a restart, and on the other machine once the server is back.
    desktop.disconnect();
    let text = "Olá, começamos com o plano";
    desktop.session.set_draft(&general, None, text).unwrap();
    let desktop = desktop.restart(false);
    assert_eq!(begun(&desktop)[0].text, text);
    desktop.connect();
    desktop.session.enter().await.unwrap();
    agree(&desktop, &ana).await;
    assert_eq!(begun(&ana)[0].text, text);

    ana.session.set_draft(&general, None, " \n").unwrap();
    agree(&ana, &desktop).await;
    assert_eq!(begun(&desktop).len(), 1);
}

#[tokio::test]
async fn what_is_sent_takes_only_its_own_draft_away() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    ana.hear().await;
    let general = ana.general();
    let session = &ana.session;
    let kept = |thread: Option<&str>| session.draft(&general, thread).unwrap();
    // The phone and the computer have other words in the same place: the last ones are kept.
    session
        .set_draft(&general, None, "of the computer")
        .unwrap();
    session.draft_went(&general, None, "of the phone").unwrap();
    assert_eq!(kept(None), "of the computer");
    session
        .draft_went(&general, Some("m"), "of the computer")
        .unwrap();
    assert_eq!(kept(None), "of the computer");
    // It was kept at a pause, and written on before it went.
    session
        .draft_went(&general, None, " of the computer, at last\n")
        .unwrap();
    assert_eq!(kept(None), "");
}

#[tokio::test]
async fn a_draft_of_a_channel_the_person_is_out_of_is_still_theirs() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let board = ana
        .session
        .create_channel("board", "", true, &people(&["bia"]))
        .await
        .unwrap();
    bia.hear().await;
    bia.session.set_draft(&board, None, "numbers").unwrap();
    assert!(!begun(&bia)[0].gone);
    let out = Op::Remove {
        person: "bia".into(),
    };
    ana.session.change_conversation(&board, out).await.unwrap();
    bia.hear().await;
    let left = begun(&bia);
    assert_eq!((left[0].text.as_str(), left[0].gone), ("numbers", true));
    assert_eq!(left[0].place.title, "board");
    bia.session.set_draft(&board, None, "").unwrap();
    assert!(begun(&bia).is_empty());
}

#[tokio::test]
async fn two_machines_that_are_on_send_it_once() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    desktop.hear().await;
    // In this order: the server keeps what is said in an open channel as it is.
    for conversation in [direct, ana.general()] {
        let soon = ana.session.now() + 30;
        let id = ana
            .session
            .send_at(at(&conversation, "Good morning!", soon))
            .unwrap();
        // Before its time it goes nowhere.
        ana.session.send_due().await.unwrap();
        assert_eq!((waits(&ana).len(), ana.said(&conversation).len()), (1, 0));
        agree(&ana, &desktop).await;
        assert_eq!(waits(&desktop)[0].id, id);
        assert!(!hub.holds("Good morning") && bia.said(&conversation).is_empty());

        tokio::time::sleep(Duration::from_millis(40)).await;
        let (one, other) = tokio::join!(ana.session.send_due(), desktop.session.send_due());
        one.unwrap();
        other.unwrap();
        for device in [&ana, &desktop, &bia] {
            device.hear().await;
        }
        agree(&ana, &desktop).await;
        agree(&desktop, &ana).await;
        for device in [&ana, &desktop, &bia] {
            assert_eq!(device.said(&conversation), ["ana: Good morning!"]);
            assert!(device.messages(&conversation).iter().any(|m| m.id == id));
            assert!(waits(device).is_empty());
        }
    }
}

#[tokio::test]
async fn late_it_goes_within_a_day_and_not_after() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    was_for(&ana, &general, "yesterday's lunch", 25 * HOUR);
    was_for(&ana, &general, "this night", 9 * HOUR);
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: this night"]);
    let left = waits(&ana);
    assert_eq!(left.len(), 1);
    let expected = format!(
        "Not sent: no machine of yours was on {}.",
        left[0].words.as_str()
    );
    assert_eq!(left[0].problem.as_ref(), Some(&expected));

    // The person says what becomes of it: now, or at another time.
    let passed = ana.session.change_later(&left[0].id, None, Some(1), false);
    assert_eq!(passed.unwrap_err().message, "That time has passed.");
    ana.session.send_later_now(&left[0].id).await.unwrap();
    assert_eq!(
        ana.said(&general),
        ["ana: this night", "ana: yesterday's lunch"]
    );
    assert!(waits(&ana).is_empty());
}

#[tokio::test]
async fn it_stays_with_the_reason_when_nothing_can_be_written_there() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let make = async |name: &str, private| {
        let with = people(&["bia"]);
        let made = ana.session.create_channel(name, "", private, &with).await;
        made.unwrap()
    };
    let (archived, left, board) = (
        make("old", false).await,
        make("left", false).await,
        make("board", true).await,
    );
    desktop.hear().await;
    let change = async |id: &str, op| ana.session.change_conversation(id, op).await.unwrap();
    change(&archived, Op::Archive).await;
    was_for(&ana, &archived, "to the archive", 1);
    ana.session.send_due().await.unwrap();
    assert_eq!(problem(&ana), "Not sent: this channel is archived.");
    // It says so on every machine, and none tries by itself again, also once it could.
    agree(&ana, &desktop).await;
    assert_eq!(problem(&desktop), "Not sent: this channel is archived.");
    change(&archived, Op::Restore).await;
    desktop.hear().await;
    desktop.session.send_due().await.unwrap();
    ana.session.send_due().await.unwrap();
    assert!(ana.said(&archived).is_empty());
    let id = waits(&ana)[0].id.clone();
    let soon = ana.session.now() + 20;
    ana.session
        .change_later(&id, Some("again"), Some(soon), true)
        .unwrap();
    assert_eq!(waits(&ana)[0].problem, None);
    tokio::time::sleep(Duration::from_millis(30)).await;
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&archived), ["ana: again"]);
    // An agent wrote these words, over the person's.
    assert!(ana.messages(&archived).last().unwrap().agent);

    for (id, reason) in [
        (&left, "Not sent: join the channel to write in it."),
        (
            &board,
            "Not sent: there is no such conversation, or you are not in it.",
        ),
    ] {
        change(id, Op::Leave).await;
        let id = was_for(&ana, id, "to nobody", 1);
        ana.session.send_due().await.unwrap();
        assert_eq!(problem(&ana), reason);
        assert_eq!(waits(&ana)[0].place.as_ref().unwrap().thread, None);
        assert!(ana.session.core().store.outbox().unwrap().is_empty());
        assert!(ana.session.send_later_now(&id).await.is_err());
        ana.session.drop_later(&id).unwrap();
        assert!(waits(&ana).is_empty());
    }

    // This machine has not heard yet what the server knows: what it refuses comes back here, too.
    let late = make("late", false).await;
    bia.hear().await;
    was_for(&ana, &late, "too late", 1);
    bia.session
        .change_conversation(&late, Op::Archive)
        .await
        .unwrap();
    ana.session.send_due().await.unwrap();
    assert_eq!(problem(&ana), "Not sent: this channel is archived.");
    assert!(ana.session.core().store.outbox().unwrap().is_empty());
}

#[tokio::test]
async fn what_changed_meanwhile_counts() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let soon = || ana.session.now() + 20;
    let id = ana
        .session
        .send_at(at(&general, "@bia and @caio, @here", soon()))
        .unwrap();
    // Caio leaves the team.
    let member = |name: &str| Member {
        name: name.into(),
        display_name: name.into(),
        active: name != "caio",
        ..Member::default()
        joined_at: None,
    };
    let team = ["ana", "bia", "caio", "dani"].map(member).to_vec();
    hub.service.set_team(team).unwrap();
    ana.session.sync().await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    ana.session.send_due().await.unwrap();
    bia.hear().await;
    let sent = bia.messages(&general);
    let sent = sent.iter().find(|m| m.id == id).unwrap();
    assert_eq!(sent.mentions, ["bia", "*"]);
    assert!(sent.more.here);

    // Another text names others.
    let id = ana.session.send_at(at(&general, "@bia", soon())).unwrap();
    ana.session
        .change_later(&id, Some("@dani and @channel, @here"), None, false)
        .unwrap();
    ana.session.send_later_now(&id).await.unwrap();
    let sent = ana.messages(&general);
    let sent = sent.iter().find(|m| m.id == id).unwrap();
    assert_eq!(
        (sent.mentions.clone(), sent.more.here),
        (people(&["dani", "*"]), false)
    );
}

#[tokio::test]
async fn without_the_server_it_waits_and_goes_once_it_is_back() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let soon = ana.session.now() + 20;
    ana.session.send_at(at(&general, "one", soon)).unwrap();
    ana.disconnect();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(ana.session.send_due().await.is_err());
    // Its place in the list stays until the server has it.
    let ana = ana.restart(true);
    assert_eq!((waits(&ana).len(), ana.said(&general).len()), (1, 0));
    assert_eq!(ana.session.enter().await.unwrap(), Stage::Ready);
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: one"]);
    assert!(waits(&ana).is_empty());
}

#[tokio::test]
async fn the_clock_of_the_server_counts() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    // This machine's clock is two hours behind.
    hub.ahead.store(2 * HOUR, Ordering::Relaxed);
    ana.session.sync().await.unwrap();
    let passed = ana
        .session
        .send_at(at(&general, "x", now_ms() + HOUR))
        .unwrap_err();
    assert_eq!(passed.message, "That time has passed.");
    let later = at(&general, "at three", now_ms() + 3 * HOUR);
    ana.session.send_at(later).unwrap();
    ana.session.send_due().await.unwrap();
    assert!(ana.said(&general).is_empty());
    hub.ahead.store(3 * HOUR + 10, Ordering::Relaxed);
    ana.session.sync().await.unwrap();
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: at three"]);
}

#[tokio::test]
async fn what_can_not_be_sent_later_is_said_at_once() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let now = ana.session.now();
    let refused = |new: NewLater| ana.session.send_at(new).unwrap_err().message;
    assert_eq!(refused(at(&general, "x", now)), "That time has passed.");
    assert_eq!(
        refused(at(&general, "x", now + 400 * 24 * HOUR)),
        "A message can wait for up to a year."
    );
    assert_eq!(
        refused(at(&general, " ", now + HOUR)),
        "Write something first."
    );
    assert!(waits(&ana).is_empty());
    let gone = ana.session.change_later(&uuid(), Some("x"), None, false);
    assert_eq!(gone.unwrap_err().code, "NOT_FOUND");
}

/// Makes one that is due while the connection goes: it was tried, and the server never got it.
async fn cut(ana: &Device, conversation: &str, words: &str) -> String {
    let soon = ana.session.now() + 20;
    let id = ana.session.send_at(at(conversation, words, soon)).unwrap();
    ana.disconnect();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(ana.session.send_due().await.is_err());
    id
}

/// The machine is on again, and has the server.
async fn back(ana: Device) -> Device {
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    ana.session.send_waiting().await.unwrap();
    ana.session.send_due().await.unwrap();
    ana
}

#[tokio::test]
async fn after_a_cut_it_goes_as_the_person_left_it() {
    type Change = fn(&Device, &str);
    let cases: [(&str, Change, &[&str]); 4] = [
        ("nothing", |_, _| {}, &["ana: first words"]),
        (
            "deleted",
            |ana, id| ana.session.drop_later(id).unwrap(),
            &[],
        ),
        (
            "other words",
            |ana, id| {
                let change = ana
                    .session
                    .change_later(id, Some("other words"), None, false);
                change.unwrap();
            },
            &["ana: other words"],
        ),
        (
            "another time",
            |ana, id| {
                let at = ana.session.now() + HOUR;
                let change = ana.session.change_later(id, None, Some(at), false);
                change.unwrap();
            },
            &[],
        ),
    ];
    for (name, change, said) in cases {
        let hub = Hub::new();
        let (ana, _) = hub.person("ana").await;
        let general = ana.general();
        let id = cut(&ana, &general, "first words").await;
        // It is among those that wait for their time, and there alone.
        assert!(ana.session.core().store.outbox().unwrap().is_empty());
        change(&ana, &id);
        let ana = back(ana).await;
        assert_eq!(ana.said(&general), said, "{name}");
    }
}

#[tokio::test]
async fn deleted_on_another_machine_it_does_not_go_from_the_one_that_was_cut_off() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let soon = ana.session.now() + 200;
    let id = ana.session.send_at(at(&general, "no", soon)).unwrap();
    agree(&ana, &desktop).await;
    ana.disconnect();
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert!(ana.session.send_due().await.is_err());
    // As if the worker had stopped while it was on its way.
    let later: Later = ana
        .session
        .core()
        .store
        .personal_as(&format!("{LATER}{id}"))
        .unwrap()
        .unwrap();
    let content = Content::Text(Text {
        text: later.text,
        ..Text::default()
    });
    let out = Outgoing {
        id: id.clone(),
        conversation: general.clone(),
        item: Item::Content { content },
        at: soon,
        error: None,
    };
    ana.session.core().store.queue(&out).unwrap();
    desktop.session.drop_later(&id).unwrap();
    desktop
        .session
        .personal()
        .send(now_ms() + 2_000)
        .await
        .unwrap();
    let ana = back(ana).await;
    assert!(ana.said(&general).is_empty() && waits(&ana).is_empty());
}
