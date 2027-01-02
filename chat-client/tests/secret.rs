//! Whoever has the server's disk reads nothing of a private conversation: neither what is in it nor what it is called.

mod support;

use std::sync::{Arc, Mutex};

use iii_chat_client::commands::Line;
use iii_chat_client::session::{Fut, Remote};
use iii_chat_client::store::Item;
use iii_chat_client::view::{self, ConversationView};
use iii_chat_client::when::Clock;
use iii_chat_protocol::api::{ENTRIES, EntriesAnswer};
use iii_chat_protocol::conversation::{Op, is_unnamed};
use iii_chat_protocol::entry::{Body, Bookmark, Content, Entry, Preview, Text};
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{ChatError, Res};
use rusqlite::params;
use serde_json::{Value, json};
use support::{Device, Hub, pair, people};

fn shown(device: &Device, id: &str) -> ConversationView {
    let core = device.session.core();
    let talk = core.store.talk(id).unwrap().unwrap();
    view::conversation(&core, &talk).unwrap().unwrap()
}

fn called(device: &Device, id: &str) -> (String, String) {
    let shown = shown(device, id);
    (shown.title, shown.topic)
}

fn names(name: &str, topic: &str) -> (String, String) {
    (name.into(), topic.into())
}

/// What the conversation says happened in it, oldest first.
fn happened(device: &Device, id: &str) -> Vec<String> {
    let all = device
        .messages(id)
        .into_iter()
        .filter(|m| m.change.is_some());
    let core = device.session.core();
    let views = all.map(|m| view::one(&core, id, &m.id).unwrap().unwrap());
    views.filter_map(|m| m.happened).collect()
}

async fn rename(device: &Device, id: &str, name: &str) {
    let rename = Op::Rename { name: name.into() };
    device
        .session
        .change_conversation(id, rename)
        .await
        .unwrap();
}

async fn topic(device: &Device, id: &str, topic: &str) {
    let change = Op::Topic {
        topic: topic.into(),
    };
    device
        .session
        .change_conversation(id, change)
        .await
        .unwrap();
}

/// Somebody at the server who writes down all it is told.
struct Listens(Arc<support::Line>, Arc<Mutex<Vec<String>>>);

impl Remote for Listens {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        let told = format!("{function_id} {payload}");
        self.1.lock().unwrap().push(told);
        self.0.call(function_id, payload)
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        self.0.prove(keys)
    }
}

#[tokio::test]
async fn the_server_is_told_nothing_of_a_private_conversation() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let told = Arc::new(Mutex::new(Vec::new()));
    for device in [&ana, &bia] {
        let listens = Listens(device.line.clone(), told.clone());
        device.session.set_remote(Some(Arc::new(listens)));
    }
    let heard = |text: &str| {
        let told = told.lock().unwrap();
        told.iter().find(|told| told.contains(text)).cloned()
    };
    let (to, max) = (people(&["bia"]), 1024 * 1024);
    let channel = ana
        .session
        .create_channel("hushhush-layoffs", "hushhush-who goes", true, &to)
        .await
        .unwrap();
    let direct = ana.session.open_direct(&to).await.unwrap();
    for id in [&channel, &direct] {
        let data = b"hushhush-inside the file";
        let file = ana
            .session
            .put_file(id, "hushhush-list.pdf", "hushhush/mime", None, data, max);
        let text = Text {
            text: "hushhush-words".into(),
            files: vec![file.await.unwrap()],
            previews: vec![Preview {
                url: "https://example.com/hushhush-page".into(),
                title: "hushhush-title".into(),
                ..Preview::default()
            }],
            ..Text::default()
        };
        let first = ana.send(id, Content::Text(text)).await;
        ana.say_in(id, "hushhush-answer", Some(&first), &["bia"])
            .await;
        let target = first.clone();
        let edit = Content::Edit {
            target,
            text: "hushhush-edited".into(),
            mentions: vec![],
            previews: None,
        };
        ana.send(id, edit).await;
        let react = Content::React {
            target: first,
            emoji: ":hushhush-face:".into(),
            on: true,
        };
        ana.send(id, react).await;
        let items = vec![Bookmark {
            title: "hushhush-bookmark".into(),
            url: "https://example.com/hushhush-link".into(),
        }];
        ana.send(id, Content::Bookmarks { items }).await;
    }
    rename(&ana, &channel, "hushhush-raises").await;
    topic(&ana, &channel, "hushhush-who stays").await;
    ana.session
        .set_prefs(|prefs| prefs.keywords = vec!["hushhush-keyword".into()])
        .unwrap();
    ana.session.send_waiting().await.unwrap();
    bia.hear().await;
    rename(&bia, &channel, "hushhush-both").await;
    // It all came to who is in it.
    ana.hear().await;
    for device in [&ana, &bia] {
        assert_eq!(
            called(device, &channel),
            names("hushhush-both", "hushhush-who stays")
        );
        assert_eq!(shown(device, &direct).bookmarks.len(), 1);
    }
    // Long enough not to come up by chance in what is encrypted.
    assert!(
        !hub.holds("hushhush"),
        "something of it is on the server's disk"
    );

    assert_eq!(heard("hushhush"), None);

    // Both find what is there: an open channel is no secret.
    let (name, about) = ("hushhush-open", "hushhush-all");
    ana.session
        .create_channel(name, about, false, &[])
        .await
        .unwrap();
    assert!(hub.holds(name) && hub.holds(about));
    assert!(heard(name).is_some() && heard(about).is_some());
}

