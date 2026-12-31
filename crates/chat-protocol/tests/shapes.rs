//! What is written stays readable: the texts of the first release by this one, this one's by the first release, and
//! what a later one writes by both.

use iii_chat_protocol::api::{Event, Hello, PEOPLE, UNKNOWN, Welcome};
use iii_chat_protocol::conversation::{Conversation, Kind, Op, direct_id};
use iii_chat_protocol::entry::{
    App, Author, Body, Bookmark, Content, ENTRY_DOMAIN, Entry, FileRef, Forward, MAX_EMOJI_IMAGE,
    MAX_PERSONAL, MAX_PREVIEW_IMAGE, Preview, Text, line,
};
use iii_chat_protocol::keys::{DataKey, MachineKeys, MachineKind};
use iii_chat_protocol::people::{About, Doing, ProfileSet};
use iii_chat_protocol::{PROTOCOL, Res, Signed};
use serde::Deserialize;
use serde_json::{Value, json};

const ID: &str = "7b0f6c1e-0000-4000-8000-00000000000a";

/// How the first release reads a content, word for word.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(dead_code)]
enum First {
    Text {
        text: String,
        #[serde(default)]
        thread: Option<String>,
        #[serde(default)]
        files: Vec<FileRef>,
        #[serde(default)]
        mentions: Vec<String>,
        #[serde(default)]
        agent: bool,
    },
    Edit {
        target: String,
        text: String,
        #[serde(default)]
        mentions: Vec<String>,
    },
    React {
        target: String,
        emoji: String,
        on: bool,
    },
}

fn picture(size: u64) -> FileRef {
    FileRef {
        id: ID.into(),
        name: "party.png".into(),
        mime: "image/png".into(),
        size,
        sha256: String::new(),
        key: None,
        width: None,
        height: None,
    }
}

fn preview() -> Preview {
    Preview {
        url: "https://iii.dev/docs".into(),
        title: "iii".into(),
        text: "One engine".into(),
        site: "iii.dev".into(),
        image: Some(picture(1)),
    }
}

fn full() -> Text {
    Text {
        text: "look".into(),
        thread: Some(ID.into()),
        also: true,
        me: true,
        here: true,
        previews: vec![preview()],
        forward: Some(Forward {
            conversation: "c_1".into(),
            message: ID.into(),
            person: "ana".into(),
            at: 1,
        }),
        app: Some(App {
            name: "Deploys".into(),
            icon: "🚀".into(),
        }),
        ..Text::default()
    }
}

fn author<'a>(keys: &'a MachineKeys, conversation: &'a str) -> Author<'a> {
    Author {
        keys,
        person: "ana",
        conversation,
        id: ID,
        at: 1,
    }
}

/// An entry as a version that knows more would sign it.
fn newer(keys: &MachineKeys, body: Value) -> (Res<Entry>, Signed) {
    let entry = json!({ "v": PROTOCOL, "conversation": "c_1", "id": ID, "person": "ana", "machine": keys.id(), "at": 1,
        "body": body });
    let signed = Signed::make(keys, ENTRY_DOMAIN, &entry).unwrap();
    let key = keys.machine("Laptop", MachineKind::Machine).sign_key;
    (Entry::check(&signed, &key), signed)
}

fn read(value: Value) -> Content {
    Content::read(&value.to_string()).unwrap()
}

#[test]
fn a_plain_message_is_written_as_the_first_release_wrote_it() {
    let content = Content::Text(Text {
        text: "hello".into(),
        mentions: vec!["bia".into()],
        ..Text::default()
    });
    let written = serde_json::to_value(&content).unwrap();
    assert_eq!(
        written,
        json!({ "type": "text", "text": "hello", "mentions": ["bia"] })
    );
    assert_eq!(read(written), content);
}

