//! Teams whose machines are not all of one version: what one writes and another can not read comes back when it can.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_chat_client::now_ms;
use iii_chat_client::session::{Fut, Note, Remote, text};
use iii_chat_client::store::Item;
use iii_chat_client::view;
use iii_chat_protocol::api::{APPEND, ENTRIES, EntriesAnswer, EntriesGet, Stored};
use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::{
    App, Body, Bookmark, Content, ENTRY_DOMAIN, Entry, Forward, Preview, Text,
};
use iii_chat_protocol::{Res, Signed, b64};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use support::{Device, Hub, Line, as_the_first_release, people};

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// An entry of `device`'s person as a later version would sign it. A content is encrypted where it has to be.
fn from_later(device: &Device, conversation: &str, body: Value) -> (String, Signed) {
    let known = device.session.conversation(conversation).unwrap();
    let core = device.session.core();
    let (id, machine) = (id(), core.keys.id());
    let body = if known.kind.sealed() && body["is"] == "open" {
        let (epoch, key) = core.current_key(&known).unwrap().ok().unwrap();
        let context = format!(
            "chat/content/v1|{conversation}|{epoch}|{}|{machine}|{id}",
            core.me
        );
        let plain = body["content"].to_string();
        let (nonce, data) = key.encrypt(&context, plain.as_bytes()).unwrap();
        json!({ "is": "sealed", "epoch": epoch, "nonce": b64(&nonce), "data": b64(&data) })
    } else {
        body
    };
    let entry = json!({ "v": 1, "conversation": conversation, "id": id, "person": core.me,
        "machine": machine, "at": now_ms(), "body": body });
    let signed = Signed::make(&core.keys, ENTRY_DOMAIN, &entry).unwrap();
    (id, signed)
}

async fn write_later(device: &Device, conversation: &str, content: Value) -> String {
    let body = json!({ "is": "open", "content": content });
    let (id, signed) = from_later(device, conversation, body);
    let append = json!({ "entry": signed, "keys": [] });
    device.line.call(APPEND, append).await.unwrap();
    id
}

fn arrived(device: &Device) -> Vec<String> {
    let mut notes = device.notes.lock().unwrap();
    let notes = std::iter::from_fn(|| notes.try_recv().ok());
    let ids = notes.filter_map(|note| match note {
        Note::Arrived { ids } => Some(ids),
        _ => None,
    });
    ids.flatten().collect()
}

/// Everything the person sees, for comparing two moments.
fn seen(device: &Device) -> Value {
    let core = device.session.core();
    let mut all = BTreeMap::new();
    for conversation in view::conversations(&core).unwrap() {
        let page = core.store.page(&conversation.id, None, 1_000).unwrap();
        let mut threads = Vec::new();
        for root in &page {
            threads.push(json!(view::thread(&core, root).unwrap().1));
        }
        let page = view::page(&core, &conversation.id, page, true).unwrap();
        let id = conversation.id.clone();
        all.insert(id, json!([conversation, page, threads]));
    }
    let own = core.store.personals("").unwrap();
    let emoji: Vec<String> = core
        .store
        .emoji()
        .unwrap()
        .into_iter()
        .map(|e| e.0)
        .collect();
    json!({ "all": all, "own": own, "emoji": emoji })
}

/// Where two of these differ, by path: whole ones are too long to read.
fn differences(at: &str, a: &Value, b: &Value, found: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let of = |map: &serde_json::Map<String, Value>| {
                    map.get(key).cloned().unwrap_or(json!("nothing"))
                };
                differences(&format!("{at}/{key}"), &of(a), &of(b), found);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (n, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{at}/{n}"), a, b, found);
            }
        }
        _ if a == b => {}
        _ => found.push(format!("{at}: {a} | {b}")),
    }
}