#[tokio::test]
async fn a_private_channel_is_called_the_same_by_all_who_are_in_it() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let (to, name) = (people(&["bia"]), names("plans", "What comes next"));
    let id = ana
        .session
        .create_channel("plans", " What comes next ", true, &to)
        .await
        .unwrap();
    bia.hear().await;
    assert_eq!(called(&ana, &id), name);
    assert_eq!(called(&bia, &id), name);
    // It begins with its name: nobody gave it another.
    assert_eq!(
        happened(&bia, &id),
        ["created this private channel and added Bia"]
    );

    rename(&bia, &id, "roadmap").await;
    topic(&bia, &id, "").await;
    ana.hear().await;
    assert_eq!(called(&ana, &id), names("roadmap", ""));
    assert_eq!(
        happened(&ana, &id)[1..],
        [
            "renamed the channel to #roadmap",
            "cleared what this channel is for"
        ]
    );
    // It is no news.
    assert_eq!(ana.unread(&id), (0, 0));

    // Who comes later, the person's next machine, and one that starts again know it, too.
    ana.session
        .add_people(&id, &people(&["caio"]))
        .await
        .unwrap();
    caio.session.sync().await.unwrap();
    assert_eq!(called(&caio, &id), names("roadmap", ""));
    let phone = hub.device("ana", "phone");
    pair(&phone, &ana).await;
    assert_eq!(called(&phone, &id), names("roadmap", ""));
    let ana = ana.restart(true);
    assert_eq!(called(&ana, &id), names("roadmap", ""));

    // Who was taken out hears of no other.
    ana.session.enter().await.unwrap();
    let person = "caio".into();
    ana.session
        .change_conversation(&id, Op::Remove { person })
        .await
        .unwrap();
    caio.hear().await;
    rename(&ana, &id, "without-caio").await;
    caio.hear().await;
    let kept = caio.session.core().store.talk(&id).unwrap().unwrap();
    assert!(kept.gone && kept.conversation.unwrap().name != "without-caio");
}

#[tokio::test]
async fn two_channels_of_one_name_are_told_apart() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let create = |device: &Device, private: bool| {
        let session = device.session.clone();
        async move { session.create_channel("plans", "", private, &[]).await }
    };
    let taken = |error: ChatError| (error.code, error.message);
    let refused = (
        "NAME_TAKEN".to_owned(),
        "There is a channel named plans already.".to_owned(),
    );
    let private = create(&ana, true).await.unwrap();
    // Ana knows of hers. Bia is not told that there is one.
    assert_eq!(taken(create(&ana, true).await.unwrap_err()), refused);
    assert_eq!(taken(create(&ana, false).await.unwrap_err()), refused);
    let open = create(&bia, false).await.unwrap();
    assert_ne!(open, private);
    assert_eq!(taken(create(&bia, true).await.unwrap_err()), refused);
    ana.hear().await;
    // What it is for can be said, and it does not take the name of another.
    topic(&ana, &private, "x").await;
    let general = Op::Rename {
        name: "general".into(),
    };
    let error = ana.session.change_conversation(&private, general).await;
    assert_eq!(error.unwrap_err().code, "NAME_TAKEN");
}

#[tokio::test]
async fn a_name_that_did_not_come_yet_is_said_to_be_missing() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let id = ana
        .session
        .create_channel("plans", "", true, &[])
        .await
        .unwrap();
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    db.execute_batch(
        "DELETE FROM called;
         UPDATE conversations SET state = json_set(state, '$.name', 'private-0123456789abcdef')
         WHERE json_extract(state, '$.name') = 'plans'",
    )
    .unwrap();
    drop(db);
    let now = ana.session.conversation(&id).unwrap();
    assert!(is_unnamed(&now.name), "{}", now.name);
    assert_eq!(shown(&ana, &id).title, "private channel");
    let named = view::named(&ana.session.core(), &now);
    assert_eq!(named, "a private channel");

    // Somebody names it again.
    rename(&ana, &id, "plans").await;
    assert_eq!(shown(&ana, &id).title, "plans");
    // Nobody is called something in a direct message or an open channel.
    let content = Content::Called {
        name: Some("x".into()),
        topic: None,
    };
    let general = ana.general();
    let queued = ana.session.queue(&general, Item::Content { content });
    assert_eq!(queued.unwrap_err().code, "INVALID");
}

