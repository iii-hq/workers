//! What a person keeps for themselves: on every machine of theirs, and seen by nobody else.

mod support;

use std::sync::Arc;

use iii_chat_client::now_ms;
use iii_chat_client::personal::{
    DRAFT, LATER, LEVEL, Later, Level, SAVED, SECTION, STAR, Saved, Section,
};
use iii_chat_client::session::{Note, Remote};
use iii_chat_client::view;
use iii_chat_protocol::api::APPEND;
use iii_chat_protocol::conversation::direct_id;
use iii_chat_protocol::entry::{Body, Content, Entry, MAX_TEXT};
use serde_json::{Value, json};
use support::{Device, Hub, pair, people};

/// The one second within which changes are joined is over.
async fn send(device: &Device) {
    device
        .session
        .personal()
        .send(now_ms() + 2_000)
        .await
        .unwrap();
}

fn set(device: &Device, key: &str, value: Value) {
    device.session.personal().set(key, Some(value)).unwrap();
}

fn get(device: &Device, key: &str) -> Option<Value> {
    device.session.personal().get(key).unwrap()
}

fn notes(device: &Device) -> Vec<Note> {
    let mut notes = device.notes.lock().unwrap();
    std::iter::from_fn(|| notes.try_recv().ok()).collect()
}

fn titles(device: &Device) -> Vec<String> {
    let all = view::conversations(&device.session.core()).unwrap();
    all.into_iter().map(|c| c.title).collect()
}

async fn two_machines(hub: &Arc<Hub>) -> (Device, Device, String) {
    let (ana, code) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    desktop.hear().await;
    (ana, desktop, code)
}

#[tokio::test]
async fn a_change_is_here_at_once_and_on_the_other_machine_and_nowhere_else() {
    let hub = Hub::new();
    let (ana, desktop, code) = two_machines(&hub).await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let star = format!("{STAR}{general}");
    notes(&ana);
    notes(&desktop);
    set(&ana, &star, json!(true));
    set(&ana, "prefs", json!({ "keywords": ["a rare word"] }));
    assert_eq!(get(&ana, &star), Some(json!(true)));
    let told = |device: &Device| {
        let notes = notes(device).into_iter();
        let keys = notes.filter_map(|note| match note {
            Note::Personal { keys } => Some(keys),
            _ => None,
        });
        keys.flatten().collect::<Vec<_>>()
    };
    assert_eq!(told(&ana), [star.as_str(), "prefs"]);
    // The same again is no change.
    set(&ana, &star, json!(true));
    assert_eq!(told(&ana), Vec::<String>::new());

    send(&ana).await;
    desktop.hear().await;
    bia.hear().await;
    assert_eq!(get(&desktop, &star), Some(json!(true)));
    // Both changed in the same moment: either is the first.
    let mut heard = told(&desktop);
    heard.sort();
    assert_eq!(heard, ["prefs", star.as_str()]);
    // It was so here before it was numbered.
    assert_eq!(told(&ana), Vec::<String>::new());
    assert!(!hub.holds("a rare word") && !hub.holds(&star));

    // It is no message, and the conversation it is in is in no list.
    let own = direct_id(["ana"]);
    for device in [&ana, &desktop] {
        assert_eq!(titles(device), ["general"]);
        assert!(device.messages(&own).iter().all(|m| m.change.is_some()));
        assert_eq!(device.unread(&own), (0, 0));
        let core = device.session.core();
        assert!(core.store.last(&own).unwrap().is_none());
        assert_eq!(core.store.locked(&own).unwrap(), 0);
        let found = core.store.search("rare", None, None, 10).unwrap();
        assert!(found.is_empty());
        assert!(view::threads(&core, 10).unwrap().is_empty());
    }
    assert!(bia.session.conversation(&own).is_err());
    assert_eq!(get(&bia, &star), None);

    // The recovery code brings it back.
    let new = hub.device("ana", "new");
    new.session.enter().await.unwrap();
    new.session.recover(&code).await.unwrap();
    assert_eq!(get(&new, &star), Some(json!(true)));
    assert_eq!(titles(&new), ["general"]);

    // Until the person opens it, or writes in it on any machine.
    let opened = ana.session.open_direct(&[]).await.unwrap();
    assert_eq!(opened, own);
    ana.session.note_opened(&own).unwrap();
    assert_eq!(titles(&ana), ["general", "Notes to yourself"]);
    ana.say(&own, "buy milk").await;
    desktop.hear().await;
    assert_eq!(titles(&desktop), ["general", "Notes to yourself"]);
    let at = |device: &Device| {
        let core = device.session.core();
        let talk = core.store.talk(&own).unwrap().unwrap();
        view::conversation(&core, &talk).unwrap().unwrap().at
    };
    let before = at(&desktop);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    set(&ana, &star, json!(false));
    send(&ana).await;
    desktop.hear().await;
    assert_eq!(get(&desktop, &star), Some(json!(false)));
    assert_eq!((at(&desktop), desktop.unread(&own)), (before, (0, 0)));
}