fn assert_same(a: &Value, b: &Value) {
    let mut found = Vec::new();
    differences("", a, b, &mut found);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

async fn private(hub: &Arc<Hub>) -> (Device, Device, Device, String) {
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let id = ana
        .session
        .create_channel("finance", "", true, &people(&["bia"]))
        .await
        .unwrap();
    bia.hear().await;
    (ana, bia, caio, id)
}

#[tokio::test]
async fn what_a_newer_version_writes_is_kept_and_shows_nothing() {
    let hub = Hub::new();
    let (ana, bia, _, private) = private(&hub).await;
    let general = ana.general();
    for conversation in [&general, &private] {
        ana.say(conversation, "before").await;
        bia.hear().await;
        let poll = json!({ "type": "poll", "question": "Lunch?" });
        let poll = write_later(&bia, conversation, poll).await;
        // What is about it can not be read without it.
        let react = |emoji: &str| Content::React {
            target: poll.clone(),
            emoji: emoji.into(),
            on: true,
        };
        ana.hear().await;
        ana.send(conversation, react("👍")).await;
        bia.say(conversation, "after").await;
        ana.hear().await;
        assert_eq!(ana.said(conversation), ["ana: before", "bia: after"]);
        assert_eq!(ana.unread(conversation).0, 1);
        let kept = |ana: &Device| {
            let core = ana.session.core();
            assert_eq!(core.store.locked(conversation).unwrap(), 0);
            core.store.is_unknown(&poll).unwrap()
        };
        assert!(kept(&ana));
        let of = format!("SELECT count(*) FROM unknown WHERE conversation = '{conversation}'");
        assert_eq!(ana.count(&of), 2);

        // Its author takes it back.
        let delete = Item::Delete {
            target: poll.clone(),
            edits: vec![],
            files: vec![],
        };
        bia.session.queue(conversation, delete).unwrap();
        bia.session.send_waiting().await.unwrap();
        ana.hear().await;
        assert!(!kept(&ana));
    }
    // Two of each, one's own among them: who is told of what is sorted out later.
    assert_eq!(arrived(&ana).len(), 4, "only the messages are news");
}

#[tokio::test]
async fn a_version_that_knows_it_puts_it_in_its_place() {
    let hub = Hub::new();
    let (ana, bia, _, private) = private(&hub).await;
    let general = ana.general();
    for conversation in [&general, &private] {
        let (first, second) = ("one", "two");
        ana.say(conversation, first).await;
        bia.hear().await;
        let lost = bia.say(conversation, second).await;
        ana.hear().await;
        let react = Content::React {
            target: lost.clone(),
            emoji: "👍".into(),
            on: true,
        };
        ana.send(conversation, react).await;
        ana.say(conversation, "three").await;
    }
    let before = seen(&ana);
    let ask = |conversation: &str| json!({ "conversation": conversation });
    let mut entries = Vec::new();
    for conversation in [&general, &private] {
        let answer = ana.line.call(ENTRIES, ask(conversation)).await.unwrap();
        let answer: EntriesAnswer = serde_json::from_value(answer).unwrap();
        entries.extend(answer.entries);
    }
    // As if this machine had not known what the message and the reaction were.
    let conversation = ana.session.conversation(&private).unwrap();
    let key = ana.session.core().current_key(&conversation).unwrap();
    let (_, key) = key.ok().unwrap();
    let folder = ana.folder.clone();
    arrived(&ana);
    let db = Connection::open(folder.join("chat.db")).unwrap();
    for stored in entries {
        let entry: Entry = stored.signed.as_ref().unwrap().read().unwrap();
        let plain = match &entry.body {
            Body::Open { content } => serde_json::to_string(content).unwrap(),
            Body::Sealed { .. } => entry.unseal(&key).unwrap(),
            _ => continue,
        };
        if !plain.contains("\"two\"") && !plain.contains("react") {
            continue;
        }
        let sealed = matches!(entry.body, Body::Sealed { .. }).then_some(plain);
        db.execute(
            "INSERT INTO unknown (conversation, seq, id, person, stored, plain, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
            params![
                stored.conversation,
                stored.seq,
                entry.id,
                entry.person,
                serde_json::to_string(&stored).unwrap(),
                sealed
            ],
        )
        .unwrap();
    }
    db.execute_batch(
        "DELETE FROM words WHERE rowid IN (SELECT n FROM messages WHERE text = 'two');
         DELETE FROM messages WHERE text = 'two'; DELETE FROM reactions;",
    )
    .unwrap();
    // The same version does not try again.
    let ana = ana.restart(false);
    assert_ne!(seen(&ana), before);
    db.execute_batch("UPDATE meta SET value = '0.0.1' WHERE key = 'read_by'")
        .unwrap();
    // Without the server, and without a word.
    let ana = ana.restart(false);
    assert_same(&seen(&ana), &before);
    assert_eq!(arrived(&ana), Vec::<String>::new());
    let found = ana.session.core().store.search("two", None, None, 10);
    assert_eq!(found.unwrap().len(), 2);
    assert_eq!(ana.count("SELECT count(*) FROM unknown"), 0);
}

fn preview(title: &str) -> Preview {
    Preview {
        url: "https://iii.dev".into(),
        title: title.into(),
        ..Preview::default()
    }
}

/// Says one of everything that the first release does not know, in a conversation of Ana and Bia.
async fn say_new_things(ana: &Device, bia: &Device, conversation: &str) {
    let root = ana.say(conversation, "a root").await;
    bia.hear().await;
    let content = Content::Text(Text {
        text: "an answer".into(),
        thread: Some(root.clone()),
        also: true,
        here: true,
        previews: vec![preview("first")],
        forward: Some(Forward {
            conversation: conversation.into(),
            message: root.clone(),
            person: "ana".into(),
            at: 1,
        }),
        app: Some(App {
            name: "Deploys".into(),
            icon: "🚀".into(),
        }),
        ..Text::default()
    });
    let answer = bia.send(conversation, content).await;
    let other = bia.say(conversation, "https://iii.dev").await;
    for (target, text, previews) in [
        (&answer, "an answer", Some(vec![preview("second")])),
        (&answer, "another answer", None),
        (&other, "https://iii.dev", Some(vec![preview("a page")])),
    ] {
        let edit = Content::Edit {
            target: target.clone(),
            text: text.into(),
            mentions: vec![],
            previews,
        };
        bia.send(conversation, edit).await;
    }
    ana.hear().await;
    let react = |emoji: &str, on| Content::React {
        target: other.clone(),
        emoji: emoji.into(),
        on,
    };
    // Given, taken back, and given in a way that is new.
    ana.send(conversation, react("👍", true)).await;
    ana.send(conversation, react("👍", false)).await;
    bia.hear().await;
    bia.send(conversation, react("🎉", true)).await;
    bia.send(conversation, react(":a_party_of_the_team:", true))
        .await;
    for (target, on) in [(&root, true), (&other, true), (&other, false)] {
        let pin = Content::Pin {
            target: target.clone(),
            on,
        };
        bia.send(conversation, pin).await;
    }
    let items = vec![Bookmark {
        title: "Plan".into(),
        url: "https://example.com/plan".into(),
    }];
    bia.send(conversation, Content::Bookmarks { items }).await;
    let gone = bia.say(conversation, "gone").await;
    ana.hear().await;
    bia.session.delete(&gone).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
}

/// What a machine of the first release is after the update, from data that it wrote.
async fn updated(device: Device) -> Device {
    device.disconnect();
    let (hub, name) = (device.hub.clone(), device.name.clone());
    let (folder, seed) = (device.folder.clone(), device.seed.clone());
    drop(device);
    as_the_first_release(&folder);
    let device = Device::start(&hub, &name, folder, seed, true);
    device.session.enter().await.unwrap();
    device
}

#[tokio::test]
async fn what_the_first_release_left_out_comes_back_once() {
    let hub = Hub::new();
    let (ana, bia, _, private) = private(&hub).await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    bia.hear().await;
    for conversation in [&general, &private, &direct] {
        say_new_things(&ana, &bia, conversation).await;
    }
    let emoji = Content::Emoji {
        name: "party".into(),
        file: None,
    };
    bia.send(&general, emoji).await;
    let star = format!("star:{private}");
    ana.session
        .personal()
        .set(&star, Some(json!(true)))
        .unwrap();
    ana.session.personal().send(now_ms() + 2_000).await.unwrap();
    // What is this machine's own.
    ana.session.core().set_verified("bia", true).unwrap();
    let seq = ana.messages(&general).last().unwrap().seq;
    ana.session.mark_read(&general, seq - 1).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    let before = seen(&ana);
    assert_eq!(before["own"][&star], json!(true));

    let ana = updated(ana).await;
    let without = seen(&ana);
    assert_ne!(without, before);
    assert!(ana.session.core().people["bia"].verified);
    arrived(&ana);

    // Halfway, it stops. Meanwhile there is something new.
    assert!(ana.session.read_again().await.unwrap());
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    ana.session.read_all_again().await.unwrap();
    assert_same(&seen(&ana), &before);
    assert_eq!(arrived(&ana), Vec::<String>::new());
    assert_eq!(ana.count("SELECT count(*) FROM waiting"), 0);
    for table in ["again", "again_taken", "outbox"] {
        assert_eq!(ana.count(&format!("SELECT count(*) FROM {table}")), 0);
    }
    // Never again.
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    assert!(!ana.session.read_again().await.unwrap());
}

/// Marks what the person has in the works and lets others go on while an old conversation is read page by page.
#[tokio::test]
async fn reading_again_goes_on_beside_the_chat() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let first = ana.say(&general, "first").await;
    bia.hear().await;
    let pin = |on| Content::Pin {
        target: first.clone(),
        on,
    };
    bia.send(&general, pin(true)).await;
    let react = |emoji: &str, on| Content::React {
        target: first.clone(),
        emoji: emoji.into(),
        on,
    };
    bia.send(&general, react(":a_party_of_the_team:", true))
        .await;
    ana.send(&general, react("👍", true)).await;
    bia.hear().await;
    let link = bia.say(&general, "https://iii.dev").await;
    let look = |title: &str| Content::Edit {
        target: link.clone(),
        text: "https://iii.dev".into(),
        mentions: vec![],
        previews: Some(vec![preview(title)]),
    };
    bia.send(&general, look("old")).await;
    for n in 0..1_100 {
        bia.say(&general, &format!("n {n}")).await;
    }
    ana.hear().await;
    // Taken back long after it was given: a page of what is read again ends between the two.
    ana.send(&general, react("👍", false)).await;
    ana.session.mark_read(&general, 100).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    let unread = ana.unread(&general);

    let ana = updated(ana).await;
    ana.disconnect();
    // By an agent: what a person writes would mark what is above as read.
    let waits = text("written without the server", None, vec![], vec![], true);
    let waits = Item::Content { content: waits };
    ana.session.queue(&general, waits).unwrap();
    let ana = ana.restart(true);
    assert_eq!(ana.session.core().store.outbox().unwrap().len(), 1);
    // Newer than anything that is read again, and heard before it is.
    bia.send(&general, pin(false)).await;
    bia.send(&general, react(":a_party_of_the_team:", false))
        .await;
    bia.send(&general, look("new")).await;
    bia.say(&general, "live").await;
    ana.session.enter().await.unwrap();
    let as_it_is = |ana: &Device| {
        let core = ana.session.core();
        let one = |id: &str| view::one(&core, &general, id).unwrap().unwrap();
        let shown = one(&first);
        assert_eq!((shown.pinned, shown.reactions.len()), (None, 0));
        assert_eq!(one(&link).previews[0].title, "new");
    };
    as_it_is(&ana);
    // It stops halfway, and goes on from there.
    assert!(ana.session.read_again().await.unwrap());
    let after = ana.count("SELECT max(after) FROM again");
    assert!(after > 0, "{after}");
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    assert_eq!(ana.count("SELECT max(after) FROM again"), after);
    as_it_is(&ana);
    let mut pages = 0;
    while ana.session.read_again().await.unwrap() {
        pages += 1;
        assert_eq!(ana.unread(&general).0, unread.0 + 1);
        as_it_is(&ana);
    }
    assert!(pages >= 2, "{pages}");
    let said = ana.count("SELECT count(*) FROM messages WHERE change IS NULL");
    assert_eq!(said, 1 + 1 + 1_100 + 1 + 1);
    assert_eq!(bia.unread(&general).0, 0);
    bia.hear().await;
    assert_eq!(bia.unread(&general).0, 1);
}