#[derive(Clone, Copy, Debug)]
enum Lost {
    Question,
    Answer,
}

/// The line goes down between the channel and its name.
struct Breaks(Arc<support::Line>, Lost);

impl Remote for Breaks {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        let sealed = payload["entry"]["payload"]
            .as_str()
            .is_some_and(|entry| entry.contains(r#""is":"sealed""#));
        if sealed {
            return Box::pin(async move {
                if matches!(self.1, Lost::Answer) {
                    self.0.call(function_id, payload).await?;
                }
                Err(ChatError::new("OFFLINE", "No line."))
            });
        }
        self.0.call(function_id, payload)
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        self.0.prove(keys)
    }
}

#[tokio::test]
async fn a_name_that_waits_is_the_channels_already() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let breaks = || Some(Arc::new(Breaks(ana.line.clone(), Lost::Question)) as Arc<dyn Remote>);
    ana.session.set_remote(breaks());
    let to = people(&["bia"]);
    let id = ana
        .session
        .create_channel("plans", "Soon", true, &to)
        .await
        .unwrap();
    assert_eq!(called(&ana, &id), names("plans", "Soon"));
    bia.hear().await;
    assert_eq!(shown(&bia, &id).title, "private channel");

    // Bia can not know of the name. What Ana writes to #plans then goes to neither, and not to the one all can read.
    bia.session
        .create_channel("plans", "", false, &people(&["ana"]))
        .await
        .unwrap();
    ana.session.sync().await.unwrap_err();
    let clock = Clock::new(ana.session.now(), "UTC", false).unwrap();
    let general = ana.general();
    let line = Line {
        conversation: &general,
        thread: None,
        text: "/remind #plans of it tomorrow at 9",
        id: None,
    };
    let refused = ana.session.run_command(line, &clock).await;
    assert_eq!(refused.err().unwrap().code, "WHICH_CHANNEL");

    // Calling it something else needs the line, as in any other channel, and the machine may start again in between.
    let change = Op::Rename {
        name: "roadmap".into(),
    };
    let refused = ana.session.change_conversation(&id, change).await;
    assert_eq!(refused.unwrap_err().code, "OFFLINE");
    let ana = ana.restart(true);
    assert_eq!(called(&ana, &id), names("plans", "Soon"));
    ana.session.enter().await.unwrap();
    ana.session.sync().await.unwrap();
    bia.hear().await;
    for device in [&ana, &bia] {
        assert_eq!(called(device, &id), names("plans", "Soon"));
        assert_eq!(happened(device, &id)[1..], [""; 0]);
    }
    assert_eq!(ana.session.core().store.to_be_called().unwrap(), []);
}

/// What a channel begins with comes late, after others called it something, or a second time.
#[tokio::test]
async fn the_first_name_undoes_no_other() {
    for lost in [Lost::Question, Lost::Answer] {
        let hub = Hub::new();
        let (ana, _) = hub.person("ana").await;
        let (bia, _) = hub.person("bia").await;
        ana.hear().await;
        ana.session
            .set_remote(Some(Arc::new(Breaks(ana.line.clone(), lost))));
        let to = people(&["bia"]);
        let id = ana
            .session
            .create_channel("plans", "Soon", true, &to)
            .await
            .unwrap();
        bia.hear().await;
        rename(&bia, &id, "roadmap").await;
        // Ana's machine heard nothing of it, and sends what waits.
        ana.session.set_remote(Some(ana.line.clone()));
        ana.session.send_waiting().await.unwrap();
        bia.hear().await;
        ana.hear().await;
        for device in [&ana, &bia] {
            assert_eq!(called(device, &id), names("roadmap", "Soon"), "{lost:?}");
            assert_eq!(
                happened(device, &id)[1..],
                ["renamed the channel to #roadmap"]
            );
        }
        // Nor does one that somebody writes by hand, so nobody calls it something else without a word.
        let again = Content::Called {
            name: Some("budget".into()),
            topic: Some("Late".into()),
        };
        bia.send(&id, again).await;
        ana.hear().await;
        for device in [&ana, &bia] {
            assert_eq!(called(device, &id), names("roadmap", "Soon"));
        }
        topic(&ana, &id, "Now").await;
        bia.hear().await;
        assert_eq!(called(&bia, &id), names("roadmap", "Now"));
        assert_eq!(called(&ana, &id), names("roadmap", "Now"));
    }
}