/// The pages read no list again for it, and the server's state is no other.
#[tokio::test]
async fn a_change_moves_no_list() {
    let hub = Hub::new();
    let (ana, desktop, _) = two_machines(&hub).await;
    set(&ana, "prefs", json!(1));
    send(&ana).await;
    for device in [&ana, &desktop] {
        device.hear().await;
        notes(device);
    }
    let version = |device: &Device| device.session.core().version;
    let before = version(&desktop);
    set(&ana, "prefs", json!(2));
    send(&ana).await;
    desktop.hear().await;
    desktop.session.sync().await.unwrap();
    assert_eq!(version(&desktop), before);
    for device in [&ana, &desktop] {
        let notes = notes(device);
        assert_eq!(
            notes,
            [Note::Personal {
                keys: vec!["prefs".into()]
            }]
        );
    }
}

#[tokio::test]
async fn the_last_change_counts_and_ones_own_until_then() {
    let hub = Hub::new();
    let (ana, desktop, _) = two_machines(&hub).await;
    // Both at once, for the first time: the conversation is made twice, and is one.
    set(&ana, "prefs", json!("laptop"));
    set(&desktop, "prefs", json!("desktop"));
    tokio::join!(send(&ana), send(&desktop));
    ana.hear().await;
    desktop.hear().await;
    let agreed = get(&ana, "prefs");
    assert!(agreed.is_some());
    assert_eq!(get(&desktop, "prefs"), agreed);

    // One that is away keeps its own until it is numbered, which makes it the last.
    desktop.disconnect();
    set(&desktop, "prefs", json!("away"));
    set(&ana, "prefs", json!("meanwhile"));
    send(&ana).await;
    ana.hear().await;
    let desktop = desktop.restart(false);
    assert_eq!(get(&desktop, "prefs"), Some(json!("away")));
    desktop.connect();
    desktop.session.enter().await.unwrap();
    // It heard of the other one, and still means its own.
    desktop.session.personal().send(now_ms()).await.unwrap();
    assert_eq!(get(&desktop, "prefs"), Some(json!("away")));
    send(&desktop).await;
    ana.hear().await;
    assert_eq!(get(&ana, "prefs"), Some(json!("away")));

    // Taken away is a change like any other.
    ana.session.personal().set("prefs", None).unwrap();
    assert_eq!(get(&ana, "prefs"), None);
    send(&ana).await;
    desktop.hear().await;
    assert_eq!(get(&desktop, "prefs"), None);
    assert!(desktop.session.personal().list("").unwrap().is_empty());
}