/// A server that answers for one conversation what it likes.
struct Tape {
    line: Arc<Line>,
    of: String,
    entries: Vec<Stored>,
}

impl Remote for Tape {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        if function_id != ENTRIES || payload["conversation"] != json!(self.of) {
            return self.line.call(function_id, payload);
        }
        let get: EntriesGet = serde_json::from_value(payload).unwrap();
        let answer = EntriesAnswer {
            entries: self
                .entries
                .iter()
                .filter(|e| e.seq > get.after)
                .cloned()
                .collect(),
            head: self.entries.len() as u64,
        };
        Box::pin(async move { Ok(serde_json::to_value(answer).unwrap()) })
    }

    fn prove<'a>(&'a self, keys: &'a iii_chat_protocol::keys::MachineKeys) -> Fut<'a, Res<()>> {
        self.line.prove(keys)
    }
}

/// The server hands `device` the next entry of a conversation.
fn give(device: &Device, conversation: &str, signed: Signed) {
    let core = device.session.core();
    let stored = Stored {
        conversation: conversation.into(),
        seq: core.store.talk(conversation).unwrap().unwrap().cursor + 1,
        at: now_ms(),
        signed: Some(signed),
        id: None,
    };
    core.take_entry(&stored, true).unwrap();
}

#[tokio::test]
async fn a_change_that_is_not_known_closes_a_private_channel_for_writing() {
    let hub = Hub::new();
    let (ana, bia, _, private) = private(&hub).await;
    ana.say(&private, "before").await;
    let change = |ana: &Device, change: Value| {
        let after = ana.session.conversation(&private).unwrap().last;
        let body = json!({ "is": "op", "change": change, "after": after });
        from_later(&bia, &private, body).1
    };
    give(
        &ana,
        &private,
        change(&ana, json!({ "op": "guests", "people": ["dani"] })),
    );
    let words = "Update Team chat to write here.";
    let write = |words: &str| Item::Content {
        content: text(words, None, vec![], vec![], false),
    };
    let blocked = |ana: &Device| {
        let core = ana.session.core();
        let talk = core.store.talk(&private).unwrap().unwrap();
        view::conversation(&core, &talk).unwrap().unwrap().blocked
    };
    assert_eq!(blocked(&ana).as_deref(), Some(words));
    let error = ana.session.queue(&private, write("x")).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.message.as_str()),
        ("OTHER_VERSION", words)
    );
    let file = ana.session.put_file(&private, "a", "a/b", None, b"a", 10);
    assert_eq!(file.await.unwrap_err().message, words);
    let rename = Op::Rename { name: "x".into() };
    let refused = ana.session.change_conversation(&private, rename).await;
    assert_eq!(refused.unwrap_err().message, words);
    // What was said is still there, and it stays closed after a change that is known.
    assert_eq!(ana.said(&private), ["ana: before"]);
    give(
        &ana,
        &private,
        change(&ana, json!({ "op": "rename", "name": "money" })),
    );
    let now = ana.session.conversation(&private).unwrap();
    assert_eq!((now.name.as_str(), now.newer), ("money", true));
    let ana = ana.restart(false);
    assert_eq!(blocked(&ana).as_deref(), Some(words));

    // An open channel stays open: nobody encrypts to who is in it.
    let general = ana.general();
    let body = json!({ "is": "op", "change": { "op": "guests", "people": [] } });
    give(&ana, &general, from_later(&bia, &general, body).1);
    ana.session.queue(&general, write("y")).unwrap();
    assert_eq!(ana.count("SELECT count(*) FROM unknown"), 1);
}