#[tokio::test]
async fn a_channel_that_was_refused_leaves_no_name_behind() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    // Dani is on the team and has no key yet.
    let refused = ana
        .session
        .create_channel("plans", "", true, &people(&["dani"]))
        .await;
    refused.unwrap_err();
    assert_eq!(ana.count("SELECT count(*) FROM called"), 0);
    // A name that says that there is none is nobody's.
    let digits = "private-0123456789abcdef";
    let refused = ana.session.create_channel(digits, "", true, &[]).await;
    assert_eq!(refused.unwrap_err().message, "Choose another name.");
    ana.session
        .create_channel("plans", "", true, &[])
        .await
        .unwrap();
}

/// A machine that heard the name while it had the version before this one, which keeps it and shows a name of digits.
#[tokio::test]
async fn a_machine_that_updates_reads_the_name_it_kept() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let id = ana
        .session
        .create_channel("plans", "Soon", true, &[])
        .await
        .unwrap();
    rename(&ana, &id, "roadmap").await;
    let before = happened(&ana, &id);
    let ask = json!({ "conversation": id });
    let answer = ana.line.call(ENTRIES, ask).await.unwrap();
    let answer: EntriesAnswer = serde_json::from_value(answer).unwrap();
    let create: Entry = answer.entries[0].signed.as_ref().unwrap().read().unwrap();
    let Body::Op { change, .. } = create.body else {
        panic!("a channel begins with its creation");
    };
    let Op::Create { name, .. } = change else {
        panic!("a channel begins with its creation");
    };
    let conversation = ana.session.conversation(&id).unwrap();
    let key = ana.session.core().current_key(&conversation).unwrap();
    let (_, key) = key.ok().unwrap();
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    let mut kept = Vec::new();
    for stored in &answer.entries[1..] {
        let entry: Entry = stored.signed.as_ref().unwrap().read().unwrap();
        db.execute("DELETE FROM messages WHERE id = ?1", [&entry.id])
            .unwrap();
        db.execute(
            "INSERT INTO unknown (conversation, seq, id, person, stored, plain, at)
             VALUES (?1, ?2, ?3, 'ana', ?4, ?5, ?6)",
            params![
                id,
                stored.seq,
                entry.id,
                serde_json::to_string(stored).unwrap(),
                entry.unseal(&key).unwrap(),
                stored.at
            ],
        )
        .unwrap();
        kept.push((stored.clone(), entry.unseal(&key).unwrap()));
    }
    db.execute(
        "UPDATE conversations SET state = json_set(state, '$.name', ?2, '$.topic', '') WHERE id = ?1",
        [&id, &name],
    )
    .unwrap();
    db.execute_batch("DELETE FROM called; UPDATE meta SET value = '0.1.3' WHERE key = 'read_by'")
        .unwrap();
    drop(db);
    let ana = ana.restart(false);
    assert_eq!(called(&ana, &id), names("roadmap", "Soon"));
    assert_eq!(happened(&ana, &id), before);

    // That version told a server of before another name after that: this is the one.
    let keep = "INSERT INTO unknown (conversation, seq, id, person, stored, plain, at)";
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    for (stored, plain) in &kept {
        let entry: Entry = stored.signed.as_ref().unwrap().read().unwrap();
        db.execute(
            &format!("{keep} VALUES (?1, ?2, ?3, 'ana', ?4, ?5, ?6)"),
            params![
                id,
                stored.seq,
                entry.id,
                serde_json::to_string(stored).unwrap(),
                plain,
                stored.at
            ],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE messages SET seq = 9, change = json_set(change, '$.name', 'budget')
         WHERE conversation = ?1 AND json_extract(change, '$.op') = 'rename'",
        [&id],
    )
    .unwrap();
    db.execute(
        "UPDATE conversations SET state = json_set(state, '$.name', 'budget', '$.topic', '') WHERE id = ?1",
        [&id],
    )
    .unwrap();
    db.execute_batch("DELETE FROM called; UPDATE meta SET value = '0.1.3' WHERE key = 'read_by'")
        .unwrap();
    drop(db);
    let ana = ana.restart(false);
    assert_eq!(called(&ana, &id), names("budget", "Soon"));

    // One that was made with a name has begun already.
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    db.execute(
        "UPDATE messages SET change = json_set(change, '$.name', 'money')
         WHERE conversation = ?1 AND json_extract(change, '$.op') = 'create'",
        [&id],
    )
    .unwrap();
    drop(db);
    let content = Content::Called {
        name: Some("another".into()),
        topic: Some("Else".into()),
    };
    ana.connect();
    ana.session.enter().await.unwrap();
    ana.send(&id, content).await;
    assert_eq!(called(&ana, &id), names("budget", "Soon"));
}