/// How many entries with something of the person's own a server has, and how many of them say something.
fn kept(hub: &Hub) -> (u64, u64) {
    let db = rusqlite::Connection::open(hub.folder.path().join("server/chat.db")).unwrap();
    let own = direct_id(["ana"]);
    let sql = "SELECT count(*), count(payload) FROM entries WHERE conversation = ?1 AND NOT is_op";
    db.query_row(sql, [own], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

#[tokio::test]
async fn fast_changes_go_out_as_one_and_old_ones_are_deleted() {
    let hub = Hub::new();
    let (ana, desktop, _) = two_machines(&hub).await;
    for n in 0..50 {
        set(&ana, "draft:c_1", json!(n));
    }
    ana.session.personal().send(now_ms()).await.unwrap();
    assert_eq!(kept(&hub), (0, 0), "it waits for more");
    send(&ana).await;
    assert_eq!(kept(&hub), (1, 1));

    for n in 100..119 {
        set(&ana, "draft:c_1", json!(n));
        send(&ana).await;
    }
    assert_eq!(kept(&hub).1, 20);
    set(&ana, "draft:c_1", json!("last"));
    send(&ana).await;
    // The last one, and the one that deleted the twenty before it.
    assert_eq!(kept(&hub), (22, 2));
    desktop.hear().await;
    assert_eq!(get(&desktop, "draft:c_1"), Some(json!("last")));
    let own = direct_id(["ana"]);
    assert_eq!(desktop.session.core().store.locked(&own).unwrap(), 0);
    // Only the machine that wrote the later one deletes the one before.
    desktop
        .session
        .personal()
        .send(now_ms() + 3_600_000)
        .await
        .unwrap();
    assert_eq!(kept(&hub), (22, 2));
    // A machine that comes later has the last one alone.
    let new = hub.device("ana", "new");
    pair(&new, &ana).await;
    assert_eq!(get(&new, "draft:c_1"), Some(json!("last")));
    assert_eq!(titles(&new), ["general"]);
    // A few wait for ten minutes at most.
    ana.hear().await;
    set(&ana, "draft:c_1", json!("really"));
    send(&ana).await;
    assert_eq!(kept(&hub).1, 3);
    ana.session
        .personal()
        .send(now_ms() + 700_000)
        .await
        .unwrap();
    assert_eq!(kept(&hub).1, 3, "one more was deleted, and one says so");
}

#[tokio::test]
async fn the_views_show_it() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let message = ana.say(&general, "later").await;
    let own = ana.session.personal();
    let now = |ana: &Device| {
        let core = ana.session.core();
        let all = view::conversations(&core).unwrap();
        all.into_iter().find(|c| c.id == general).unwrap()
    };
    let plain = now(&ana);
    assert_eq!(
        (plain.starred, plain.draft, plain.level),
        (false, false, None)
    );

    own.put(&format!("{STAR}{general}"), &true).unwrap();
    own.put(&format!("{LEVEL}{general}"), &Level::Mentions)
        .unwrap();
    own.put(
        &format!("{DRAFT}{general}:{message}"),
        &json!({ "text": "hm" }),
    )
    .unwrap();
    let section = |name: &str, order, conversations: &[&String]| Section {
        name: name.into(),
        order,
        conversations: conversations.iter().map(ToString::to_string).collect(),
    };
    own.put(&format!("{SECTION}b"), &section("Work", 1, &[&general]))
        .unwrap();
    own.put(&format!("{SECTION}a"), &section("Empty", 2, &[]))
        .unwrap();
    let saved = Saved {
        conversation: general.clone(),
        at: 1,
        done: false,
    };
    let key = format!("{SAVED}{message}");
    own.put(&key, &saved).unwrap();

    let shown = now(&ana);
    assert_eq!((shown.starred, shown.draft), (true, true));
    assert_eq!(shown.level, Some(Level::Mentions));
    assert_eq!(shown.section.as_deref(), Some("b"));
    let sections = view::sections(&ana.session.core()).unwrap();
    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Work", "Empty"]);
    let is_saved = |device: &Device| {
        let core = device.session.core();
        view::one(&core, &general, &message).unwrap().unwrap().saved
    };
    assert!(is_saved(&ana));
    bia.hear().await;
    assert!(!is_saved(&bia));
    own.put(
        &key,
        &Saved {
            done: true,
            ..saved
        },
    )
    .unwrap();
    assert!(!is_saved(&ana));

    // What another version wrote in another shape is as if it were not there.
    set(&ana, &format!("{LEVEL}{general}"), json!("loud"));
    assert_eq!(now(&ana).level, None);
}

#[tokio::test]
async fn it_has_bounds_and_takes_only_what_the_person_wrote() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let own = ana.session.personal();
    // A draft as long as a message can be, in the longest letters.
    own.set("draft:c_1", Some(json!("\u{1f980}".repeat(MAX_TEXT))))
        .unwrap();
    assert!(own.set("a key", Some(json!(1))).is_err());
    assert!(own.set("big", Some(json!("x".repeat(70_000)))).is_err());

    // Bia writes one in a conversation of both: it is no place for it.
    let direct = bia.session.open_direct(&people(&["ana"])).await.unwrap();
    ana.hear().await;
    let content = Content::Personal {
        key: "prefs".into(),
        value: Some(json!("of bia")),
    };
    let refused = bia.session.queue(
        &direct,
        iii_chat_client::store::Item::Content {
            content: content.clone(),
        },
    );
    assert!(refused.is_err());
    let conversation = bia.session.conversation(&direct).unwrap();
    let signed = {
        let core = bia.session.core();
        let (epoch, key) = core.current_key(&conversation).unwrap().ok().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        core.author(&direct, &id, now_ms())
            .content(conversation.kind, Some((epoch, &key)), &content)
            .unwrap()
    };
    assert!(matches!(
        signed.read::<Entry>().unwrap().body,
        Body::Sealed { .. }
    ));
    let entry = json!({ "entry": signed, "keys": [] });
    bia.line.call(APPEND, entry).await.unwrap();
    ana.hear().await;
    assert_eq!(get(&ana, "prefs"), None);
}

