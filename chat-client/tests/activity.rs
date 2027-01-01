//! What happened around a person, and what they did not read.

mod support;

use std::sync::Arc;

use iii_chat_client::activity::{self, Activity, ActivityView, Happening, Which};
use iii_chat_client::now_ms;
use iii_chat_client::personal::{PREFS, Prefs};
use iii_chat_client::unreads::{self, Mark};
use iii_chat_protocol::entry::Content;
use support::{Device, Hub, pair, people};

async fn send(device: &Device) {
    let personal = device.session.personal();
    personal.send(now_ms() + 2_000).await.unwrap();
}

/// Three people in one channel, who heard of each other.
async fn team(hub: &Arc<Hub>) -> (Device, Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    for device in [&ana, &bia, &caio] {
        device.hear().await;
    }
    // Everything after this is after they came in.
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    (ana, bia, caio)
}

fn look(device: &Device, which: Which) -> Activity {
    activity::list(&device.session.core(), now_ms(), which, None, 50).unwrap()
}

fn all(device: &Device) -> Vec<ActivityView> {
    look(device, Which::All).items
}

fn new(device: &Device) -> u32 {
    activity::count(&device.session.core(), now_ms()).unwrap()
}

fn react(target: &str, emoji: &str, on: bool) -> Content {
    Content::React {
        target: target.to_owned(),
        emoji: emoji.to_owned(),
        on,
    }
}

fn keywords(device: &Device, words: &[&str]) {
    let prefs = Prefs {
        keywords: people(words),
        ..Prefs::default()
    };
    device.session.personal().put(PREFS, &prefs).unwrap();
}

#[tokio::test]
async fn who_named_answered_reacted_and_wrote_a_word() {
    let hub = Hub::new();
    let (ana, bia, caio) = team(&hub).await;
    let general = ana.general();
    keywords(&ana, &["billing", "press kit", "🎈"]);
    let root = ana.say(&general, "Do we ship on Friday?").await;
    for device in [&bia, &caio] {
        device.hear().await;
    }
    bia.say_in(&general, "@ana look", None, &["ana"]).await;
    bia.say_in(&general, "@channel closed on Friday", None, &["*"])
        .await;
    caio.hear().await;
    let answer = caio.say_in(&general, "yes, at ten", Some(&root), &[]).await;
    // Another's thread is nothing of Ana's until she answers in it.
    let other = bia.say(&general, "lunch?").await;
    caio.hear().await;
    caio.say_in(&general, "not today", Some(&other), &[]).await;
    ana.hear().await;
    ana.say_in(&general, "me neither", Some(&other), &[]).await;
    bia.hear().await;
    bia.say_in(&general, "tomorrow then", Some(&other), &[])
        .await;
    // A word of its own, not a part of one nor in code.
    for text in [
        "Billing is slow",
        "prebilling",
        "run `billing`",
        "the Press Kit is there",
        "a 🎈",
    ] {
        bia.say(&general, text).await;
    }
    caio.hear().await;
    bia.send(&general, react(&root, "🎉", true)).await;
    caio.send(&general, react(&root, "🎉", true)).await;
    caio.send(&general, react(&root, "👍", true)).await;
    // To what others wrote it is nothing to Ana.
    caio.send(&general, react(&other, "👍", true)).await;
    ana.hear().await;
    ana.send(&general, react(&root, "🙂", true)).await;

    let items = all(&ana);
    let said: Vec<_> = items
        .iter()
        .map(|it| (it.kind, it.message.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (Happening::Reaction, "Do we ship on Friday?"),
            (Happening::Keyword, "a 🎈"),
            (Happening::Keyword, "the Press Kit is there"),
            (Happening::Keyword, "Billing is slow"),
            (Happening::Answer, "tomorrow then"),
            (Happening::Answer, "yes, at ten"),
            (Happening::Everyone, "@channel closed on Friday"),
            (Happening::Mention, "@ana look"),
        ]
    );
    let who: Vec<_> = items[0].people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        (who, items[0].emoji.clone()),
        (vec!["caio", "bia"], people(&["👍", "🎉"]))
    );
    assert_eq!(items[2].word.as_deref(), Some("press kit"));
    assert_eq!((items[4].own_thread, items[5].own_thread), (false, true));
    assert!(items.iter().all(|it| it.new && it.title == "general"));
    assert_eq!((new(&ana), look(&ana, Which::All).new), (8, 8));
    let kinds = |which| {
        let items = look(&ana, which).items.into_iter();
        items.map(|it| it.kind).collect::<Vec<_>>()
    };
    assert_eq!(kinds(Which::Reactions), [Happening::Reaction]);
    assert_eq!(kinds(Which::Mentions).len(), 5);

    // Page after page it is the same.
    let (mut paged, mut before) = (Vec::new(), None);
    loop {
        let page = activity::list(&ana.session.core(), now_ms(), Which::All, before, 3).unwrap();
        paged.extend(page.items.into_iter().map(|it| it.message.id));
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    let ids: Vec<_> = items.iter().map(|it| it.message.id.clone()).collect();
    assert_eq!(paged, ids);
    // A month later there is nothing of it.
    let later = now_ms() + 31 * 24 * 60 * 60 * 1000;
    let empty = activity::list(&ana.session.core(), later, Which::All, None, 50).unwrap();
    assert_eq!((empty.items.len(), empty.new), (0, 0));

    // What was taken back or deleted did not happen.
    caio.send(&general, react(&root, "🎉", false)).await;
    caio.send(&general, react(&root, "👍", false)).await;
    caio.session.delete(&answer).unwrap();
    caio.session.send_waiting().await.unwrap();
    ana.hear().await;
    let items = all(&ana);
    assert_eq!(items.len(), 7);
    let one = items
        .iter()
        .find(|it| it.kind == Happening::Reaction)
        .unwrap();
    assert_eq!((one.people.len(), one.emoji.clone()), (1, people(&["🎉"])));
}