#[test]
fn the_first_release_reads_a_message_with_everything_new_in_it() {
    let content = Content::Text(full());
    content.check().unwrap();
    let written = serde_json::to_string(&content).unwrap();
    assert_eq!(Content::read(&written).unwrap(), content);
    let First::Text { text, thread, .. } = serde_json::from_str(&written).unwrap() else {
        panic!("a message is a message");
    };
    assert_eq!((text.as_str(), thread.as_deref()), ("look", Some(ID)));

    let edit = Content::Edit {
        target: ID.into(),
        text: "look".into(),
        mentions: vec![],
        previews: Some(vec![]),
    };
    let written = serde_json::to_value(&edit).unwrap();
    // An empty list takes the previews away; none at all leaves them.
    assert_eq!(written["previews"], json!([]));
    assert_eq!(read(written.clone()), edit);
    assert!(matches!(
        serde_json::from_value(written).unwrap(),
        First::Edit { .. }
    ));
}

#[test]
fn a_kind_that_is_not_known_is_read_as_such_and_never_written() {
    let poll = json!({ "type": "poll", "question": "Lunch?", "options": ["a", { "deep": [1] }] });
    let content = read(poll.clone());
    assert_eq!(content, Content::Unknown);
    content.check().unwrap();
    assert!(content.is_new());

    let keys = MachineKeys::generate();
    let written = author(&keys, "c_1").content(Kind::Open, None, &content);
    assert!(written.is_err());

    let (entry, _) = newer(&keys, json!({ "is": "open", "content": poll }));
    assert_eq!(
        entry.unwrap().body,
        Body::Open {
            content: Content::Unknown
        }
    );
    let body: Body = serde_json::from_value(json!({ "is": "dance", "with": 1 })).unwrap();
    assert_eq!(body, Body::Unknown);
    let op: Op = serde_json::from_value(json!({ "op": "guests", "people": [] })).unwrap();
    assert_eq!(op, Op::Unknown);
    // A field this version does not know, in a kind that it does.
    assert_eq!(
        read(json!({ "type": "react", "target": ID, "emoji": "👍", "on": true, "size": 3 })),
        Content::React {
            target: ID.into(),
            emoji: "👍".into(),
            on: true
        }
    );
    assert!(Content::read("{\"no\":\"type\"}").is_err());
}

#[test]
fn a_sealed_entry_opens_to_the_text_it_was() {
    let keys = MachineKeys::generate();
    let key = DataKey::generate();
    let content = Content::Pin {
        target: ID.into(),
        on: true,
    };
    let signed = author(&keys, "d_1")
        .content(Kind::Direct, Some((1, &key)), &content)
        .unwrap();
    let entry: Entry = signed.read().unwrap();
    let plain = entry.unseal(&key).unwrap();
    assert_eq!(plain, serde_json::to_string(&content).unwrap());
    assert_eq!(entry.open(&key).unwrap(), content);
}

/// The descriptions of a function are made from these: the kind that stands for all others does not break them.
#[test]
fn every_shape_has_a_schema() {
    for schema in [
        schemars::schema_for!(Content),
        schemars::schema_for!(Body),
        schemars::schema_for!(Op),
        schemars::schema_for!(Event),
    ] {
        serde_json::to_string(&schema).unwrap();
    }
}

fn refused(content: Content) {
    assert!(content.check().is_err(), "{content:?}");
}

#[test]
fn a_message_has_bounds() {
    let message = |change: fn(&mut Text)| {
        let mut text = full();
        change(&mut text);
        Content::Text(text)
    };
    refused(message(|t| t.thread = None));
    refused(message(|t| t.previews = vec![preview(); 4]));
    refused(message(|t| {
        t.previews[0].url = "javascript:alert(1)".into()
    }));
    refused(message(|t| t.previews[0].url = "file:///etc/passwd".into()));
    refused(message(|t| t.previews[0].title = "x".repeat(301)));
    refused(message(|t| t.previews[0].title = "gpj.\u{202e}exe".into()));
    refused(message(|t| t.previews[0].text = "two\nlines".into()));
    refused(message(|t| {
        t.previews[0].image = Some(picture(MAX_PREVIEW_IMAGE + 1));
    }));
    refused(message(|t| {
        let mut film = picture(1);
        film.mime = "video/mp4".into();
        t.previews[0].image = Some(film);
    }));
    refused(message(|t| {
        t.forward.as_mut().unwrap().message = "../x".into();
    }));
    refused(message(|t| t.app.as_mut().unwrap().name = " ".into()));
    refused(message(|t| t.app.as_mut().unwrap().icon = "🚀 go".into()));
    refused(Content::Edit {
        target: ID.into(),
        text: "x".into(),
        mentions: vec![],
        previews: Some(vec![preview(); 4]),
    });
}