/// 0.1 may run on a machine again for a while. It takes what comes, and forgets what it does not know: this version
/// reads that once more, and sends nothing by itself before it did.
#[tokio::test]
async fn what_the_first_release_took_meanwhile_is_read_again() {
    let hub = Hub::new();
    let (ana, desktop, _) = two_machines(&hub).await;
    let general = ana.general();
    let first = ana.say(&general, "pin me").await;
    let later = Later {
        conversation: general.clone(),
        text: "deleted on the desktop".into(),
        at: now_ms() + 100,
        ..Later::default()
    };
    let key = format!("{LATER}{first}");
    ana.session.personal().put(&key, &later).unwrap();
    send(&ana).await;
    desktop.hear().await;
    ana.disconnect();
    desktop.session.personal().set(&key, None).unwrap();
    send(&desktop).await;
    let pin = Content::Pin {
        target: first.clone(),
        on: true,
    };
    desktop.send(&general, pin).await;

    let there = rusqlite::Connection::open(desktop.folder.join("chat.db")).unwrap();
    let here = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    let mut rows = there
        .prepare("SELECT id, cursor FROM conversations")
        .unwrap();
    let cursors: Vec<(String, u64)> = rows
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (id, cursor) in cursors {
        let sql = "UPDATE conversations SET cursor = ?2 WHERE id = ?1";
        here.execute(sql, rusqlite::params![id, cursor]).unwrap();
    }
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: pin me"]);
    ana.session.read_all_again().await.unwrap();
    ana.session.send_due().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: pin me"]);
    assert_eq!(ana.count("SELECT count(*) FROM pinned"), 1);
    // Once is enough.
    let ana = ana.restart(false);
    assert_eq!(ana.count("SELECT count(*) FROM again"), 0);
}
