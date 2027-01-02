//! The server against the people who use it and one who should not.

use std::collections::{BTreeMap, BTreeSet};

use iii_chat_protocol::api::{self, Event, Member, PersonGetAnswer, StateAnswer, Stored};
use iii_chat_protocol::chain::{Chain, LinkBody, PersonKey, create};
use iii_chat_protocol::conversation::{
    EpochKey, KeyBatch, Kind, Op, channel_id, direct_id, unnamed,
};
use iii_chat_protocol::entry::{
    Author, Body, Bookmark, Content, ENTRY_DOMAIN, Entry, FileRef, Text,
};
use iii_chat_protocol::keys::{DataKey, MachineKeys, MachineKind, SealKeys};
use iii_chat_protocol::people::{About, PRESENT_FOR_MS, PeopleNow};
use iii_chat_protocol::{Signed, codes, hash};
use iii_chat_server::people::{At, JOIN_MS};
use iii_chat_server::service::{Caller, Push, Service};
use iii_chat_server::store::Store;
use serde_json::{Value, json};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;

struct Person {
    name: &'static str,
    keys: MachineKeys,
    chain: Chain,
    secret: SealKeys,
}

struct World {
    folder: TempDir,
    service: Service,
    people: BTreeMap<&'static str, Person>,
}

fn member(name: &str) -> Member {
    Member {
        name: name.into(),
        display_name: name.to_uppercase(),
        active: true,
        ..Member::default()
    }
}

fn say(text: &str) -> Content {
    Content::Text(Text {
        text: text.into(),
        ..Text::default()
    })
}

fn creation(name: &str, kind: Kind, members: &[&str]) -> Op {
    // `name` tells two private channels apart here, and the server learns it of none.
    let salt = match kind {
        Kind::Direct => String::new(),
        Kind::Private => format!("0123456789abcdef-{name}"),
        Kind::Open => "0123456789abcdef".into(),
    };
    Op::Create {
        kind,
        name: match kind {
            Kind::Private => unnamed(&salt),
            _ => name.into(),
        },
        topic: String::new(),
        members: members.iter().map(ToString::to_string).collect(),
        main: false,
        salt,
    }
}

/// The id of the channel that `World::channel` makes with the same.
fn id_of(by: &str, name: &str, kind: Kind, members: &[&str]) -> String {
    channel_id(by, &creation(name, kind, members)).unwrap()
}

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl World {
    /// Ana, Bia and Caio are in the chat. Dani is on the team and never opened it.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let service = Service::open(folder.path(), 1024 * 1024).unwrap();
        service
            .set_team(["ana", "bia", "caio", "dani"].map(member).to_vec())
            .unwrap();
        let mut world = Self {
            folder,
            service,
            people: BTreeMap::new(),
        };
        for name in ["ana", "bia", "caio"] {
            let keys = MachineKeys::generate();
            let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
            let (links, chain, secret, boxes) =
                create(name, None, &keys, "Laptop", &recovery, NOW).unwrap();
            let person = Person {
                name,
                keys,
                chain,
                secret,
            };
            world.people.insert(name, person);
            world
                .from(
                    name,
                    None,
                    api::PERSON_CREATE,
                    json!({ "links": links, "boxes": boxes }),
                )
                .unwrap();
        }
        world
    }

    fn from(
        &self,
        name: &str,
        machine: Option<String>,
        call: &str,
        payload: Value,
    ) -> Result<(Value, Vec<Push>), String> {
        let caller = Caller {
            name: name.into(),
            machine,
            door: None,
        };
        self.service
            .call(&caller, call, payload, NOW)
            .map_err(|e| e.code)
    }

    fn call(&self, name: &str, call: &str, payload: Value) -> Result<(Value, Vec<Push>), String> {
        self.from(name, Some(self.people[name].keys.id()), call, payload)
    }

    fn at(&self, name: &str, call: &str, payload: Value, now: i64) -> Result<Value, String> {
        let caller = Caller {
            name: name.into(),
            machine: Some(self.people[name].keys.id()),
            door: None,
        };
        self.service
            .call(&caller, call, payload, now)
            .map(|(answer, pushes)| {
                assert!(pushes.is_empty(), "it is told with what else happens");
                answer
            })
            .map_err(|e| e.code)
    }

    fn people_now(&self, by: &str, now: i64) -> PeopleNow {
        serde_json::from_value(self.at(by, api::PRESENCE_GET, json!({}), now).unwrap()).unwrap()
    }

    /// These people's machines, as the door has them while they are connected.
    fn here(&self, names: &[&str]) -> BTreeSet<At> {
        let at = |name: &&str| ((*name).to_owned(), self.people[*name].keys.id());
        names.iter().map(at).collect()
    }

    fn news(&self, here: &[&str], now: i64) -> Vec<Value> {
        let pushes = self.service.people_news(&self.here(here), now).unwrap();
        let events = pushes.iter().map(|push| {
            let everyone = ["ana", "bia", "caio", "dani"].map(String::from);
            assert_eq!(push.to, BTreeSet::from(everyone));
            assert!(!push.open);
            json!(push.event)
        });
        events.collect()
    }

    fn author<'a>(&'a self, name: &str, conversation: &'a str, id: &'a str) -> Author<'a> {
        let person = &self.people[name];
        Author {
            keys: &person.keys,
            person: person.name,
            conversation,
            id,
            at: NOW,
        }
    }

    fn append(
        &self,
        name: &str,
        entry: Signed,
        keys: Vec<Signed>,
    ) -> Result<(Value, Vec<Push>), String> {
        self.call(name, api::APPEND, json!({ "entry": entry, "keys": keys }))
    }

    fn change(
        &self,
        name: &str,
        conversation: &str,
        change: Op,
        keys: Vec<Signed>,
    ) -> Result<Vec<Push>, String> {
        // As a machine that has read everything.
        let machine = Some(self.people[name].keys.id());
        let read = json!({ "conversation": conversation });
        let read = self.from(name, machine, api::ENTRIES, read);
        let after = read.ok().and_then(|(answer, _)| {
            let entries: Vec<Stored> = serde_json::from_value(answer["entries"].clone()).unwrap();
            let op = |s: &Signed| matches!(s.read::<Entry>().unwrap().body, Body::Op { .. });
            let last = entries.into_iter().filter_map(|e| e.signed).rfind(op)?;
            Some(hash(&[last.payload.as_bytes()]))
        });
        let entry = self
            .author(name, conversation, &id())
            .sign(Body::Op { change, after })
            .unwrap();
        self.append(name, entry, keys).map(|(_, pushes)| pushes)
    }

    fn batch(
        &self,
        by: &str,
        conversation: &str,
        epoch: u32,
        key: &DataKey,
        to: &[&str],
    ) -> Signed {
        let chains = to.iter().map(|name| &self.people[name].chain);
        KeyBatch::make(
            &self.people[by].keys,
            by,
            conversation,
            EpochKey {
                epoch,
                key,
                after: 0,
            },
            chains,
            NOW,
        )
        .unwrap()
    }

    fn channel(
        &self,
        by: &str,
        name: &str,
        kind: Kind,
        members: &[&str],
        keys: Vec<Signed>,
        id: &str,
    ) -> Result<Vec<Push>, String> {
        self.change(by, id, creation(name, kind, members), keys)
    }

    fn direct(&self) -> (String, DataKey) {
        let id = direct_id(["ana", "bia"]);
        let key = DataKey::generate();
        let keys = vec![self.batch("ana", &id, 1, &key, &["ana", "bia"])];
        self.channel("ana", "", Kind::Direct, &["ana", "bia"], keys, &id)
            .unwrap();
        (id, key)
    }

    fn state(&self, name: &str) -> StateAnswer {
        serde_json::from_value(self.call(name, api::STATE, json!({})).unwrap().0).unwrap()
    }

    fn entries(&self, name: &str, conversation: &str) -> Vec<Stored> {
        let (answer, _) = self
            .call(name, api::ENTRIES, json!({ "conversation": conversation }))
            .unwrap();
        serde_json::from_value(answer["entries"].clone()).unwrap()
    }
}