#[test]
fn the_new_kinds_have_bounds() {
    let bookmark = |url: &str| Bookmark {
        title: "Plan".into(),
        url: url.into(),
    };
    let bookmarks = |items| Content::Bookmarks { items };
    bookmarks(vec![bookmark("iii://storage/a"); 20])
        .check()
        .unwrap();
    refused(bookmarks(vec![bookmark("https://a.b"); 21]));
    for url in [
        "javascript:alert(1)",
        "data:text/html,x",
        "https://a b",
        "a.b",
    ] {
        refused(bookmarks(vec![bookmark(url)]));
    }
    let emoji = |name: &str, size| Content::Emoji {
        name: name.into(),
        file: Some(picture(size)),
    };
    emoji("party_parrot-2", MAX_EMOJI_IMAGE).check().unwrap();
    refused(emoji("party_parrot-2", MAX_EMOJI_IMAGE + 1));
    for name in ["", "Party", "olá", "a b", ":a:", &"x".repeat(33)] {
        refused(emoji(name, 1));
    }
    let react = |emoji: &str| Content::React {
        target: ID.into(),
        emoji: emoji.into(),
        on: true,
    };
    react(&format!(":{}:", "x".repeat(32))).check().unwrap();
    refused(react(&format!(":{}:", "x".repeat(33))));
    assert!(!react("👍").is_new());
    assert!(react(":a_name_longer_than_16:").is_new());

    let personal = |key: &str, size: usize| Content::Personal {
        key: key.into(),
        value: Some(json!("x".repeat(size))),
    };
    personal("draft:c_1", MAX_PERSONAL - 2).check().unwrap();
    refused(personal("draft:c_1", MAX_PERSONAL - 1));
    refused(personal("", 1));
    refused(personal("a key", 1));
    refused(personal(&"x".repeat(201), 1));
}

fn talk(kind: Kind, members: &[&str], main: bool) -> Conversation {
    let mut conversation = Conversation {
        id: "c_1".into(),
        kind,
        name: String::new(),
        topic: String::new(),
        main,
        members: members.iter().map(|m| (*m).to_owned()).collect(),
        ever: Default::default(),
        archived: false,
        created_by: members[0].into(),
        created_at: 1,
        last: String::new(),
        newer: false,
    };
    if kind == Kind::Direct {
        conversation.id = direct_id(members.iter().copied());
    }
    conversation
}

#[test]
fn what_is_ones_own_goes_to_nobody_else() {
    let personal = Content::Personal {
        key: "prefs".into(),
        value: None,
    };
    personal.fits(&talk(Kind::Direct, &["ana"], false)).unwrap();
    for other in [
        talk(Kind::Direct, &["ana", "bia"], false),
        talk(Kind::Private, &["ana"], false),
        talk(Kind::Open, &["ana"], true),
    ] {
        assert!(personal.fits(&other).is_err());
    }
    let emoji = Content::Emoji {
        name: "party".into(),
        file: None,
    };
    emoji.fits(&talk(Kind::Open, &["ana"], true)).unwrap();
    assert!(emoji.fits(&talk(Kind::Open, &["ana"], false)).is_err());

    let keys = MachineKeys::generate();
    let written = author(&keys, "c_1").content(Kind::Open, None, &personal);
    assert!(written.is_err());
}

