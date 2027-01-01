//! The data of the released versions opens in this one, with everything that was in it, and nothing of it is left when
//! the machine goes.

mod support;

use iii_chat_client::core::Core;
use iii_chat_client::store::{NEWER_DATA, Store};
use iii_chat_client::view;
use iii_chat_protocol::conversation::{Conversation, Kind, Op, channel_id, direct_id};
use iii_chat_protocol::keys::MachineKeys;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use support::tables;

/// What chat-client 0.1.0 and 0.1.1 made, word for word. They wrote no `user_version`.
const RELEASED: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pins (
  person TEXT PRIMARY KEY, genesis TEXT NOT NULL, len INTEGER NOT NULL, head TEXT NOT NULL,
  since INTEGER NOT NULL, verified INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS conversations (
  id TEXT PRIMARY KEY, state TEXT, trust TEXT, cursor INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0,
  told INTEGER NOT NULL DEFAULT 1, muted INTEGER NOT NULL DEFAULT 0, gone INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS threads (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, seen INTEGER NOT NULL, told INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS messages (
  n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, conversation TEXT NOT NULL, seq INTEGER NOT NULL,
  person TEXT NOT NULL, at INTEGER NOT NULL, text TEXT NOT NULL, thread TEXT, files TEXT NOT NULL,
  mentions TEXT NOT NULL, agent INTEGER NOT NULL, edited INTEGER, deleted INTEGER NOT NULL DEFAULT 0,
  change TEXT, doubt TEXT, edits TEXT NOT NULL DEFAULT '[]');
CREATE INDEX IF NOT EXISTS message_order ON messages (conversation, seq);
CREATE INDEX IF NOT EXISTS message_threads ON messages (thread, seq) WHERE thread IS NOT NULL;
CREATE TABLE IF NOT EXISTS taken (
  conversation TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY (conversation, id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reactions (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS waiting (
  conversation TEXT NOT NULL, seq INTEGER NOT NULL, stored TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (conversation, seq)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS outbox (
  n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, conversation TEXT NOT NULL, item TEXT NOT NULL,
  at INTEGER NOT NULL, error TEXT);
CREATE TABLE IF NOT EXISTS uploads (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, file TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5 (
  text, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');
";

const ID: &str = "7b0f6c1e-0000-4000-8000-00000000000";

/// One row at least in every table, as the first release wrote them. Answers the channel.
fn fill(db: &Connection) -> String {
    let create = |kind, members: &[&str]| Op::Create {
        kind,
        name: if kind == Kind::Direct { "" } else { "general" }.into(),
        topic: String::new(),
        members: members.iter().map(ToString::to_string).collect(),
        main: kind == Kind::Open,
        salt: if kind == Kind::Direct {
            ""
        } else {
            "0123456789abcdef"
        }
        .into(),
    };
    let open = create(Kind::Open, &["ana"]);
    let general = channel_id("ana", &open).unwrap();
    let notes = direct_id(["ana"]);
    for (id, op, cursor) in [
        (&general, &open, 4),
        (&notes, &create(Kind::Direct, &["ana"]), 0),
    ] {
        let mut state =
            serde_json::to_value(Conversation::create(id, "ana", 1, op).unwrap()).unwrap();
        assert!(state.as_object_mut().unwrap().remove("newer").is_none());
        db.execute(
            "INSERT INTO conversations VALUES (?1, ?2, '{\"by\":{},\"out\":0,\"latest\":4}', ?3, 2, 1, 1, 0)",
            params![id, state.to_string(), cursor],
        )
        .unwrap();
    }
    db.execute_batch(&format!(
        "INSERT INTO meta VALUES ('ready', '1');
         INSERT INTO pins VALUES ('bia', 'g', 1, 'h', 0, 1);
         INSERT INTO threads VALUES ('{ID}1', '{general}', 3, 0);
         INSERT INTO messages VALUES
           (1, '{ID}1', '{general}', 2, 'ana', 2, 'one', NULL, '[]', '[]', 0, NULL, 0, NULL, NULL, '[]'),
           (2, '{ID}2', '{general}', 3, 'bia', 3, 'two', '{ID}1', '[]', '[\"ana\"]', 1, 9, 0, NULL, 'changed_key', '[\"x\"]');
         INSERT INTO words (rowid, text) VALUES (1, 'one'), (2, 'two');
         INSERT INTO taken VALUES ('{general}', '{ID}1');
         INSERT INTO reactions VALUES ('{ID}1', '👍', 'bia', 4);
         INSERT INTO waiting VALUES ('{general}', 4, '{{\"conversation\":\"{general}\",\"seq\":4,\"at\":4}}', 4);
         INSERT INTO outbox VALUES (1, '{ID}3', '{general}',
           '{{\"is\":\"content\",\"content\":{{\"type\":\"text\",\"text\":\"begun\"}}}}', 5, NULL);
         INSERT INTO uploads VALUES ('{ID}4', '{general}',
           '{{\"id\":\"{ID}4\",\"name\":\"a\",\"mime\":\"a/b\",\"size\":1,\"sha256\":\"\"}}', 5);"
    ))
    .unwrap();
    general
}

#[test]
fn the_data_of_the_first_release_opens_with_everything_in_it() {
    let folder = tempfile::tempdir().unwrap();
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    db.execute_batch(RELEASED).unwrap();
    let general = fill(&db);
    drop(db);

    // Twice: what a step did is not done again.
    for _ in 0..2 {
        let store = Store::open(folder.path()).unwrap();
        assert_eq!(store.get("ready").unwrap().as_deref(), Some("1"));
        assert!(store.pins().unwrap()["bia"].verified);
        let talk = store.talk(&general).unwrap().unwrap();
        assert_eq!((talk.cursor, talk.seen, talk.muted), (4, 2, true));
        assert!(!talk.conversation.unwrap().newer);
        let page = store.page(&general, None, 10).unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!((page[0].also, page[0].previews.len()), (false, 0));
        let reply = &store.thread(&page[0].id).unwrap()[0];
        assert_eq!((reply.edited, reply.edits.len()), (Some(9), 1));
        assert_eq!(reply.doubt.as_deref(), Some("changed_key"));
        let reactions = store.reactions(&page[0].id).unwrap();
        assert_eq!(reactions, [("👍".to_owned(), vec!["bia".to_owned()])]);
        assert_eq!(store.search("one", None, None, 10).unwrap().len(), 1);
        assert_eq!(store.outbox().unwrap()[0].id, format!("{ID}3"));
        assert_eq!(store.waiting().unwrap().len(), 1);
        assert_eq!(store.untold().unwrap().len(), 1);
        assert!(store.upload(&format!("{ID}4"), &general).unwrap().is_some());
        // Only what was read before is read again.
        assert!(store.is_read_again(&general).unwrap());
        assert!(!store.is_read_again(&direct_id(["ana"])).unwrap());
    }
}

/// The release before fills these tables by the order of their columns, and names those of `messages`.
#[test]
fn a_machine_can_go_back_to_the_first_release() {
    let released = Connection::open_in_memory().unwrap();
    released.execute_batch(RELEASED).unwrap();
    let folder = tempfile::tempdir().unwrap();
    drop(Store::open(folder.path()).unwrap());
    let now = Connection::open(folder.path().join("chat.db")).unwrap();
    let columns = |db: &Connection, table: &str| -> Vec<(String, bool)> {
        db.prepare("SELECT name, \"notnull\" AND dflt_value IS NULL FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let tables: Vec<String> = released
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'words%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(tables.len(), 10);
    for table in tables {
        let (was, is) = (columns(&released, &table), columns(&now, &table));
        assert!(is.starts_with(&was), "{table}");
        let more = &is[was.len()..];
        let filled = table == "messages" && more.iter().all(|(_, needed)| !needed);
        assert!(more.is_empty() || filled, "{table}: {more:?}");
    }
}

#[test]
fn a_new_machine_has_nothing_to_read_again() {
    let folder = tempfile::tempdir().unwrap();
    drop(Store::open(folder.path()).unwrap());
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    let again: u64 = db
        .query_row("SELECT count(*) FROM again", [], |r| r.get(0))
        .unwrap();
    assert_eq!(again, 0);
}

#[test]
fn the_data_of_a_newer_version_is_left_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    drop(Store::open(folder.path()).unwrap());
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    db.pragma_update(None, "user_version", version + 1).unwrap();
    let error = Store::open(folder.path()).err().unwrap().to_string();
    assert_eq!(error, NEWER_DATA);
}

/// Whatever table a later step adds is in here by itself: it has to be wiped, or named as one that stays.
#[test]
fn nothing_that_was_said_is_left_when_the_machine_goes() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    for table in tables(&db) {
        let sql = format!("SELECT name, type FROM pragma_table_info('{table}')");
        let mut columns = db.prepare(&sql).unwrap();
        let columns: Vec<(String, String)> = columns
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let names: Vec<&str> = columns.iter().map(|(name, _)| name.as_str()).collect();
        let values = columns.iter().map(|(_, kind)| match kind.as_str() {
            "INTEGER" => "7",
            _ => "'a secret'",
        });
        let values: Vec<&str> = values.collect();
        let insert = format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            names.join(", "),
            values.join(", ")
        );
        db.execute_batch(&insert).unwrap();
    }
    std::fs::write(folder.path().join("files/a"), "a secret").unwrap();
    store.wipe(None).unwrap();
    for table in tables(&db) {
        let sql = format!("SELECT count(*) FROM {table}");
        let left: u64 = db.query_row(&sql, [], |r| r.get(0)).unwrap();
        // Whose keys are known is no secret, and protects who comes back.
        assert_eq!(left, u64::from(table == "pins"), "{table}");
    }
    drop((store, db));
    let file = std::fs::read(folder.path().join("chat.db")).unwrap();
    assert_eq!(
        file.windows(8).filter(|part| part == b"a secret").count(),
        // The person, the chain and its head.
        3
    );
    assert_eq!(
        std::fs::read_dir(folder.path().join("files"))
            .unwrap()
            .count(),
        0
    );
}

/// What a machine had before there were questions, cards and voice messages: its database, and what the pages showed of
/// it, both written by that version.
const BEFORE: (&str, &str) = (
    include_str!("before/questions.sql"),
    include_str!("before/questions.json"),
);

/// Whether everything that was there is there as it was. What is new may stand beside it.
fn still_there(path: &str, was: &Value, is: &Value) {
    match (was, is) {
        (Value::Object(was), Value::Object(is)) => {
            for (name, was) in was {
                still_there(&format!("{path}/{name}"), was, &is[name]);
            }
        }
        (Value::Array(was), Value::Array(is)) if was.len() == is.len() => {
            for (at, (was, is)) in was.iter().zip(is).enumerate() {
                still_there(&format!("{path}/{at}"), was, is);
            }
        }
        _ => assert_eq!(was, is, "{path}"),
    }
}

#[test]
fn the_data_of_the_version_before_reads_as_it_did() {
    let folder = tempfile::tempdir().unwrap();
    let db = Connection::open(folder.path().join("chat.db")).unwrap();
    db.execute_batch(BEFORE.0).unwrap();
    let version = |db: &Connection| -> u32 {
        db.pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    };
    let was = version(&db);
    drop(db);
    let before: Value = serde_json::from_str(BEFORE.1).unwrap();

    for _ in 0..2 {
        let core = Core::new(
            Store::open(folder.path()).unwrap(),
            "ana".into(),
            MachineKeys::generate(),
        );
        still_there(
            "own",
            &before["own"],
            &json!(core.store.personals("").unwrap()),
        );
        let conversations = before["conversations"].as_object().unwrap();
        assert_eq!(view::conversations(&core).unwrap().len(), 3);
        for (id, was) in conversations {
            let talk = core.store.talk(id).unwrap().unwrap();
            let conversation = view::conversation(&core, &talk).unwrap().unwrap();
            still_there(id, &was["conversation"], &json!(conversation));
            let page = core.store.page(id, None, 1000).unwrap();
            let threads = page.iter().map(|root| view::thread(&core, root).unwrap().1);
            let threads: Vec<_> = threads.collect();
            still_there(id, &was["threads"], &json!(threads));
            let messages = view::page(&core, id, page, true).unwrap();
            still_there(id, &was["messages"], &json!(messages));
            // Nothing is taken for a question, an answer or a voice that was only written like one.
            for message in messages.iter().chain(threads.iter().flatten()) {
                assert_eq!(message.said, message.text);
                assert!(message.ask.is_none() && message.voice.is_none());
                assert!(message.things.is_empty());
            }
            let found = core.store.search("look again", Some(id), None, 10).unwrap();
            assert!(!found.is_empty());
        }
        assert!(version(&Connection::open(folder.path().join("chat.db")).unwrap()) > was);
    }
}