fn told(pushes: &[Push]) -> Vec<(&'static str, Vec<&str>)> {
    pushes
        .iter()
        .map(|push| {
            let kind = match push.event {
                Event::State { .. } => "state",
                Event::Entry { .. } => "entry",
                Event::Read { .. } => "read",
                Event::Typing { .. } => "typing",
                Event::Presence { .. } => "presence",
                Event::Person { .. } => "person",
            };
            (kind, push.to.iter().map(String::as_str).collect())
        })
        .collect()
}

#[test]
fn a_direct_message_is_told_and_shown_only_to_its_people() {
    let world = World::new();
    let (chat, key) = world.direct();
    let secret = "my salary is 12345";
    let entry = world
        .author("ana", &chat, &id())
        .content(Kind::Direct, Some((1, &key)), &say(secret))
        .unwrap();
    let (_, pushes) = world.append("ana", entry, vec![]).unwrap();
    assert_eq!(told(&pushes), [("entry", vec!["ana", "bia"])]);

    assert_eq!(world.state("bia").heads[&chat], 2);
    assert!(!world.state("caio").heads.contains_key(&chat));
    assert!(world.state("caio").full.unwrap().keys.is_empty());
    for call in [api::ENTRIES, api::READ, api::MUTE, api::TYPING] {
        let ask = json!({ "conversation": chat, "seq": 1, "muted": true });
        assert_eq!(
            world.call("caio", call, ask).unwrap_err(),
            "NOT_FOUND",
            "{call}"
        );
    }

    let got = &world.entries("bia", &chat)[1];
    let ana = world.people["ana"]
        .chain
        .active(&world.people["ana"].keys.id())
        .unwrap();
    let entry = Entry::check(got.signed.as_ref().unwrap(), &ana.sign_key).unwrap();
    assert_eq!(entry.open(&key).unwrap(), say(secret));

    // Nothing on the disk has the text.
    let mut found = 0;
    for file in std::fs::read_dir(world.folder.path()).unwrap().flatten() {
        if file.path().is_file() {
            let bytes = std::fs::read(file.path()).unwrap();
            found += 1;
            assert!(
                !bytes.windows(6).any(|w| w == b"salary"),
                "{:?}",
                file.path()
            );
        }
    }
    assert!(found > 0);
}

#[test]
fn nobody_writes_as_another() {
    let world = World::new();
    let (chat, key) = world.direct();
    let (a, b) = (id(), id());
    let real = world
        .author("ana", &chat, &a)
        .content(Kind::Direct, Some((1, &key)), &say("hi"))
        .unwrap();
    // Bia sends what Ana signed; Bia signs as Ana.
    assert_eq!(world.append("bia", real, vec![]).unwrap_err(), "UNTRUSTED");
    let forged = Author {
        person: "ana",
        ..world.author("bia", &chat, &b)
    }
    .content(Kind::Direct, Some((1, &key)), &say("I quit"))
    .unwrap();
    assert_eq!(
        world.append("bia", forged, vec![]).unwrap_err(),
        "UNTRUSTED"
    );
    // A connection that did not prove a machine does nothing in the chat.
    assert_eq!(
        world.from("ana", None, api::STATE, json!({})).unwrap_err(),
        "MACHINE_NOT_IN_USE"
    );
    assert_eq!(
        world
            .call("ana", "chat-server::status", json!({}))
            .unwrap_err(),
        "NOT_ALLOWED"
    );
}

#[test]
fn a_private_conversation_takes_no_open_text() {
    let world = World::new();
    let (chat, key) = world.direct();
    let entry = world
        .author("ana", &chat, &id())
        .content(Kind::Open, None, &say("oops"))
        .unwrap();
    assert_eq!(world.append("ana", entry, vec![]).unwrap_err(), "INVALID");
    // Nor text under a key that is not the latest.
    let next = DataKey::generate();
    let batch = world.batch("bia", &chat, 2, &next, &["ana", "bia"]);
    let (_, pushes) = world
        .call("bia", api::KEYS_ADD, json!({ "keys": [batch] }))
        .unwrap();
    assert_eq!(told(&pushes), [("state", vec!["ana", "bia"])]);
    let old = world
        .author("ana", &chat, &id())
        .content(Kind::Direct, Some((1, &key)), &say("x"))
        .unwrap();
    assert_eq!(world.append("ana", old, vec![]).unwrap_err(), "KEY_OLD");
    // Two machines that change the key at once: the first wins.
    let other = world.batch("ana", &chat, 2, &DataKey::generate(), &["ana", "bia"]);
    assert_eq!(
        world
            .call("ana", api::KEYS_ADD, json!({ "keys": [other] }))
            .unwrap_err(),
        "KEY_EXISTS"
    );
    // Caio is given no key, by nobody.
    let leak = world.batch("ana", &chat, 2, &next, &["caio"]);
    assert_eq!(
        world
            .call("ana", api::KEYS_ADD, json!({ "keys": [leak] }))
            .unwrap_err(),
        "CHANGED_MEANWHILE"
    );
}

#[test]
fn a_new_member_of_a_private_channel_gets_every_key() {
    let world = World::new();
    let chat = &id_of("ana", "plans", Kind::Private, &["ana", "bia"]);
    let (first, second) = (DataKey::generate(), DataKey::generate());
    let all = ["ana", "bia"];
    assert_eq!(
        world
            .channel("ana", "plans", Kind::Private, &all, vec![], chat)
            .unwrap_err(),
        "NOT_IN_CHAT",
        "no channel without keys for its members"
    );
    world
        .channel(
            "ana",
            "plans",
            Kind::Private,
            &all,
            vec![world.batch("ana", chat, 1, &first, &all)],
            chat,
        )
        .unwrap();
    world
        .call(
            "ana",
            api::KEYS_ADD,
            json!({ "keys": [world.batch("ana", chat, 2, &second, &all)] }),
        )
        .unwrap();

    let add = |who: &str| Op::Add {
        people: vec![who.into()],
    };
    let one = vec![world.batch("bia", chat, 1, &first, &["caio"])];
    assert_eq!(
        world.change("bia", chat, add("caio"), one).unwrap_err(),
        "NOT_IN_CHAT"
    );
    let both = vec![
        world.batch("bia", chat, 1, &first, &["caio"]),
        world.batch("bia", chat, 2, &second, &["caio"]),
    ];
    let pushes = world.change("bia", chat, add("caio"), both).unwrap();
    assert_eq!(told(&pushes)[0], ("state", vec!["ana", "bia", "caio"]));
    let given = world.state("caio").full.unwrap().keys;
    let batches = given.iter().map(|k| k.signed.read::<KeyBatch>().unwrap());
    let to_caio = batches.filter(|b| b.grants.iter().any(|g| g.person == "caio"));
    assert_eq!(to_caio.map(|b| b.epoch).collect::<Vec<_>>(), [1, 2]);

    // Dani is on the team without a key yet; a stranger is not on it.
    assert_eq!(
        world.change("ana", chat, add("dani"), vec![]).unwrap_err(),
        "NOT_IN_CHAT"
    );
    assert_eq!(
        world.change("ana", chat, add("eva"), vec![]).unwrap_err(),
        "NOT_ON_TEAM"
    );

    // Who is taken out hears of it and reads no more.
    let pushes = world
        .change(
            "ana",
            chat,
            Op::Remove {
                person: "caio".into(),
            },
            vec![],
        )
        .unwrap();
    assert_eq!(told(&pushes)[0], ("state", vec!["ana", "bia", "caio"]));
    assert_eq!(told(&pushes)[1], ("entry", vec!["ana", "bia"]));
    assert!(!world.state("caio").heads.contains_key(chat));
}

