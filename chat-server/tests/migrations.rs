//! The data of the released versions opens in this one, with everything that was in it.

use iii_chat_protocol::api::{self, Member, StateAnswer};
use iii_chat_protocol::chain::create;
use iii_chat_protocol::codes;
use iii_chat_protocol::conversation::{Conversation, Kind, Op, channel_id};
use iii_chat_protocol::entry::{Author, Body, Content, Entry, Text};
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_server::service::{Caller, Service};
use iii_chat_server::store::Store;
use rusqlite::{Connection, params};
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

/// What chat-server 0.1.0 made, word for word. It wrote no `user_version`.
const RELEASED: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS links (
  person TEXT NOT NULL, chain INTEGER NOT NULL, seq INTEGER NOT NULL,
  payload TEXT NOT NULL, signature TEXT NOT NULL,
  PRIMARY KEY (person, chain, seq)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS boxes (
  person TEXT NOT NULL, chain INTEGER NOT NULL, epoch INTEGER NOT NULL, machine TEXT NOT NULL,
  sealed TEXT NOT NULL,
  PRIMARY KEY (person, chain, machine, epoch)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS asks (
  person TEXT NOT NULL, machine TEXT NOT NULL, door TEXT, at INTEGER NOT NULL,
  payload TEXT NOT NULL, signature TEXT NOT NULL,
  PRIMARY KEY (person, machine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS conversations (
  id TEXT PRIMARY KEY, state TEXT NOT NULL, head INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS entries (
  conversation TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL, person TEXT NOT NULL,
  is_op INTEGER NOT NULL, at INTEGER NOT NULL, payload TEXT, signature TEXT,
  PRIMARY KEY (conversation, seq)) WITHOUT ROWID;
CREATE UNIQUE INDEX IF NOT EXISTS entry_ids ON entries (id);
CREATE TABLE IF NOT EXISTS key_batches (
  n INTEGER PRIMARY KEY, conversation TEXT NOT NULL, epoch INTEGER NOT NULL, mark TEXT NOT NULL,
  payload TEXT NOT NULL, signature TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS key_epochs ON key_batches (conversation, epoch);
CREATE TABLE IF NOT EXISTS leaves (
  person TEXT NOT NULL, machine TEXT NOT NULL, payload TEXT NOT NULL, signature TEXT NOT NULL,
  PRIMARY KEY (person, machine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS refused (
  person TEXT NOT NULL, machine TEXT NOT NULL, PRIMARY KEY (person, machine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reads (
  person TEXT NOT NULL, conversation TEXT NOT NULL, thread TEXT NOT NULL DEFAULT '', seq INTEGER NOT NULL,
  PRIMARY KEY (person, conversation, thread)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS mutes (
  person TEXT NOT NULL, conversation TEXT NOT NULL,
  PRIMARY KEY (person, conversation)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, person TEXT NOT NULL, total INTEGER NOT NULL,
  at INTEGER NOT NULL) WITHOUT ROWID;
";

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[test]
fn the_data_of_the_first_release_opens_with_everything_in_it() {
    let folder = tempfile::tempdir().unwrap();
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    db.execute_batch(RELEASED).unwrap();

    let keys = MachineKeys::generate();
    let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
    let (links, _, _, boxes) = create("ana", None, &keys, "Laptop", &recovery, NOW).unwrap();
    for (seq, link) in links.iter().enumerate() {
        db.execute(
            "INSERT INTO links VALUES ('ana', 0, ?1, ?2, ?3)",
            params![seq, link.payload, link.signature],
        )
        .unwrap();
    }
    for sealed in &boxes {
        db.execute(
            "INSERT INTO boxes VALUES ('ana', 0, ?1, ?2, ?3)",
            params![sealed.epoch, sealed.machine_id, sealed.sealed],
        )
        .unwrap();
    }
    let change = Op::Create {
        kind: Kind::Open,
        name: "general".into(),
        topic: String::new(),
        members: vec!["ana".into()],
        main: true,
        salt: "0123456789abcdef".into(),
    };
    let channel = channel_id("ana", &change).unwrap();
    let bodies = [
        Body::Op {
            change,
            after: None,
        },
        Body::Open {
            content: Content::Text(Text {
                text: "kept".into(),
                ..Text::default()
            }),
        },
    ];
    let mut state = None;
    for (seq, body) in (1u64..).zip(bodies) {
        let id = id();
        let author = Author {
            keys: &keys,
            person: "ana",
            conversation: &channel,
            id: &id,
            at: NOW,
        };
        let signed = author.sign(body).unwrap();
        let entry: Entry = signed.read().unwrap();
        if seq == 1 {
            state = Some(Conversation::follow(None, &entry, &signed).unwrap());
        }
        db.execute(
            "INSERT INTO entries VALUES (?1, ?2, ?3, 'ana', ?4, ?5, ?6, ?7)",
            params![
                channel,
                seq,
                id,
                seq == 1,
                NOW,
                signed.payload,
                signed.signature
            ],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO conversations VALUES (?1, ?2, 2)",
        params![channel, serde_json::to_string(&state.unwrap()).unwrap()],
    )
    .unwrap();
    db.execute_batch(&format!(
        "INSERT INTO meta VALUES ('version', '7');
         INSERT INTO asks VALUES ('ana', 'm2', 'd2', {NOW}, '{{}}', 's');
         INSERT INTO leaves VALUES ('ana', 'm3', '{{}}', 's');
         INSERT INTO refused VALUES ('ana', 'm4');
         INSERT INTO reads VALUES ('ana', '{channel}', '', 2);
         INSERT INTO mutes VALUES ('ana', '{channel}');
         INSERT INTO files VALUES ('f1', '{channel}', 'ana', 10, {NOW});"
    ))
    .unwrap();
    drop(db);

    // Twice: what a step did is not done again.
    for _ in 0..2 {
        let service = Service::open(folder.path(), 1024).unwrap();
        service
            .set_team(vec![Member {
                name: "ana".into(),
                active: true,
                ..Member::default()
                joined_at: None,
            }])
            .unwrap();
        let caller = Caller {
            name: "ana".into(),
            machine: Some(keys.id()),
            door: None,
        };
        let call = |call: &str, payload| service.call(&caller, call, payload, NOW).unwrap().0;
        let state: StateAnswer = serde_json::from_value(call(api::STATE, json!({}))).unwrap();
        assert_eq!(state.heads[&channel], 2);
        let entries = call(api::ENTRIES, json!({ "conversation": channel }));
        assert_eq!(entries["entries"].as_array().unwrap().len(), 2);
        assert!(entries.to_string().contains("kept"));
        // What came later is there, too.
        call(api::PERSON_SET_PROFILE, json!({ "title": "Designer" }));
        assert!(
            call(api::PRESENCE_GET, json!({}))
                .to_string()
                .contains("Designer")
        );
    }
    let store = Store::open(folder.path()).unwrap();
    assert!(store.version().unwrap() >= 7);
    assert_eq!(store.file("f1").unwrap().unwrap().2, 10);
    let count = |table: &str| -> u64 {
        store
            .db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    for table in ["asks", "leaves", "refused", "reads", "mutes", "files"] {
        assert_eq!(count(table), 1, "{table}");
    }
}

#[test]
fn the_data_of_a_newer_version_is_left_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    drop(Store::open(folder.path()).unwrap());
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert!(version > 0);
    db.pragma_update(None, "user_version", version + 1).unwrap();
    drop(db);
    let error = Store::open(folder.path()).err().unwrap().to_string();
    assert!(error.contains("Update chat-server"), "{error}");
}