/// As the machine of somebody whose version did not know what `Add` is.
fn forget_the_last_change(folder: &std::path::Path, id: &str, noticed: bool) {
    let db = Connection::open(folder.join("chat.db")).unwrap();
    let state: String = db
        .query_row("SELECT state FROM conversations WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    let mut state: Value = serde_json::from_str(&state).unwrap();
    state["members"] = json!(["ana", "bia"]);
    state["ever"] = json!(["ana", "bia"]);
    if noticed {
        state["newer"] = json!(true);
    } else {
        state["last"] = db
            .query_row(
                "SELECT value FROM meta WHERE key = 'test_before'",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
            .into();
    }
    db.execute(
        "UPDATE conversations SET state = ?2 WHERE id = ?1",
        params![id, state.to_string()],
    )
    .unwrap();
    db.execute(
        "DELETE FROM messages WHERE conversation = ?1 AND (person = 'caio' OR change LIKE '%\"add\"%')",
        [id],
    )
    .unwrap();
    db.execute_batch("UPDATE meta SET value = '0.0.1' WHERE key = 'read_by'")
        .unwrap();
}

#[tokio::test]
async fn the_version_that_knows_the_change_opens_the_channel_again() {
    for noticed in [true, false] {
        let hub = Hub::new();
        let (ana, bia, caio, private) = private(&hub).await;
        ana.say(&private, "before").await;
        let last = ana.session.conversation(&private).unwrap().last;
        ana.session.core().store.set("test_before", &last).unwrap();
        bia.hear().await;
        let added = people(&["caio"]);
        bia.session.add_people(&private, &added).await.unwrap();
        caio.hear().await;
        caio.say(&private, "thanks").await;
        ana.hear().await;
        let before = seen(&ana);

        let ana = {
            let folder = ana.folder.clone();
            ana.disconnect();
            forget_the_last_change(&folder, &private, noticed);
            if noticed {
                ana.restart(true)
            } else {
                // The first release did not even notice.
                as_the_first_release(&folder);
                ana.restart(true)
            }
        };
        ana.session.enter().await.unwrap();
        assert_eq!(ana.said(&private), ["ana: before"]);
        ana.session.read_all_again().await.unwrap();
        let now = ana.session.conversation(&private).unwrap();
        assert!(now.members.contains("caio") && !now.newer);
        assert_same(&seen(&ana), &before);
        ana.say(&private, "welcome").await;
        caio.hear().await;
        assert_eq!(caio.said(&private).last().unwrap(), "ana: welcome");
    }
}

/// While a conversation is read again, a server leaves out that somebody was taken out, and says things twice.
#[tokio::test]
async fn reading_again_takes_nobody_back_in() {
    let hub = Hub::new();
    let (ana, bia, _caio, private) = private(&hub).await;
    let added = people(&["caio"]);
    ana.session.add_people(&private, &added).await.unwrap();
    let first = ana.say(&private, "a word").await;
    bia.hear().await;
    let pin = |on| Content::Pin {
        target: first.clone(),
        on,
    };
    bia.send(&private, pin(false)).await;
    bia.send(&private, pin(true)).await;
    ana.hear().await;
    let person = "caio".to_owned();
    ana.session
        .change_conversation(&private, Op::Remove { person })
        .await
        .unwrap();
    ana.say(&private, "without caio").await;

    let ask = json!({ "conversation": private });
    let answer = ana.line.call(ENTRIES, ask).await.unwrap();
    let answer: EntriesAnswer = serde_json::from_value(answer).unwrap();
    let mut entries: Vec<Stored> = answer
        .entries
        .into_iter()
        .filter(|e| !e.signed.as_ref().unwrap().payload.contains("\"remove\""))
        .collect();
    // The first of the two pins once more, as the last of all.
    let sealed: Vec<Stored> = entries
        .iter()
        .filter(|e| e.signed.as_ref().unwrap().payload.contains("\"bia\""))
        .filter(|e| e.signed.as_ref().unwrap().payload.contains("\"sealed\""))
        .cloned()
        .collect();
    entries.push(sealed[0].clone());
    for (seq, entry) in (1..).zip(&mut entries) {
        entry.seq = seq;
    }
    let before = ana.session.conversation(&private).unwrap();
    let ana = updated(ana).await;
    ana.session.set_remote(Some(Arc::new(Tape {
        line: ana.line.clone(),
        of: private.clone(),
        entries,
    })));
    ana.session.read_all_again().await.unwrap();
    let now = ana.session.conversation(&private).unwrap();
    assert_eq!((now.members, now.last), (before.members, before.last));
    let core = ana.session.core();
    let shown = view::one(&core, &private, &first).unwrap().unwrap();
    assert!(shown.pinned.is_some());
    assert_eq!(
        core.store
            .page(&private, None, 100)
            .unwrap()
            .iter()
            .filter(|m| m.change.is_none())
            .count(),
        2
    );
}

#[tokio::test]
async fn an_older_server_is_not_sent_what_it_refuses() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let (general, direct) = (
        ana.general(),
        ana.session.open_direct(&people(&["bia"])).await.unwrap(),
    );
    ana.session.set_features(&[]).unwrap();
    for (conversation, taken) in [(&general, false), (&direct, true)] {
        let target = ana.say(conversation, "here").await;
        let pin = Content::Pin {
            target: target.clone(),
            on: true,
        };
        let long = Content::React {
            target: target.clone(),
            emoji: ":a_party_of_the_team:".into(),
            on: true,
        };
        for content in [pin, long, Content::Bookmarks { items: vec![] }] {
            let sent = ana.session.queue(conversation, Item::Content { content });
            assert_eq!(
                sent.map_err(|e| e.code),
                if taken {
                    sent_id(&ana)
                } else {
                    Err("SERVER_OLD".into())
                }
            );
        }
        // What only adds to a message goes anywhere.
        let plain = Content::Text(Text {
            text: "x".into(),
            me: true,
            previews: vec![preview("a")],
            ..Text::default()
        });
        ana.send(conversation, plain).await;
    }
}

fn sent_id(device: &Device) -> Result<String, String> {
    Ok(device
        .session
        .core()
        .store
        .outbox()
        .unwrap()
        .pop()
        .unwrap()
        .id)
}