/// Whoever reads what the server keeps is not to learn what a private channel is about, so it takes no name that tells.
#[test]
fn a_private_channel_has_no_name_here() {
    let world = World::new();
    let all = ["ana", "bia"];
    let key = DataKey::generate();
    let make = |name: &str, topic: &str| {
        let salt = "0123456789abcdef".to_owned();
        let create = Op::Create {
            kind: Kind::Private,
            name: if name.is_empty() {
                unnamed(&salt)
            } else {
                name.into()
            },
            topic: topic.into(),
            members: all.map(str::to_owned).to_vec(),
            main: false,
            salt,
        };
        let id = channel_id("ana", &create).unwrap();
        let keys = vec![world.batch("ana", &id, 1, &key, &all)];
        world.change("ana", &id, create, keys).map(|_| id)
    };
    for (name, topic) in [
        ("layoffs", ""),
        ("", "Who goes"),
        ("private-0123456789abcdef", ""),
    ] {
        assert_eq!(make(name, topic).unwrap_err(), "OTHER_VERSION", "{name}");
    }
    let chat = &make("", "").unwrap();
    let rename = Op::Rename {
        name: "layoffs".into(),
    };
    let topic = Op::Topic {
        topic: "Who goes".into(),
    };
    for change in [rename, topic] {
        let refused = world.change("ana", chat, change, vec![]);
        assert_eq!(refused.unwrap_err(), "OTHER_VERSION");
    }
    // What is no name still goes.
    world.change("ana", chat, Op::Archive, vec![]).unwrap();
    world.change("bia", chat, Op::Restore, vec![]).unwrap();
}

#[test]
fn an_open_channel_is_read_by_the_team_and_written_by_who_joined() {
    let world = World::new();
    let chat = &id_of("ana", "general", Kind::Open, &["ana"]);
    let two = id_of("bia", "general", Kind::Open, &["bia"]);
    let pushes = world
        .channel("ana", "general", Kind::Open, &["ana"], vec![], chat)
        .unwrap();
    assert_eq!(told(&pushes)[0].1, ["ana", "bia", "caio", "dani"]);
    assert_eq!(
        world
            .channel("bia", "general", Kind::Open, &["bia"], vec![], &two)
            .unwrap_err(),
        "NAME_TAKEN"
    );
    let hello = || {
        world
            .author("bia", chat, &id())
            .content(Kind::Open, None, &say("hello"))
            .unwrap()
    };
    assert_eq!(
        world.append("bia", hello(), vec![]).unwrap_err(),
        "NOT_ALLOWED"
    );
    world.change("bia", chat, Op::Join, vec![]).unwrap();
    world.append("bia", hello(), vec![]).unwrap();
    assert_eq!(world.entries("caio", chat).len(), 3);
    let (_, pushes) = world
        .call("bia", api::TYPING, json!({ "conversation": chat }))
        .unwrap();
    assert_eq!(told(&pushes), [("typing", vec!["ana"])]);
}