#[test]
fn a_change_that_is_not_known_moves_the_order_on_and_closes_the_channel() {
    let keys = MachineKeys::generate();
    let change = |after: &str| {
        let guests = json!({ "op": "guests", "people": ["caio"] });
        let (entry, signed) = newer(
            &keys,
            json!({ "is": "op", "change": guests, "after": after }),
        );
        (entry.unwrap(), signed)
    };
    let mut private = talk(Kind::Private, &["ana"], false);
    private.last = "one".into();
    let (late, signed) = change("zero");
    assert!(private.pass_over(&late, &signed).is_err());
    let (entry, signed) = change("one");
    // Who can check it refuses it: a server.
    assert!(Conversation::follow(Some(&private), &entry, &signed).is_err());
    let next = private.pass_over(&entry, &signed).unwrap();
    assert!(next.newer && next.last != private.last);
    assert_eq!(next.members, private.members);
    // One that was stored by the first release has no such mark.
    let mut stored = serde_json::to_value(&private).unwrap();
    assert!(stored.get("newer").is_none());
    stored["later_field"] = json!(1);
    assert_eq!(
        serde_json::from_value::<Conversation>(stored).unwrap(),
        private
    );
}

#[test]
fn both_sides_say_what_they_do_and_need_not() {
    let old: Hello =
        serde_json::from_value(json!({ "token": "t", "protocol": 1, "client": ID })).unwrap();
    assert!(old.features.is_empty());
    let new = Hello::new("t".into(), ID.into(), None, None);
    assert_eq!(new.features, [UNKNOWN, PEOPLE]);
    let old: Welcome =
        serde_json::from_value(json!({ "name": "ana", "protocol": 1, "version": "0.1.0",
        "boot": "b", "now": 1, "machine": null, "max_file_bytes": 1 }))
        .unwrap();
    assert!(old.features.is_empty());
}

#[test]
fn words_from_elsewhere_become_one_line() {
    assert_eq!(
        line("  two\n\tlines \u{202e}here\u{0}", 100),
        "two lines here"
    );
    assert_eq!(line("abc def", 4), "abc");
    assert_eq!(line("👩‍💻", 10), "👩‍💻");
}

#[test]
fn what_a_person_says_of_themselves_has_bounds() {
    let doing = |emoji: &str, text: &str| Doing {
        emoji: emoji.into(),
        text: text.into(),
        until: None,
    };
    for emoji in ["📅", "1️⃣", "🇧🇷", "👩‍💻", ":party_parrot-2:"] {
        doing(emoji, &"x".repeat(100)).check().unwrap();
    }
    for emoji in ["", "hello", "📅 📅", "📅\u{202e}", ":Party:"] {
        assert!(doing(emoji, "").check().is_err(), "{emoji}");
    }
    assert!(doing("📅", &"x".repeat(101)).check().is_err());
    assert!(doing("📅", "two\nlines").check().is_err());

    let profile = |title: &str, zone: &str| {
        let (title, zone) = (Some(title.to_owned()), Some(zone.to_owned()));
        ProfileSet {
            title,
            zone,
            paused_until: None,
        }
        .check()
    };
    profile("Designer", "America/Argentina/ComodRivadavia").unwrap();
    profile("", "").unwrap();
    assert!(profile(&"x".repeat(101), "UTC").is_err());
    assert!(profile("two\nlines", "UTC").is_err());
    assert!(profile("", "../etc/passwd").is_err());
    assert!(profile("", &"x".repeat(65)).is_err());

    // Who reads holds to the same, whatever the server sends.
    let about = About {
        status: Some(doing("📅", "two\nlines")),
        title: "gpj.\u{202e}exe".into(),
        zone: "a zone".into(),
        paused_until: Some(5),
    };
    let nothing = About::default();
    assert_eq!(about.at(5), nothing);
    assert_eq!(about.at(4).paused_until, Some(5));
}