#[tokio::test]
async fn what_was_seen_is_seen_on_every_machine() {
    let hub = Hub::new();
    let (ana, bia, _) = team(&hub).await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    let general = ana.general();
    // What was there when a machine came in is not new on it.
    assert_eq!(new(&desktop), 0);
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    let own = ana.say(&general, "mine").await;
    bia.hear().await;
    bia.say_in(&general, "@ana one", None, &["ana"]).await;
    let two = bia.say_in(&general, "@ana two", None, &["ana"]).await;
    bia.send(&general, react(&own, "👍", true)).await;
    ana.hear().await;
    desktop.hear().await;
    assert_eq!((new(&ana), new(&desktop)), (3, 3));

    // Read in the channel, a mention is no news in Activity; a reaction is.
    let seq = |device: &Device, id: &str| {
        device
            .session
            .core()
            .store
            .message(id)
            .unwrap()
            .unwrap()
            .seq
    };
    let read = seq(&ana, &two);
    ana.session.mark_read(&general, read).unwrap();
    assert_eq!(new(&ana), 1);
    ana.session.mark_read(&general, 0).unwrap();
    assert_eq!(new(&ana), 3);

    let newest = all(&ana)[0].at;
    ana.session.saw_activity(newest).unwrap();
    assert_eq!(new(&ana), 0);
    assert!(all(&ana).iter().all(|it| !it.new));
    send(&ana).await;
    desktop.hear().await;
    assert_eq!(new(&desktop), 0);
    // It does not go back.
    desktop.session.saw_activity(newest - 10).unwrap();
    assert_eq!(new(&desktop), 0);

    // A muted conversation is quiet, but for who is named.
    ana.session.mute(&general, true).await.unwrap();
    ana.hear().await;
    bia.say_in(&general, "@channel all", None, &["*"]).await;
    bia.send(&general, react(&own, "🎉", true)).await;
    ana.hear().await;
    assert_eq!(new(&ana), 0);
    bia.say_in(&general, "@ana you", None, &["ana"]).await;
    ana.hear().await;
    assert_eq!(new(&ana), 1);
}

#[tokio::test]
async fn not_of_a_conversation_that_was_left() {
    let hub = Hub::new();
    let (ana, bia, _) = team(&hub).await;
    let id = bia
        .session
        .create_channel("private", "", true, &people(&["ana"]))
        .await
        .unwrap();
    bia.say_in(&id, "@ana hello", None, &["ana"]).await;
    ana.hear().await;
    assert_eq!(all(&ana).len(), 1);
    let leave = iii_chat_protocol::conversation::Op::Leave;
    ana.session.change_conversation(&id, leave).await.unwrap();
    ana.hear().await;
    assert_eq!((all(&ana).len(), new(&ana)), (0, 0));
}

#[tokio::test]
async fn what_is_new_by_conversation_and_the_marks_back_again() {
    let hub = Hub::new();
    let (ana, bia, _) = team(&hub).await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    let general = ana.general();
    let start = ana
        .session
        .core()
        .store
        .talk(&general)
        .unwrap()
        .unwrap()
        .cursor;
    ana.session.mark_read(&general, start).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    let work = bia
        .session
        .create_channel("work", "", true, &people(&["ana"]))
        .await
        .unwrap();
    for n in 0..30 {
        bia.say(&general, &format!("new {n}")).await;
    }
    ana.hear().await;
    bia.say(&work, "last").await;
    ana.hear().await;
    desktop.hear().await;

    let list = |device: &Device, limit| unreads::list(&device.session.core(), None, limit).unwrap();
    let unread = list(&ana, 20);
    let shown: Vec<_> = unread
        .conversations
        .iter()
        .map(|c| (c.conversation.title.as_str(), c.messages.len(), c.more))
        .collect();
    assert_eq!(shown, [("work", 1, 0), ("general", 20, 10)]);
    assert_eq!((unread.messages, unread.more), (31, 0));
    assert_eq!(unread.conversations[1].messages[0].text, "new 0");
    let whole = unreads::list(&ana.session.core(), Some(&general), 200).unwrap();
    assert_eq!(whole.conversations.len(), 1);
    assert_eq!(
        (
            whole.conversations[0].messages.len(),
            whole.conversations[0].more
        ),
        (30, 0)
    );

    // What comes while the list is read stays new.
    bia.say(&general, "just now").await;
    ana.hear().await;
    let marks: Vec<Mark> = unread
        .conversations
        .iter()
        .map(|c| Mark {
            conversation: c.conversation.id.clone(),
            seq: c.last,
        })
        .collect();
    let before = ana.session.mark_all(&marks).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    assert_eq!(before.len(), 2);
    desktop.hear().await;
    for device in [&ana, &desktop] {
        let left = list(device, 20);
        assert_eq!((left.conversations.len(), left.messages), (1, 1));
        assert_eq!(left.conversations[0].messages[0].text, "just now");
    }
    // Undone, it is as it was, on the other machine, too.
    ana.session.mark_all(&before).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    desktop.hear().await;
    for device in [&ana, &desktop] {
        assert_eq!(list(device, 20).messages, 32);
    }
    // One that is muted is not in it, nor one this person can not read.
    ana.session.mute(&general, true).await.unwrap();
    ana.hear().await;
    assert_eq!(list(&ana, 20).conversations.len(), 1);
    let nowhere = Mark {
        conversation: "no such".into(),
        seq: 3,
    };
    assert!(ana.session.mark_all(&[nowhere]).unwrap().is_empty());
}