#[test]
fn sending_twice_keeps_one_and_deleting_erases() {
    let world = World::new();
    let chat = &id_of("ana", "general", Kind::Open, &["ana", "bia"]);
    world
        .channel("ana", "general", Kind::Open, &["ana", "bia"], vec![], chat)
        .unwrap();
    let message = id();
    let entry = world
        .author("ana", chat, &message)
        .content(Kind::Open, None, &say("wrong window"))
        .unwrap();
    let first = world.append("ana", entry.clone(), vec![]).unwrap().0;
    let (again, pushes) = world.append("ana", entry, vec![]).unwrap();
    assert_eq!(
        (first["seq"].clone(), pushes.len()),
        (again["seq"].clone(), 0)
    );

    let file = id();
    let put = json!({ "conversation": chat, "id": file, "index": 0, "total": 1, "data": "aGk" });
    world.call("ana", api::FILE_PUT, put).unwrap();
    let get = json!({ "conversation": chat, "id": file, "index": 0 });
    assert_eq!(
        world.call("bia", api::FILE_GET, get.clone()).unwrap().0["data"],
        "aGk"
    );

    let delete = |name: &str| {
        let body = Body::Delete {
            edits: vec![],
            target: message.clone(),
            files: vec![file.clone()],
        };
        world.author(name, chat, &id()).sign(body).unwrap()
    };
    assert_eq!(
        world.append("bia", delete("bia"), vec![]).unwrap_err(),
        "NOT_ALLOWED"
    );
    world.append("ana", delete("ana"), vec![]).unwrap();
    let entries = world.entries("bia", chat);
    assert_eq!(
        entries
            .iter()
            .map(|e| e.signed.is_some())
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    assert_eq!(
        world.call("bia", api::FILE_GET, get).unwrap_err(),
        "FILE_GONE"
    );
    assert_eq!(world.service.counts().unwrap(), (3, 1, 1, 0));
}

#[test]
fn a_file_stays_in_its_conversation_and_under_the_limit() {
    let world = World::new();
    let (chat, _) = world.direct();
    let file = id();
    let put = |name: &str, total: u32, id: &str| {
        let put =
            json!({ "conversation": chat, "id": id, "index": 0, "total": total, "data": "aGk" });
        world.call(name, api::FILE_PUT, put).map(drop)
    };
    put("ana", 1, &file).unwrap();
    assert_eq!(
        put("bia", 1, &file).unwrap_err(),
        "INVALID",
        "somebody else's id"
    );
    assert_eq!(put("caio", 1, &id()).unwrap_err(), "NOT_FOUND");
    assert_eq!(put("ana", 9, &id()).unwrap_err(), "FILE_TOO_LARGE");
    assert_eq!(put("ana", 1, "../../etc/passwd").unwrap_err(), "INVALID");
    let get = json!({ "conversation": chat, "id": file, "index": 0 });
    assert_eq!(
        world.call("caio", api::FILE_GET, get).unwrap_err(),
        "NOT_FOUND"
    );
}

#[test]
fn a_file_that_no_message_has_is_taken_away_by_who_put_it() {
    let world = World::new();
    let open = id_of("ana", "general", Kind::Open, &["ana", "bia"]);
    world
        .channel("ana", "general", Kind::Open, &["ana", "bia"], vec![], &open)
        .unwrap();
    let (sealed, _) = world.direct();
    for chat in [&open, &sealed] {
        let file = id();
        let put =
            json!({ "conversation": chat, "id": file, "index": 0, "total": 1, "data": "aGk" });
        world.call("ana", api::FILE_PUT, put).unwrap();
        let drop = |name: &str, chat: &str| {
            let drop = json!({ "conversation": chat, "id": file });
            world.call(name, api::FILE_DROP, drop).map(|(done, _)| done)
        };
        assert_eq!(drop("bia", chat).unwrap_err(), "NOT_ALLOWED");
        assert_eq!(drop("ana", "elsewhere").unwrap_err(), "NOT_ALLOWED");
        assert_eq!(world.service.counts().unwrap().3, 1);
        // Again, as when the answer was lost.
        for _ in 0..2 {
            assert_eq!(drop("ana", chat).unwrap(), json!({ "ok": true }));
        }
        assert_eq!(world.service.counts().unwrap().3, 0);
        let get = json!({ "conversation": chat, "id": file, "index": 0 });
        assert_eq!(
            world.call("ana", api::FILE_GET, get).unwrap_err(),
            "FILE_GONE"
        );
    }

    // What a message has stays, where the server can read it.
    let file = id();
    let put = json!({ "conversation": open, "id": file, "index": 0, "total": 1, "data": "aGk" });
    world.call("ana", api::FILE_PUT, put).unwrap();
    let content = Content::Text(Text {
        files: vec![FileRef {
            id: file.clone(),
            name: "a.txt".into(),
            mime: "text/plain".into(),
            size: 2,
            sha256: String::new(),
            key: None,
            width: None,
            height: None,
        }],
        ..Text::default()
    });
    let message = id();
    let entry = world.author("ana", &open, &message);
    let entry = entry.content(Kind::Open, None, &content).unwrap();
    world.append("ana", entry, vec![]).unwrap();
    let drop = json!({ "conversation": open, "id": file });
    assert_eq!(
        world.call("ana", api::FILE_DROP, drop).unwrap_err(),
        "FILE_IN_USE"
    );
}

#[test]
fn a_new_machine_asks_is_let_in_and_can_be_removed() {
    let mut world = World::new();
    let phone = MachineKeys::generate();
    let machine = phone.machine("Desktop", MachineKind::Machine);
    let ask = |person: &str| {
        let ask = api::Ask {
            person: person.into(),
            machine: machine.clone(),
            at: NOW,
        };
        json!({ "ask": Signed::make(&phone, api::ASK_DOMAIN, &ask).unwrap() })
    };
    assert_eq!(
        world
            .from("bia", None, api::MACHINE_ASK, ask("ana"))
            .unwrap_err(),
        "UNTRUSTED"
    );
    let (_, pushes) = world
        .from("ana", None, api::MACHINE_ASK, ask("ana"))
        .unwrap();
    assert_eq!(told(&pushes), [("state", vec!["ana"])]);
    assert_eq!(world.state("ana").full.unwrap().asks.len(), 1);
    assert!(world.state("bia").full.unwrap().asks.is_empty());

    let ana = world.people.get_mut("ana").unwrap();
    let keys = ana.keys.clone();
    let add = ana
        .chain
        .link(
            &keys,
            NOW,
            LinkBody::Add {
                machine: machine.clone(),
            },
        )
        .unwrap();
    ana.chain.push(&add).unwrap();
    let sealed = ana.chain.box_for(1, &ana.secret, &machine).unwrap();
    let bare = json!({ "links": [add], "boxes": [] });
    assert_eq!(
        world.call("ana", api::PERSON_EXTEND, bare).unwrap_err(),
        "INVALID",
        "a machine that would read nothing"
    );
    world
        .call(
            "ana",
            api::PERSON_EXTEND,
            json!({ "links": [add], "boxes": [sealed] }),
        )
        .unwrap();
    let state = world.state("ana").full.unwrap();
    assert!(state.asks.is_empty());

    let get = json!({ "machine": machine.id });
    let got: PersonGetAnswer =
        serde_json::from_value(world.from("ana", None, api::PERSON_GET, get).unwrap().0).unwrap();
    let chain = Chain::read("ana", got.record.unwrap().chains.last().unwrap()).unwrap();
    assert_eq!(
        chain.open_box(&phone, &got.boxes[0]).unwrap().public(),
        world.people["ana"].secret.public()
    );

    // Removed: refused from the next call on.
    let as_phone = || world.from("ana", Some(phone.id()), api::STATE, json!({}));
    assert!(as_phone().is_ok());
    let next = SealKeys::generate();
    let body = LinkBody::Remove {
        machine_id: phone.id(),
        person_key: PersonKey {
            epoch: 2,
            public: next.public(),
        },
    };
    let mut chain = world.people["ana"].chain.clone();
    let link = chain.link(&keys, NOW, body).unwrap();
    chain.push(&link).unwrap();
    let boxes: Vec<_> = chain
        .actives()
        .map(|m| chain.box_for(2, &next, m).unwrap())
        .collect();
    world
        .call(
            "ana",
            api::PERSON_EXTEND,
            json!({ "links": [link], "boxes": boxes }),
        )
        .unwrap();
    assert_eq!(as_phone().unwrap_err(), "MACHINE_NOT_IN_USE");
    assert_eq!(
        world
            .from("ana", None, api::MACHINE_ASK, ask("ana"))
            .unwrap_err(),
        "MACHINE_REMOVED"
    );
}

#[test]
fn a_machine_turned_away_does_not_come_back_with_other_keys() {
    let world = World::new();
    let as_guest = |door: &str, call: &str, payload: Value| {
        let caller = Caller {
            name: "ana".into(),
            machine: None,
            door: Some(door.into()),
        };
        let done = world.service.call(&caller, call, payload, NOW);
        done.map_err(|e| e.code)
    };
    let ask = |keys: &MachineKeys| {
        let ask = api::Ask {
            person: "ana".into(),
            machine: keys.machine("Desktop", MachineKind::Machine),
            at: NOW,
        };
        json!({ "ask": Signed::make(keys, api::ASK_DOMAIN, &ask).unwrap() })
    };
    let (guest, other) = (MachineKeys::generate(), MachineKeys::generate());
    as_guest("cafe", api::MACHINE_ASK, ask(&guest)).unwrap();
    let dismiss = json!({ "machine": guest.id() });
    world
        .call("ana", api::MACHINE_DISMISS, dismiss.clone())
        .unwrap();
    for (door, keys) in [("cafe", &guest), ("cafe", &other)] {
        let again = as_guest(door, api::MACHINE_ASK, ask(keys)).unwrap_err();
        assert_eq!(again, "MACHINE_REFUSED");
    }
    let get = json!({ "machine": guest.id() });
    assert_eq!(
        as_guest("elsewhere", api::PERSON_GET, get).unwrap_err(),
        "MACHINE_REFUSED"
    );
    // Only a machine that waits can be turned away: never one that is in, nor another person's.
    let own = json!({ "machine": world.people["ana"].keys.id() });
    world.call("ana", api::MACHINE_DISMISS, own).unwrap();
    assert!(world.call("ana", api::STATE, json!({})).is_ok());
    as_guest("home", api::MACHINE_ASK, ask(&other)).unwrap();
    let others = json!({ "machine": other.id() });
    world.call("bia", api::MACHINE_DISMISS, others).unwrap();
    assert_eq!(world.state("ana").full.unwrap().asks.len(), 1);
}

#[test]
fn starting_over_is_asked_for_and_keeps_the_old_machines_readable() {
    let world = World::new();
    let keys = MachineKeys::generate();
    let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
    let new = |before: Option<&str>| {
        let (links, _, _, boxes) = create("ana", before, &keys, "New", &recovery, NOW).unwrap();
        json!({ "links": links, "boxes": boxes })
    };
    let mut body = new(Some(&world.people["ana"].chain.head));
    assert_eq!(
        world
            .from("ana", None, api::PERSON_CREATE, body.clone())
            .unwrap_err(),
        "ALREADY_IN_CHAT"
    );
    let mut silent = new(None);
    silent["start_over"] = json!(true);
    assert_eq!(
        world
            .from("ana", None, api::PERSON_CREATE, silent)
            .unwrap_err(),
        "CHANGED_MEANWHILE",
        "it has to say which chain came before"
    );
    body["start_over"] = json!(true);
    let (_, pushes) = world.from("ana", None, api::PERSON_CREATE, body).unwrap();
    assert_eq!(told(&pushes)[0].1.len(), 4, "everybody is told");
    let people = world.state("bia").full.unwrap().people;
    assert_eq!(
        people
            .iter()
            .find(|p| p.person == "ana")
            .unwrap()
            .chains
            .len(),
        2
    );
    assert_eq!(
        world.call("ana", api::STATE, json!({})).unwrap_err(),
        "MACHINE_NOT_IN_USE"
    );
}

#[test]
fn reading_and_muting_are_of_each_person_and_survive_a_restart() {
    let world = World::new();
    let chat = &id_of("ana", "general", Kind::Open, &["ana", "bia"]);
    world
        .channel("ana", "general", Kind::Open, &["ana", "bia"], vec![], chat)
        .unwrap();
    for text in ["one", "two"] {
        let entry = world
            .author("ana", chat, &id())
            .content(Kind::Open, None, &say(text))
            .unwrap();
        world.append("ana", entry, vec![]).unwrap();
    }
    let mark = |seq: u64, back: bool| {
        let mark = json!({ "conversation": chat, "seq": seq, "back": back });
        world.call("bia", api::READ, mark).unwrap().1.len()
    };
    assert_eq!((mark(99, false), mark(2, false), mark(2, true)), (1, 0, 1));
    // A thread is read by itself.
    let thread = id();
    let mark = json!({ "conversation": chat, "thread": thread, "seq": 3 });
    assert_eq!(world.call("bia", api::READ, mark).unwrap().1.len(), 1);
    let (_, pushes) = world
        .call(
            "bia",
            api::MUTE,
            json!({ "conversation": chat, "muted": true }),
        )
        .unwrap();
    assert_eq!(told(&pushes), [("state", vec!["bia"])]);

    let before = world.state("bia");
    let known = world
        .call("bia", api::STATE, json!({ "known": before.version }))
        .unwrap()
        .0;
    assert!(known["full"].is_null());
    let World {
        folder,
        service,
        people,
    } = world;
    drop(service);
    let service = Service::open(folder.path(), 1024 * 1024).unwrap();
    service
        .set_team(["ana", "bia", "caio", "dani"].map(member).to_vec())
        .unwrap();
    let world = World {
        folder,
        service,
        people,
    };
    let after = world.state("bia");
    assert!(
        after.version > before.version,
        "a restart with another team is a change"
    );
    let full = after.full.unwrap();
    assert_eq!((full.reads[chat], full.muted), (2, vec![chat.to_owned()]));
    let read = &full.threads[0];
    assert_eq!((&read.thread, read.seq), (&thread, 3));
    assert_eq!(after.heads[chat], 3);
    let ana = world.state("ana").full.unwrap();
    assert!(!ana.reads.contains_key(chat) && ana.threads.is_empty());
}

#[test]
fn a_machine_that_waits_reads_the_open_channels_and_only_them() {
    let world = World::new();
    let open = id_of("ana", "general", Kind::Open, &["ana", "bia"]);
    world
        .channel("ana", "general", Kind::Open, &["ana", "bia"], vec![], &open)
        .unwrap();
    let (direct, _) = world.direct();
    for chat in [&open, &direct] {
        let read = json!({ "conversation": chat, "seq": 1 });
        world.call("ana", api::READ, read).unwrap();
        let mute = json!({ "conversation": chat, "muted": true });
        world.call("ana", api::MUTE, mute).unwrap();
    }
    let door = |name: &str, door: &str, machine: Option<String>| Caller {
        name: name.into(),
        machine,
        door: Some(door.into()),
    };
    let ask = |caller: &Caller, call: &str, payload: Value| {
        let done = world.service.call(caller, call, payload, NOW);
        done.map(|(answer, _)| answer).map_err(|e| e.code)
    };
    let new = door("ana", "new", None);
    let state = ask(&new, api::STATE, json!({})).unwrap();
    assert!(
        !state.to_string().contains(&direct),
        "not even that it is there, by its id: {state:#}"
    );
    let state: StateAnswer = serde_json::from_value(state).unwrap();
    assert_eq!(state.heads, BTreeMap::from([(open.clone(), 1)]));
    let full = state.full.unwrap();
    assert_eq!(full.locked, Some(1));
    assert!(full.keys.is_empty() && full.boxes.is_empty() && full.asks.is_empty());
    assert_eq!(full.muted.len(), 1);

    let of = |chat: &str| json!({ "conversation": chat });
    let read = ask(&new, api::ENTRIES, of(&open)).unwrap();
    assert_eq!(read["entries"].as_array().unwrap().len(), 1);
    let file = |chat: &str| json!({ "conversation": chat, "id": id(), "index": 0 });
    for (call, payload) in [(api::ENTRIES, of(&direct)), (api::FILE_GET, file(&direct))] {
        assert_eq!(ask(&new, call, payload).unwrap_err(), "NOT_FOUND", "{call}");
    }
    // Of an open channel it may ask; this file was never there.
    let gone = ask(&new, api::FILE_GET, file(&open)).unwrap_err();
    assert_eq!(gone, "FILE_GONE");
    let hello = world
        .author("ana", &open, &id())
        .content(Kind::Open, None, &say("hi"))
        .unwrap();
    for (call, payload) in [
        (api::APPEND, json!({ "entry": hello, "keys": [] })),
        (api::READ, json!({ "conversation": open, "seq": 1 })),
        (api::MUTE, json!({ "conversation": open, "muted": false })),
        (api::TYPING, of(&open)),
        (api::MACHINE_DISMISS, json!({ "machine": "x" })),
        (api::KEYS_ADD, json!({ "keys": [] })),
    ] {
        let refused = ask(&new, call, payload).unwrap_err();
        assert_eq!(refused, "MACHINE_NOT_IN_USE", "{call}");
    }
    // Who never opened the chat has nothing to wait for, and who is not on the team is nobody.
    for name in ["dani", "eve"] {
        let nobody = ask(&door(name, "new", None), api::STATE, json!({}));
        assert!(nobody.is_err(), "{name}");
        assert!(!world.service.hears_open(&door(name, "new", None)));
    }
    assert!(world.service.hears_open(&new));
}

#[test]
fn a_machine_that_was_taken_out_reads_nothing_with_other_keys() {
    let world = World::new();
    let at = |door: &str, machine: Option<String>| Caller {
        name: "ana".into(),
        machine,
        door: Some(door.into()),
    };
    let looks = |caller: &Caller| {
        world
            .service
            .call(caller, api::STATE, json!({}), NOW)
            .is_ok()
    };
    // In use, the place of a machine is no reason against the next one there, as after a disk was lost.
    let own = world.people["ana"].keys.id();
    world.service.came_in(&at("laptop", Some(own))).unwrap();
    assert!(looks(&at("laptop", None)));
    // One that the person took out: whatever keys come from its place, they wait without reading.
    let gone = MachineKeys::generate().id();
    world.service.came_in(&at("old", Some(gone))).unwrap();
    assert!(!looks(&at("old", None)));
    assert!(!world.service.hears_open(&at("old", None)));
    // It is this place, not the person.
    assert!(looks(&at("new", None)));
}

/// Ana's laptop, which lets a phone in and takes it out again.
struct Laptop {
    world: World,
    phone: MachineKeys,
}

impl Laptop {
    /// On a server from before it noted by which place on the team a machine comes in.
    fn of_before() -> Self {
        Self {
            world: World::new(),
            phone: MachineKeys::generate(),
        }
    }

    fn new() -> Self {
        let it = Self::of_before();
        let machine = it.phone.machine("Phone", MachineKind::Machine);
        let ask = api::Ask {
            person: "ana".into(),
            machine,
            at: NOW,
        };
        let ask = Signed::make(&it.phone, api::ASK_DOMAIN, &ask).unwrap();
        let ask = json!({ "ask": ask });
        it.at_phone(None, api::MACHINE_ASK, ask.clone()).unwrap();
        // Somebody who saw the request sends it again from the place of a machine that was taken out.
        let gone = MachineKeys::generate().id();
        let mut old = Caller {
            name: "ana".into(),
            machine: Some(gone),
            door: Some("old".into()),
        };
        it.world.service.came_in(&old).unwrap();
        old.machine = None;
        let again = it.world.service.call(&old, api::MACHINE_ASK, ask, NOW);
        again.unwrap();
        it
    }

    /// From the phone's place on the team.
    fn at_phone(
        &self,
        machine: Option<String>,
        call: &str,
        payload: Value,
    ) -> Result<Value, String> {
        let caller = Self::phone_with(machine);
        let done = self.world.service.call(&caller, call, payload, NOW);
        done.map(|(answer, _)| answer).map_err(|e| e.code)
    }

    fn phone_with(machine: Option<String>) -> Caller {
        Caller {
            name: "ana".into(),
            machine,
            door: Some("phone".into()),
        }
    }

    fn looks(&self) -> Result<(), String> {
        self.at_phone(None, api::STATE, json!({})).map(drop)
    }

    fn extend(&mut self, link: Signed, secret: Option<SealKeys>) {
        let ana = self.world.people.get_mut("ana").unwrap();
        ana.chain.push(&link).unwrap();
        if let Some(secret) = secret {
            ana.secret = secret;
        }
        let (chain, epoch) = (&ana.chain, ana.chain.key().epoch);
        let boxes: Vec<_> = chain
            .actives()
            .map(|m| chain.box_for(epoch, &ana.secret, m).unwrap())
            .collect();
        let extend = json!({ "links": [link], "boxes": boxes });
        self.world.call("ana", api::PERSON_EXTEND, extend).unwrap();
    }

    fn let_in(&mut self) {
        let ana = &self.world.people["ana"];
        let machine = self.phone.machine("Phone", MachineKind::Machine);
        let add = LinkBody::Add { machine };
        let link = ana.chain.link(&ana.keys, NOW, add).unwrap();
        self.extend(link, None);
    }

    fn take_out(&mut self) {
        let ana = &self.world.people["ana"];
        let next = SealKeys::generate();
        let body = LinkBody::Remove {
            machine_id: self.phone.id(),
            person_key: PersonKey {
                epoch: ana.chain.key().epoch + 1,
                public: next.public(),
            },
        };
        let link = ana.chain.link(&ana.keys, NOW, body).unwrap();
        self.extend(link, Some(next));
    }
}

#[test]
fn a_machine_that_was_taken_out_does_not_start_over_in_the_persons_name() {
    let mut laptop = Laptop::new();
    assert_eq!(laptop.looks(), Ok(()));
    laptop.let_in();
    let old = Caller {
        door: Some("old".into()),
        ..Laptop::phone_with(None)
    };
    assert!(!laptop.world.service.hears_open(&old));
    // It was off, and never said that it is in.
    laptop.take_out();
    assert_eq!(laptop.looks().unwrap_err(), "MACHINE_NOT_IN_USE");

    let head = laptop.world.people["ana"].chain.head.clone();
    let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
    let again = MachineKeys::generate();
    let (links, _, _, boxes) = create("ana", Some(&head), &again, "Phone", &recovery, NOW).unwrap();
    let over = json!({ "links": links, "boxes": boxes, "start_over": true });
    let refused = laptop.at_phone(None, api::PERSON_CREATE, over.clone());
    assert_eq!(refused.unwrap_err(), "MACHINE_REMOVED");
    assert!(laptop.world.call("ana", api::STATE, json!({})).is_ok());
    // From another place it may be the person, who lost every machine and the code.
    laptop
        .world
        .from("ana", None, api::PERSON_CREATE, over)
        .unwrap();
}

#[test]
fn a_machine_taken_out_before_places_were_noted_does_not_pass_for_a_new_one() {
    let mut laptop = Laptop::of_before();
    assert_eq!(laptop.looks(), Ok(()));
    laptop.let_in();
    laptop.take_out();
    assert_eq!(laptop.looks().unwrap_err(), "MACHINE_NOT_IN_USE");
}

#[test]
fn a_machine_that_left_by_itself_is_as_good_as_new() {
    let mut laptop = Laptop::new();
    laptop.let_in();
    let inside = Laptop::phone_with(Some(laptop.phone.id()));
    laptop.world.service.came_in(&inside).unwrap();
    let leave = api::Leave {
        person: "ana".into(),
        genesis: laptop.world.people["ana"].chain.genesis.clone(),
        machine: laptop.phone.id(),
        at: NOW,
    };
    let leave = Signed::make(&laptop.phone, api::LEAVE_DOMAIN, &leave).unwrap();
    laptop
        .at_phone(
            inside.machine.clone(),
            api::MACHINE_LEAVE,
            json!({ "leave": leave }),
        )
        .unwrap();
    // The hello of every few seconds, before its connection ends.
    laptop.world.service.came_in(&inside).unwrap();
    laptop.take_out();
    assert_eq!(laptop.looks(), Ok(()));
}

/// An entry of `name` as a later version of the chat would sign it.
fn from_later(world: &World, name: &str, conversation: &str, body: Value) -> Signed {
    let keys = &world.people[name].keys;
    let entry = json!({ "v": 1, "conversation": conversation, "id": id(), "person": name,
        "machine": keys.id(), "at": NOW, "body": body });
    Signed::make(keys, ENTRY_DOMAIN, &entry).unwrap()
}

#[test]
fn a_kind_that_is_not_known_is_kept_word_for_word() {
    let world = World::new();
    let open = id_of("ana", "general", Kind::Open, &["ana"]);
    world
        .channel("ana", "general", Kind::Open, &["ana"], vec![], &open)
        .unwrap();
    let poll = json!({ "type": "poll", "question": "Lunch?", "options": ["yes", { "when": 1 }] });
    let body = json!({ "is": "open", "content": poll, "also_new": true });
    let signed = from_later(&world, "ana", &open, body.clone());
    let (_, pushes) = world.append("ana", signed.clone(), vec![]).unwrap();
    assert_eq!(told(&pushes)[0].0, "entry");
    let Event::Entry { entry } = &pushes[0].event else {
        panic!("an entry is told");
    };
    assert_eq!(entry.signed.as_ref(), Some(&signed));
    let kept = world.entries("bia", &open).pop().unwrap().signed.unwrap();
    assert_eq!(kept, signed);

    // It is as large as any other, and of who signed it.
    let mut large = body.clone();
    large["content"]["question"] = "x".repeat(200 * 1024).into();
    let large = from_later(&world, "ana", &open, large);
    assert_eq!(world.append("ana", large, vec![]).unwrap_err(), "INVALID");
    let mut forged = signed;
    forged.payload = forged.payload.replace("Lunch?", "Dinner?");
    assert_eq!(
        world.append("ana", forged, vec![]).unwrap_err(),
        "UNTRUSTED"
    );
    let not_in_it = from_later(&world, "bia", &open, body.clone());
    assert_eq!(
        world.append("bia", not_in_it, vec![]).unwrap_err(),
        "NOT_ALLOWED"
    );
    // Where everything is encrypted it is not taken in the open.
    let (chat, _) = world.direct();
    let shown = from_later(&world, "ana", &chat, body);
    assert_eq!(world.append("ana", shown, vec![]).unwrap_err(), "INVALID");

    // Who may read follows from the changes: one that is not known is not taken.
    let change = json!({ "is": "op", "change": { "op": "guests", "people": ["dani"] } });
    let change = from_later(&world, "ana", &open, change);
    assert_eq!(
        world.append("ana", change, vec![]).unwrap_err(),
        "OTHER_VERSION"
    );
    let dance = from_later(&world, "ana", &open, json!({ "is": "dance" }));
    assert_eq!(
        world.append("ana", dance, vec![]).unwrap_err(),
        "OTHER_VERSION"
    );
}

#[test]
fn a_message_with_a_part_that_is_not_well_made_is_kept_for_its_words() {
    let world = World::new();
    let open = id_of("ana", "general", Kind::Open, &["ana"]);
    world
        .channel("ana", "general", Kind::Open, &["ana"], vec![], &open)
        .unwrap();
    let ask = json!({ "question": "Lunch?", "options": ["yes", "no"] });
    // The second is a question as a later version may ask it.
    let later = json!({ "question": "Lunch?", "options": ["1", "2", "3", "4", "5", "6"] });
    for ask in [ask, later, json!({ "question": 7 })] {
        let content = json!({ "type": "text", "text": "Lunch?", "ask": ask, "voice": "loud" });
        let signed = from_later(
            &world,
            "ana",
            &open,
            json!({ "is": "open", "content": content }),
        );
        world.append("ana", signed.clone(), vec![]).unwrap();
        let kept = world.entries("bia", &open).pop().unwrap().signed.unwrap();
        assert_eq!(kept, signed);
    }
    // What is wrong with the words is still refused.
    let empty = json!({ "type": "text", "text": " ", "ask": { "question": "Lunch?", "options": ["yes", "no"] } });
    let empty = from_later(
        &world,
        "ana",
        &open,
        json!({ "is": "open", "content": empty }),
    );
    assert_eq!(world.append("ana", empty, vec![]).unwrap_err(), "INVALID");
}

#[test]
fn the_new_kinds_stand_where_they_belong() {
    let world = World::new();
    let make = |name: &str, main: bool| {
        let change = match creation(name, Kind::Open, &["ana"]) {
            Op::Create {
                kind,
                name,
                topic,
                members,
                salt,
                ..
            } => Op::Create {
                kind,
                name,
                topic,
                members,
                main,
                salt,
            },
            _ => unreachable!(),
        };
        let id = channel_id("ana", &change).unwrap();
        world.change("ana", &id, change, vec![]).unwrap();
        id
    };
    let (main, side) = (make("general", true), make("design", false));
    let write = |conversation: &str, content: Content| {
        let entry = world
            .author("ana", conversation, &id())
            .sign(Body::Open { content })
            .unwrap();
        let sent = entry.read::<Entry>().unwrap().id;
        world.append("ana", entry, vec![]).map(|_| sent)
    };
    let message = write(&side, say("look")).unwrap();
    let pin = Content::Pin {
        target: message,
        on: true,
    };
    let pin = write(&side, pin).unwrap();
    let bookmarks = |url: &str| Content::Bookmarks {
        items: vec![Bookmark {
            title: "Plan".into(),
            url: url.into(),
        }],
    };
    write(&side, bookmarks("https://iii.dev")).unwrap();
    assert_eq!(
        write(&side, bookmarks("javascript:alert(1)")).unwrap_err(),
        "INVALID"
    );
    let emoji = || Content::Emoji {
        name: "party".into(),
        file: None,
    };
    write(&main, emoji()).unwrap();
    assert_eq!(write(&side, emoji()).unwrap_err(), "INVALID");
    let personal = Content::Personal {
        key: "prefs".into(),
        value: None,
    };
    assert_eq!(write(&main, personal).unwrap_err(), "INVALID");

    // Who wrote one of them takes it away like a message.
    let delete = world
        .author("ana", &side, &id())
        .sign(Body::Delete {
            target: pin,
            edits: vec![],
            files: vec![],
        })
        .unwrap();
    world.append("ana", delete, vec![]).unwrap();
    assert!(world.entries("ana", &side)[2].signed.is_none());
}

/* people */

const ALL: [&str; 3] = ["ana", "bia", "caio"];

#[test]
fn who_is_at_a_machine_is_known_while_it_says_so_and_is_there() {
    let world = World::new();
    let active = |now: i64| Vec::from_iter(world.people_now("bia", now).active);
    let use_it = |name: &str, active: bool, now: i64| {
        let used = json!({ "active": active });
        world.at(name, api::PRESENCE_SET, used, now).unwrap();
    };
    let came = |name: &str, active: bool| json!({ "type": "presence", "people": { name: active } });
    use_it("ana", true, NOW);
    assert_eq!(active(NOW), ["ana"]);
    assert_eq!(world.news(&ALL, NOW), [came("ana", true)]);
    assert!(world.news(&ALL, NOW + JOIN_MS).is_empty(), "said once");

    // Said again, it goes on, and nobody is told anything new.
    let later = NOW + PRESENT_FOR_MS - 1;
    use_it("ana", true, later);
    assert!(world.news(&ALL, NOW + PRESENT_FOR_MS + 1).is_empty());
    assert_eq!(active(later + PRESENT_FOR_MS - 1), ["ana"]);
    // Silent for too long.
    let silent = later + PRESENT_FOR_MS;
    assert!(active(silent).is_empty());
    assert_eq!(world.news(&ALL, silent), [came("ana", false)]);

    // Put down, or gone from the server's door.
    use_it("ana", true, silent);
    world.news(&ALL, silent + JOIN_MS);
    use_it("ana", false, silent + JOIN_MS);
    assert_eq!(world.news(&ALL, silent + 2 * JOIN_MS), [came("ana", false)]);
    use_it("ana", true, silent + 2 * JOIN_MS);
    world.news(&ALL, silent + 3 * JOIN_MS);
    let without = world.news(&["bia"], silent + 4 * JOIN_MS);
    assert_eq!(without, [came("ana", false)]);
    assert!(active(silent + 4 * JOIN_MS).is_empty());
}

#[test]
fn who_is_active_is_neither_kept_nor_a_change_of_the_state() {
    let world = World::new();
    let state = |known: Option<u64>| -> StateAnswer {
        let (answer, _) = world
            .call("bia", api::STATE, json!({ "known": known }))
            .unwrap();
        serde_json::from_value(answer).unwrap()
    };
    let version = state(None).version;
    world
        .at("ana", api::PRESENCE_SET, json!({ "active": true }), NOW)
        .unwrap();
    let status = json!({ "status": { "emoji": "📅", "text": "In a meeting" } });
    world
        .at("ana", api::PERSON_SET_STATUS, status, NOW)
        .unwrap();
    assert_eq!(world.news(&ALL, NOW).len(), 2);
    assert!(state(Some(version)).full.is_none());

    let World {
        folder, service, ..
    } = world;
    drop(service);
    let service = Service::open(folder.path(), 1024).unwrap();
    service
        .set_team(["ana", "bia"].map(member).to_vec())
        .unwrap();
    // Nothing is told anew by the start alone.
    assert!(
        service
            .people_news(&BTreeSet::new(), NOW)
            .unwrap()
            .is_empty()
    );
    let kept = Store::open(folder.path()).unwrap().abouts().unwrap();
    assert_eq!(kept["ana"].status.as_ref().unwrap().text, "In a meeting");
}

#[test]
fn what_a_person_says_of_themselves_holds_until_it_is_over() {
    let world = World::new();
    let set = |payload: Value, now: i64| world.at("ana", api::PERSON_SET_STATUS, payload, now);
    let profile = |payload: Value| world.at("ana", api::PERSON_SET_PROFILE, payload, NOW);
    let until = NOW + 60_000;
    let status = json!({ "emoji": "🚌", "text": "Commuting", "until": until });
    set(json!({ "status": status }), NOW).unwrap();
    profile(json!({ "title": "Designer", "zone": "America/Sao_Paulo" })).unwrap();
    // What is not said stays.
    profile(json!({ "paused_until": until })).unwrap();
    let about = json!({ "status": status, "title": "Designer", "zone": "America/Sao_Paulo", "paused_until": until });
    let news = json!({ "type": "person", "people": { "ana": about } });
    assert_eq!(world.news(&ALL, NOW), [news]);
    assert_eq!(json!(world.people_now("bia", NOW).about["ana"]), about);

    // Over: nobody is told what they see by themselves, and it is on the disk no more.
    let left = json!({ "title": "Designer", "zone": "America/Sao_Paulo" });
    assert_eq!(json!(world.people_now("bia", until).about["ana"]), left);
    assert!(world.news(&ALL, until).is_empty());
    let kept = Store::open(world.folder.path()).unwrap().abouts().unwrap();
    assert_eq!(json!(kept["ana"]), left);

    profile(json!({ "title": "", "zone": "" })).unwrap();
    assert!(world.people_now("bia", until).about.is_empty());
    let news = json!({ "type": "person", "people": { "ana": About::default() } });
    assert_eq!(world.news(&ALL, until + JOIN_MS), [news]);
    let kept = Store::open(world.folder.path()).unwrap().abouts().unwrap();
    assert!(kept.is_empty());

    // Resumed before it was over.
    profile(json!({ "paused_until": until })).unwrap();
    profile(json!({ "paused_until": 0 })).unwrap();
    assert!(world.people_now("bia", NOW).about.is_empty());

    for bad in [
        json!({ "emoji": "", "text": "no emoji" }),
        json!({ "emoji": "📅", "text": "x".repeat(101) }),
        json!({ "emoji": "📅", "text": "two\nlines" }),
    ] {
        assert_eq!(set(json!({ "status": bad }), NOW).unwrap_err(), "INVALID");
    }
    for bad in [
        json!({ "title": "x".repeat(101) }),
        json!({ "zone": "a b" }),
    ] {
        assert_eq!(profile(bad).unwrap_err(), "INVALID");
    }
}

#[test]
fn who_is_not_in_the_chat_learns_nothing_of_the_people() {
    let world = World::new();
    let machine = MachineKeys::generate().id();
    for (name, machine) in [("ana", Some(machine)), ("dani", None)] {
        for call in [
            api::PRESENCE_GET,
            api::PRESENCE_SET,
            api::PERSON_SET_STATUS,
            api::PERSON_SET_PROFILE,
        ] {
            let payload = json!({ "active": true });
            let refused = world.from(name, machine.clone(), call, payload);
            assert_eq!(refused.unwrap_err(), "MACHINE_NOT_IN_USE");
        }
    }
    // Who left the team is not shown any more.
    let active = json!({ "active": true });
    world.at("caio", api::PRESENCE_SET, active, NOW).unwrap();
    let title = json!({ "title": "Designer" });
    world
        .at("caio", api::PERSON_SET_PROFILE, title, NOW)
        .unwrap();
    let mut team = ["ana", "bia", "caio", "dani"].map(member).to_vec();
    team[2].active = false;
    world.service.set_team(team).unwrap();
    assert_eq!(world.people_now("ana", NOW), PeopleNow::default());
}

/// Nine in the morning: fifty people come within a minute, each to a machine that says its zone for the first time.
#[test]
fn a_team_that_comes_at_once_does_not_flood_itself() {
    let folder = tempfile::tempdir().unwrap();
    let service = Service::open(folder.path(), 1024).unwrap();
    let names: Vec<String> = (0..50).map(|n| format!("p{n:02}")).collect();
    service
        .set_team(names.iter().map(|name| member(name)).collect())
        .unwrap();
    let mut here = BTreeSet::new();
    let (mut events, mut in_a_second) = (0, 0);
    for second in 0..70 {
        let now = NOW + second * 1000;
        if let Some(name) = names.get(second as usize) {
            let keys = MachineKeys::generate();
            let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
            let (links, _, _, boxes) = create(name, None, &keys, "Laptop", &recovery, NOW).unwrap();
            let caller = Caller {
                name: name.clone(),
                machine: Some(keys.id()),
                door: None,
            };
            let call = |id: &str, payload| service.call(&caller, id, payload, now).unwrap();
            call(
                api::PERSON_CREATE,
                json!({ "links": links, "boxes": boxes }),
            );
            here.insert((name.clone(), keys.id()));
            call(api::PRESENCE_SET, json!({ "active": true }));
            call(api::PERSON_SET_PROFILE, json!({ "zone": "Europe/Lisbon" }));
        }
        // The door calls each machine that is there with each of them.
        let told = service.people_news(&here, now).unwrap().len() * here.len();
        events += told;
        in_a_second = in_a_second.max(told);
    }
    let one_by_one = 2 * (1..=50).sum::<usize>();
    let measured =
        format!("{events} events, {one_by_one} one by one; at most {in_a_second} in a second");
    println!("{measured}");
    assert_eq!(here.len(), 50);
    assert!(events < one_by_one / 4, "{measured}");
    // Who came and what they say, once to each machine.
    assert!(in_a_second <= 2 * 50, "{measured}");
}

#[test]
fn an_emoji_is_of_who_added_it_and_an_admin_may_take_it_away() {
    let world = World::new();
    let admin = |name: &str| Member {
        admin: name == "caio",
        ..member(name)
    };
    let team = ["ana", "bia", "caio", "dani"].map(admin).to_vec();
    world.service.set_team(team).unwrap();
    let change = Op::Create {
        kind: Kind::Open,
        name: "general".into(),
        topic: String::new(),
        members: ["ana", "bia", "caio"].map(str::to_owned).to_vec(),
        main: true,
        salt: "0123456789abcdef".into(),
    };
    let main = channel_id("ana", &change).unwrap();
    world.change("ana", &main, change, vec![]).unwrap();
    let picture = |name: &str| {
        let file = id();
        let put =
            json!({ "conversation": main, "id": file, "index": 0, "total": 1, "data": "aGk" });
        world.call(name, api::FILE_PUT, put).unwrap();
        file
    };
    let is_there = |file: &str| {
        let get = json!({ "conversation": main, "id": file, "index": 0 });
        world.call("bia", api::FILE_GET, get).is_ok()
    };
    let set = |name: &str, file: Option<&String>| {
        let file = file.map(|id| FileRef {
            id: id.clone(),
            name: "shipit.png".into(),
            mime: "image/png".into(),
            size: 2,
            sha256: String::new(),
            key: None,
            width: Some(128),
            height: Some(128),
        });
        let content = Content::Emoji {
            name: "shipit".into(),
            file,
        };
        let entry = world
            .author(name, &main, &id())
            .sign(Body::Open { content })
            .unwrap();
        world.append(name, entry, vec![]).map(drop)
    };
    let (first, second) = (picture("ana"), picture("bia"));
    set("ana", Some(&first)).unwrap();
    assert_eq!(set("bia", Some(&second)).unwrap_err(), "NAME_TAKEN");
    assert_eq!(set("bia", None).unwrap_err(), "NOT_ALLOWED");
    assert!(is_there(&first));

    // Who added it gives it another picture; nobody needs the one before.
    let better = picture("ana");
    set("ana", Some(&better)).unwrap();
    assert!(!is_there(&first) && is_there(&better));

    set("caio", None).unwrap();
    assert!(!is_there(&better));
    // The name is free again, also after a restart.
    let folder = world.folder;
    drop(world.service);
    let service = Service::open(folder.path(), 1024 * 1024).unwrap();
    let store = iii_chat_server::store::Store::open(folder.path()).unwrap();
    assert_eq!(store.emoji("shipit").unwrap(), None);
    drop(service);
}
