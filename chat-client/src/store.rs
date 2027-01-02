//! What this machine keeps: the messages it could open, how far it read, what
//! waits to be sent, and the keys it trusts for each person.
//!
//! Messages are kept as text, so that the chat opens and searches without the
//! server. The folder is readable by this user alone. Keys are not here: this
//! machine's is in the vault, and the others come sealed to it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use iii_chat_protocol::api::{ReadMark, Stored, ThreadRead};
use iii_chat_protocol::conversation::{Conversation, Op};
use iii_chat_protocol::entry::{App, Bookmark, Content, FileRef, Forward, Preview};
use iii_chat_protocol::parts::{self, Ask, Thing, Voice};
use iii_chat_protocol::{ChatError, Res, check_id};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// What brings the data from one version to the next, oldest first: a file says in `user_version` how many of them it
/// had. A step that was released never changes; what is new is a new step at the end. A new table with something that
/// was said goes into [`PRIVATE`] as well.
///
/// The release before opens these files, too, when a machine goes back to it, and 0.1 fills most tables by the order of
/// their columns: only `messages` can have more of them.
const STEPS: &[&str] = &[
    // What the releases without a version made, so that it does nothing to their files.
    "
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
",
    // What a message and a conversation have since then, what is one's own, and what this version can not read. The
    // conversations that a release before this one read are read once more, for what it left out ([`crate::again`]).
    "
ALTER TABLE messages ADD COLUMN also INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN more TEXT NOT NULL DEFAULT '{}';
ALTER TABLE messages ADD COLUMN previews TEXT NOT NULL DEFAULT '[]';
ALTER TABLE messages ADD COLUMN previews_seq INTEGER NOT NULL DEFAULT 0;
CREATE TABLE reactions_off (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE TABLE pinned (
  conversation TEXT NOT NULL, target TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  off INTEGER NOT NULL, PRIMARY KEY (conversation, target)) WITHOUT ROWID;
CREATE INDEX pinned_messages ON pinned (target) WHERE NOT off;
CREATE TABLE bookmarks (
  conversation TEXT PRIMARY KEY, items TEXT NOT NULL, seq INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE emoji (
  name TEXT PRIMARY KEY, person TEXT NOT NULL, file TEXT, seq INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE personal (
  key TEXT PRIMARY KEY, value TEXT, seq INTEGER NOT NULL DEFAULT 0, entry TEXT,
  mine TEXT, out TEXT, due INTEGER) WITHOUT ROWID;
CREATE TABLE superseded (id TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE unknown (
  conversation TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, person TEXT NOT NULL,
  stored TEXT NOT NULL, plain TEXT, at INTEGER NOT NULL, PRIMARY KEY (conversation, seq)) WITHOUT ROWID;
CREATE TABLE again (
  conversation TEXT PRIMARY KEY, after INTEGER NOT NULL DEFAULT 0, state TEXT, trust TEXT,
  met INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE again_taken (
  conversation TEXT NOT NULL, id TEXT NOT NULL, added INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (conversation, id)) WITHOUT ROWID;
INSERT INTO again (conversation) SELECT id FROM conversations WHERE cursor > 0;
",
    // What happened when, over all conversations, and which reminders this machine told. What happened before a machine
    // that was in had an Activity is not new in it. Which messages pass another on. How far a version that knows all
    // this read each conversation: one of 0.1 may run here again for a while ([`Store::read_what_others_took`]).
    "
CREATE TABLE reaction_times (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE INDEX reacted ON reaction_times (at);
CREATE INDEX message_times ON messages (at);
CREATE INDEX message_sent ON messages (at) WHERE files <> '[]' OR instr(text, 'http');
CREATE TABLE reminded (id TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE copies (original TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY (original, id)) WITHOUT ROWID;
CREATE TABLE taken_here (conversation TEXT PRIMARY KEY, seq INTEGER NOT NULL) WITHOUT ROWID;
INSERT INTO meta (key, value) SELECT 'activity_from', unixepoch() * 1000 FROM meta WHERE key = 'ready';
",
    // What agents wrote for the person to send, and which message each of them was given.
    "
CREATE TABLE offers (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, thread TEXT, message TEXT, text TEXT NOT NULL,
  by TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE given (
  session TEXT PRIMARY KEY, conversation TEXT NOT NULL, message TEXT NOT NULL, agent TEXT NOT NULL,
  at INTEGER NOT NULL) WITHOUT ROWID;
",
    // Who may hear the person, outside this machine.
    "
CREATE TABLE agreed (service TEXT PRIMARY KEY, name TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
",
    // What private channels are called, which their server does not know, and the number of what said it last: none when
    // it is only what the channel begins with here. `entry` is what that goes out as, until it did.
    "
CREATE TABLE called (
  conversation TEXT PRIMARY KEY, name TEXT, name_seq INTEGER NOT NULL DEFAULT 0, topic TEXT,
  topic_seq INTEGER NOT NULL DEFAULT 0, entry TEXT) WITHOUT ROWID;
",
];

/// Everything here but whose keys are known: what goes when this machine goes ([`Store::wipe`]).
const PRIVATE: &[&str] = &[
    "meta",
    "taken",
    "threads",
    "conversations",
    "messages",
    "reactions",
    "reactions_off",
    "reaction_times",
    "pinned",
    "bookmarks",
    "called",
    "emoji",
    "personal",
    "superseded",
    "waiting",
    "unknown",
    "again",
    "again_taken",
    "taken_here",
    "copies",
    "outbox",
    "uploads",
    "reminded",
    "offers",
    "given",
    "agreed",
];

/// The data is of a version of the chat after this one.
pub const NEWER_DATA: &str = "A newer version of Team chat wrote the data on this machine. Update Team chat (chat-client) to open it.";

/// Each step is kept whole or not at all, also when the machine goes off in the middle.
fn migrate(db: &Connection) -> anyhow::Result<()> {
    let done: usize = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    anyhow::ensure!(done <= STEPS.len(), NEWER_DATA);
    for (at, step) in STEPS.iter().enumerate().skip(done) {
        let next = at + 1;
        let write = db.unchecked_transaction()?;
        write.execute_batch(step)?;
        write.pragma_update(None, "user_version", next)?;
        write.commit()?;
    }
    Ok(())
}

pub struct Store {
    db: Connection,
    folder: PathBuf,
}

/// Which chain of a person this machine knows, and how much of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub genesis: String,
    pub len: u32,
    pub head: String,
    /// The place of the first of the person's chains that is believed. Those before it are of somebody else, as far as
    /// this machine can tell.
    pub since: u32,
    /// The two people compared their safety numbers.
    pub verified: bool,
}

/// Who signed somebody into a private conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Voucher {
    pub person: String,
    /// With which of their chains.
    pub genesis: String,
    /// Its machine was out of use by then.
    #[serde(default)]
    pub removed: bool,
}

/// What a private conversation's state does not say, and giving its key depends on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Trust {
    /// Who brought each member in.
    pub by: BTreeMap<String, Voucher>,
    /// The number of the last change that took somebody out. A key made before it is one they have.
    pub out: u64,
    /// The latest time the server gave an entry. It does not go back, whatever a later one says.
    pub latest: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Talk {
    pub id: String,
    /// None until its first entry was read.
    pub conversation: Option<Conversation>,
    pub trust: Trust,
    pub cursor: u64,
    /// The last number the person has read.
    pub seen: u64,
    pub muted: bool,
    /// Not readable any more: this person left or was taken out.
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub conversation: String,
    pub seq: u64,
    pub person: String,
    pub at: i64,
    pub text: String,
    pub thread: Option<String>,
    pub files: Vec<FileRef>,
    pub mentions: Vec<String>,
    pub agent: bool,
    pub edited: Option<i64>,
    pub deleted: bool,
    /// Set when this is not a message but a change of the conversation.
    pub change: Option<Op>,
    /// Why this may not be from whom it says.
    pub doubt: Option<String>,
    /// The entries that edited it, which go with it when it is deleted.
    pub edits: Vec<String>,
    /// An answer that is shown in the conversation, too.
    pub also: bool,
    pub previews: Vec<Preview>,
    pub more: More,
}

impl Message {
    /// Every file that came with it, the pictures of its previews among them.
    pub fn all_files(&self) -> impl Iterator<Item = &FileRef> {
        let pictures = self.previews.iter().filter_map(|p| p.image.as_ref());
        self.files.iter().chain(pictures)
    }
}

/// What few messages have, kept as one text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct More {
    /// What the person does, not what they say.
    pub me: bool,
    /// It names whoever was active when it came.
    pub here: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<Forward>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<App>,
    // Kept as they were sent. Whoever shows them goes by [`crate::core::Core::parts_of`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub things: Vec<Thing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<Voice>,
}

impl More {
    /// What stands at the end of the text for the question, the cards and the voice.
    pub fn ending(&self) -> String {
        parts::ending(self.ask.as_ref(), &self.things, self.voice.as_ref())
    }
}

/// A change of a message by who wrote it.
pub struct Edit<'a> {
    /// The entry that makes it.
    pub id: &'a str,
    pub seq: u64,
    pub at: i64,
    pub text: &'a str,
    pub mentions: &'a [String],
    pub previews: Option<&'a [Preview]>,
}

/// Where a message was pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub target: String,
    pub person: String,
    pub seq: u64,
}

/// What waits to be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
// Nearly all that waits is a message: a box would save nothing.
#[allow(clippy::large_enum_variant)]
pub enum Item {
    Content {
        content: Content,
    },
    Delete {
        target: String,
        #[serde(default)]
        edits: Vec<String>,
        files: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub id: String,
    pub conversation: String,
    pub item: Item,
    pub at: i64,
    pub error: Option<String>,
}

impl Outgoing {
    /// The message it shows on: itself, or the one it changes.
    pub fn shows(&self) -> &str {
        match &self.item {
            Item::Content {
                content:
                    Content::Edit { target, .. }
                    | Content::React { target, .. }
                    | Content::Pin { target, .. },
            }
            | Item::Delete { target, .. } => target,
            Item::Content { .. } => &self.id,
        }
    }
}

/// `(messages, mentions of me)` a person has not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unread {
    pub messages: u64,
    pub mentions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replies {
    pub count: u64,
    pub last_at: i64,
    pub people: Vec<String>,
    /// What the person did not read, in a thread that is theirs: they began it, answered in it, or are named there.
    pub unread: u64,
    /// The last one they read.
    pub seen: u64,
}

/// Of an answer in a thread, what counting takes.
struct Answer {
    person: String,
    at: i64,
    seq: u64,
    named: bool,
    /// It stands in the conversation, too, and was read there.
    read_outside: bool,
}

pub fn broken(error: impl std::fmt::Display) -> ChatError {
    tracing::error!(%error, "the chat's local data failed");
    ChatError::new(
        "STORAGE",
        "The chat could not read or write its data on this machine.",
    )
}

pub(crate) fn to_json(value: &impl Serialize) -> Res<String> {
    serde_json::to_string(value).map_err(broken)
}

pub(crate) fn json<T: DeserializeOwned>(row: &Row<'_>, at: usize) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub(crate) fn maybe<T: DeserializeOwned>(row: &Row<'_>, at: usize) -> rusqlite::Result<Option<T>> {
    match row.get_ref(at)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => json(row, at).map(Some),
    }
}

pub(crate) const MESSAGE: &str = "id, conversation, seq, person, at, text, thread, files, mentions, agent, edited, deleted, change, doubt, edits, also, previews, more";

pub(crate) fn message(row: &Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: row.get(0)?,
        conversation: row.get(1)?,
        seq: row.get(2)?,
        person: row.get(3)?,
        at: row.get(4)?,
        text: row.get(5)?,
        thread: row.get(6)?,
        files: json(row, 7)?,
        mentions: json(row, 8)?,
        agent: row.get(9)?,
        edited: row.get(10)?,
        deleted: row.get(11)?,
        change: maybe(row, 12)?,
        doubt: row.get(13)?,
        edits: json(row, 14)?,
        also: row.get(15)?,
        previews: json(row, 16)?,
        more: json(row, 17)?,
    })
}

/// What a message shown in the main list is: not a reply that only its thread has, and not an empty place nobody
/// answered.
const LISTED: &str = "(thread IS NULL OR also) AND (NOT deleted OR EXISTS
  (SELECT 1 FROM messages r WHERE r.thread = m.id AND r.conversation = m.conversation AND NOT r.deleted))";
/// A thread is of the conversation its first message is in: a reply sent elsewhere is not in it.
const SAME: &str = "conversation = (SELECT conversation FROM messages WHERE id = ?1)";

impl Store {
    pub fn open(folder: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(folder.join("files"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        }
        let db = Connection::open(folder.join("chat.db"))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "secure_delete", "ON")?;
        migrate(&db)?;
        Ok(Self {
            db,
            folder: folder.to_owned(),
        })
    }

    pub(crate) fn run(&self, sql: &str, params: impl rusqlite::Params) -> Res<usize> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.execute(params))
            .map_err(broken)
    }

    pub(crate) fn rows<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Res<Vec<T>> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.query_map(params, row)?.collect())
            .map_err(broken)
    }

    pub(crate) fn row<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        row: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Res<Option<T>> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.query_row(params, row).optional())
            .map_err(broken)
    }

    /// Runs `write` as one: all of it is kept, or nothing.
    pub fn atomic<T>(&self, write: impl FnOnce() -> Res<T>) -> Res<T> {
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(broken)?;
        let result = write();
        let end = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
        self.db.execute_batch(end).map_err(broken)?;
        result
    }

    /// Everything that was said leaves this machine: it was removed, or the person started over. Whose keys are known
    /// stays, or the server could show others at that very moment; `forget` is who gave theirs up.
    pub fn wipe(&self, forget: Option<&str>) -> Res<()> {
        self.atomic(|| {
            if let Some(person) = forget {
                self.run("DELETE FROM pins WHERE person = ?1", [person])?;
            }
            for table in PRIVATE {
                self.run(&format!("DELETE FROM {table}"), [])?;
            }
            self.run("INSERT INTO words (words) VALUES ('delete-all')", [])?;
            Ok(())
        })?;
        for file in std::fs::read_dir(self.folder.join("files"))
            .map_err(broken)?
            .flatten()
        {
            std::fs::remove_file(file.path()).map_err(broken)?;
        }
        self.db
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM")
            .map_err(broken)
    }

    pub fn get(&self, key: &str) -> Res<Option<String>> {
        self.row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
    }

    pub fn set(&self, key: &str, value: &str) -> Res<()> {
        self.run(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
            [key, value],
        )
        .map(drop)
    }

    pub fn unset(&self, key: &str) -> Res<()> {
        self.run("DELETE FROM meta WHERE key = ?1", [key]).map(drop)
    }

    /* people */

    pub fn pins(&self) -> Res<BTreeMap<String, Pin>> {
        Ok(self
            .rows(
                "SELECT person, genesis, len, head, since, verified FROM pins",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        Pin {
                            genesis: r.get(1)?,
                            len: r.get(2)?,
                            head: r.get(3)?,
                            since: r.get(4)?,
                            verified: r.get(5)?,
                        },
                    ))
                },
            )?
            .into_iter()
            .collect())
    }

    pub fn pin(&self, person: &str, pin: &Pin) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO pins (person, genesis, len, head, since, verified) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![person, pin.genesis, pin.len, pin.head, pin.since, pin.verified],
        )
        .map(drop)
    }

    /* conversations */

    pub fn talks(&self) -> Res<Vec<Talk>> {
        self.rows(
            "SELECT id, state, trust, cursor, seen, muted, gone, name, topic
             FROM conversations LEFT JOIN called ON conversation = id",
            [],
            talk,
        )
    }

    pub fn talk(&self, id: &str) -> Res<Option<Talk>> {
        self.row(
            "SELECT id, state, trust, cursor, seen, muted, gone, name, topic
             FROM conversations LEFT JOIN called ON conversation = id WHERE id = ?1",
            [id],
            talk,
        )
    }

    pub fn add_talk(&self, id: &str) -> Res<()> {
        self.run("INSERT OR IGNORE INTO conversations (id) VALUES (?1)", [id])
            .map(drop)
    }

    pub fn save_talk(&self, talk: &Talk) -> Res<()> {
        let state = talk.conversation.as_ref().map(to_json).transpose()?;
        self.run(
            "UPDATE conversations SET state = ?2, trust = ?3, cursor = ?4 WHERE id = ?1",
            params![talk.id, state, to_json(&talk.trust)?, talk.cursor],
        )?;
        self.note_taken_here(&talk.id)
    }

    /// Notes that an entry came. False when it had come before: a signed text is good once.
    pub fn take(&self, conversation: &str, id: &str) -> Res<bool> {
        self.run(
            "INSERT OR IGNORE INTO taken (conversation, id) VALUES (?1, ?2)",
            [conversation, id],
        )
        .map(|n| n > 0)
    }

    /// Which conversations can still be read, and which are muted. True when something changed.
    pub fn set_flags(&self, readable: &BTreeSet<&str>, muted: &BTreeSet<&str>) -> Res<bool> {
        let mut changed = false;
        for talk in self.talks()? {
            let (gone, mute) = (
                !readable.contains(talk.id.as_str()),
                muted.contains(talk.id.as_str()),
            );
            if (gone, mute) != (talk.gone, talk.muted) {
                changed = true;
                self.run(
                    "UPDATE conversations SET gone = ?2, muted = ?3 WHERE id = ?1",
                    params![talk.id, gone, mute],
                )?;
            }
        }
        Ok(changed)
    }

    /// Moves the read mark as the server says it, unless one of this machine still has to be told.
    pub fn read_there(&self, id: &str, seq: u64) -> Res<bool> {
        self.run(
            "UPDATE conversations SET seen = ?2 WHERE id = ?1 AND told AND seen <> ?2",
            params![id, seq],
        )
        .map(|n| n > 0)
    }

    /// Moves the read mark here. The server is told next.
    pub fn read_here(&self, id: &str, seq: u64) -> Res<bool> {
        self.run(
            "UPDATE conversations SET seen = ?2, told = 0 WHERE id = ?1 AND seen <> ?2",
            params![id, seq],
        )
        .map(|n| n > 0)
    }

    /// The same for a thread, whose mark only goes forward.
    pub fn thread_read_there(&self, read: &ThreadRead) -> Res<bool> {
        self.run(
            "INSERT INTO threads (id, conversation, seen, told) VALUES (?1, ?2, ?3, 1) ON CONFLICT (id) DO UPDATE SET seen = ?3, told = 1
             WHERE seen < ?3",
            params![read.thread, read.conversation, read.seq],
        )
        .map(|n| n > 0)
    }

    pub fn thread_read_here(&self, conversation: &str, root: &str, seq: u64) -> Res<bool> {
        self.run(
            "INSERT INTO threads (id, conversation, seen, told) VALUES (?1, ?2, ?3, 0) ON CONFLICT (id) DO UPDATE SET seen = ?3, told = 0
             WHERE seen < ?3",
            params![root, conversation, seq],
        )
        .map(|n| n > 0)
    }

    /// What the server was not told yet.
    pub fn untold(&self) -> Res<Vec<ReadMark>> {
        self.rows(
            "SELECT id, NULL, seen FROM conversations WHERE NOT told AND NOT gone
             UNION ALL SELECT t.conversation, t.id, t.seen FROM threads t JOIN conversations c ON c.id = t.conversation
             WHERE NOT t.told AND NOT c.gone",
            [],
            |r| {
                Ok(ReadMark {
                    conversation: r.get(0)?,
                    thread: r.get(1)?,
                    seq: r.get(2)?,
                    back: true,
                })
            },
        )
    }

    pub fn told(&self, mark: &ReadMark) -> Res<()> {
        let done = match &mark.thread {
            None => self.run(
                "UPDATE conversations SET told = 1 WHERE id = ?1 AND seen = ?2",
                params![mark.conversation, mark.seq],
            ),
            Some(root) => self.run(
                "UPDATE threads SET told = 1 WHERE id = ?1 AND seen = ?2",
                params![root, mark.seq],
            ),
        };
        done.map(drop)
    }

    /// Of the main list. Threads are read by themselves ([`Store::replies`]), but for an answer that stands in both
    /// places: read in one of them, it is read.
    pub fn unread(&self, conversation: &str, me: &str) -> Res<Unread> {
        let sql = "SELECT count(*), coalesce(sum(EXISTS (SELECT 1 FROM json_each(m.mentions) WHERE value IN (?2, '*'))), 0)
             FROM messages m JOIN conversations c ON c.id = m.conversation
             WHERE m.conversation = ?1 AND m.seq > c.seen AND m.person <> ?2 AND m.change IS NULL
               AND NOT m.deleted AND (m.thread IS NULL OR m.also
                 AND m.seq > coalesce((SELECT seen FROM threads WHERE id = m.thread), 0)
                 AND NOT EXISTS (SELECT 1 FROM messages r WHERE r.thread = m.thread AND r.seq > m.seq
                   AND r.person = ?2 AND r.conversation = m.conversation))";
        Ok(self
            .row(sql, [conversation, me], |r| {
                Ok(Unread {
                    messages: r.get(0)?,
                    mentions: r.get(1)?,
                })
            })?
            .unwrap_or_default())
    }

    /// The threads with an answer that stands in the conversation, too, among these numbers: it is read, or unread again,
    /// with the conversation.
    pub fn also_between(&self, conversation: &str, one: u64, other: u64) -> Res<Vec<String>> {
        self.rows(
            "SELECT DISTINCT thread FROM messages
             WHERE conversation = ?1 AND seq > min(?2, ?3) AND seq <= max(?2, ?3) AND also AND thread IS NOT NULL",
            params![conversation, one, other],
            |r| r.get(0),
        )
    }

    /// The last thing somebody said in it.
    /// The last message that stands in the conversation itself.
    pub fn last(&self, conversation: &str) -> Res<Option<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages WHERE conversation = ?1 AND change IS NULL AND NOT deleted
               AND (thread IS NULL OR also) ORDER BY seq DESC LIMIT 1"
        );
        self.row(&sql, [conversation], message)
    }

    /* messages */

    /// Adds a message once; its words can be searched from then on. False when it was there.
    pub fn add_message(&self, m: &Message) -> Res<bool> {
        let added = self.run(
            "INSERT OR IGNORE INTO messages
               (id, conversation, seq, person, at, text, thread, files, mentions, agent, edited, deleted, change, doubt,
                also, previews, previews_seq, more)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?3, ?17)",
            params![
                m.id,
                m.conversation,
                m.seq,
                m.person,
                m.at,
                m.text,
                m.thread,
                to_json(&m.files)?,
                to_json(&m.mentions)?,
                m.agent,
                m.edited,
                m.deleted,
                m.change.as_ref().map(to_json).transpose()?,
                m.doubt,
                m.also,
                to_json(&m.previews)?,
                to_json(&m.more)?,
            ],
        )?;
        if added > 0 && m.change.is_none() && !m.deleted {
            self.index(&m.id, &m.text, &m.files)?;
        }
        Ok(added > 0)
    }

    pub(crate) fn index(&self, id: &str, text: &str, files: &[FileRef]) -> Res<()> {
        let mut words = text.to_owned();
        for file in files {
            words.push(' ');
            words.push_str(&file.name);
        }
        self.run(
            "INSERT OR REPLACE INTO words (rowid, text) SELECT n, ?2 FROM messages WHERE id = ?1",
            [id, &words],
        )
        .map(drop)
    }

    pub fn message(&self, id: &str) -> Res<Option<Message>> {
        let sql = format!("SELECT {MESSAGE} FROM messages WHERE id = ?1");
        self.row(&sql, [id], message)
    }

    pub fn edit(&self, target: &Message, edit: &Edit) -> Res<()> {
        if let Some(previews) = edit.previews {
            self.set_previews(&target.id, previews, edit.seq)?;
        }
        // Who only takes a preview away did not write anything else.
        let same = target.text == edit.text && target.mentions == edit.mentions;
        let edited = if same && edit.previews.is_some() {
            target.edited
        } else {
            Some(edit.at)
        };
        self.run(
            "UPDATE messages SET text = ?2, mentions = ?3, edited = ?4, edits = json_insert(edits, '$[#]', ?5) WHERE id = ?1",
            params![target.id, edit.text, to_json(&edit.mentions)?, edited, edit.id],
        )?;
        self.index(&target.id, edit.text, &target.files)
    }

    /// The previews of a message are those of the last entry, by number, that said which.
    pub fn set_previews(&self, id: &str, previews: &[Preview], seq: u64) -> Res<bool> {
        self.run(
            "UPDATE messages SET previews = ?2, previews_seq = ?3 WHERE id = ?1 AND NOT deleted AND previews_seq < ?3",
            params![id, to_json(&previews)?, seq],
        )
        .map(|n| n > 0)
    }

    pub fn delete(&self, target: &Message, person: &str) -> Res<()> {
        self.run(
            "DELETE FROM words WHERE rowid = (SELECT n FROM messages WHERE id = ?1)",
            [&target.id],
        )?;
        for table in ["reactions", "reactions_off", "reaction_times"] {
            let sql = format!("DELETE FROM {table} WHERE target = ?1");
            self.run(&sql, [&target.id])?;
        }
        self.run(
            "UPDATE messages SET person = ?2, text = '', files = '[]', mentions = '[]', previews = '[]', more = '{}',
               deleted = 1 WHERE id = ?1",
            [&target.id, person],
        )?;
        self.drop_files(target);
        Ok(())
    }

    /// The files of a message leave this machine.
    pub(crate) fn drop_files(&self, message: &Message) {
        for file in message.all_files() {
            if let Ok(path) = self.file_path(&file.id) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Somebody whose key is not to be trusted wrote on in a message: it is theirs now. One of a machine that was taken
    /// out stays that, whatever the person accepts.
    pub(crate) fn set_doubt(&self, id: &str, doubt: &str) -> Res<bool> {
        self.run(
            "UPDATE messages SET doubt = ?2 WHERE id = ?1 AND (doubt IS NULL OR doubt = ?3) AND doubt IS NOT ?2",
            [id, doubt, crate::core::DOUBT_CHANGED],
        )
        .map(|n| n > 0)
    }

    /// The person accepted another's new key: what was written with it is theirs.
    pub fn clear_doubt(&self, person: &str, doubt: &str) -> Res<()> {
        self.run(
            "UPDATE messages SET doubt = NULL WHERE person = ?1 AND doubt = ?2",
            [person, doubt],
        )
        .map(drop)
    }

    /// The last one by number counts, so one that was taken back is kept as such.
    pub fn react(
        &self,
        target: &str,
        emoji: &str,
        person: &str,
        on: bool,
        (seq, at): (u64, i64),
    ) -> Res<()> {
        if on {
            let new = self.run(
                "INSERT OR IGNORE INTO reactions (target, emoji, person, seq) SELECT ?1, ?2, ?3, ?4 WHERE NOT EXISTS (
                   SELECT 1 FROM reactions_off WHERE target = ?1 AND emoji = ?2 AND person = ?3 AND seq > ?4)",
                params![target, emoji, person, seq],
            )?;
            if new > 0 {
                // One that an older version took back left its time here.
                self.run(
                    "INSERT OR REPLACE INTO reaction_times (target, emoji, person, at) VALUES (?1, ?2, ?3, ?4)",
                    params![target, emoji, person, at],
                )?;
            }
            return Ok(());
        }
        let which = params![target, emoji, person, seq];
        self.run(
            "DELETE FROM reactions WHERE target = ?1 AND emoji = ?2 AND person = ?3 AND seq < ?4",
            which,
        )?;
        self.run(
            "INSERT INTO reactions_off (target, emoji, person, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (target, emoji, person) DO UPDATE SET seq = max(seq, ?4)",
            which,
        )
        .map(drop)
    }

    /// An older version kept a reaction without its time.
    pub fn reacted_at(&self, target: &str, emoji: &str, person: &str, at: i64) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO reaction_times (target, emoji, person, at)
             SELECT target, emoji, person, ?4 FROM reactions WHERE target = ?1 AND emoji = ?2 AND person = ?3",
            params![target, emoji, person, at],
        )
        .map(drop)
    }

    /// Each reaction with who gave it, in the order they came.
    pub fn given(&self, target: &str) -> Res<Vec<(String, String)>> {
        self.rows(
            "SELECT emoji, person FROM reactions WHERE target = ?1 ORDER BY seq",
            [target],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Each emoji with who gave it, in the order it first came.
    pub fn reactions(&self, target: &str) -> Res<Vec<(String, Vec<String>)>> {
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for (emoji, person) in self.given(target)? {
            match found.iter_mut().find(|(e, _)| *e == emoji) {
                Some((_, people)) => people.push(person),
                None => found.push((emoji, vec![person])),
            }
        }
        Ok(found)
    }

    /* what a conversation has beside its messages; of each, the last one by number counts */

    pub fn pin_message(
        &self,
        conversation: &str,
        target: &str,
        person: &str,
        on: bool,
        seq: u64,
    ) -> Res<bool> {
        self.run(
            "INSERT INTO pinned (conversation, target, person, seq, off) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (conversation, target) DO UPDATE SET person = ?3, seq = ?4, off = ?5
             WHERE seq < ?4",
            params![conversation, target, person, seq, !on],
        )
        .map(|n| n > 0)
    }

    /// Who pinned a message, while it is.
    pub fn pinned(&self, target: &str) -> Res<Option<String>> {
        self.row(
            "SELECT person FROM pinned WHERE target = ?1 AND NOT off",
            [target],
            |r| r.get(0),
        )
    }

    /// What is pinned in a conversation and still there, the last one first.
    pub fn pins_of(&self, conversation: &str) -> Res<Vec<Pinned>> {
        self.rows(
            "SELECT p.target, p.person, p.seq FROM pinned p JOIN messages m ON m.id = p.target
             WHERE p.conversation = ?1 AND NOT p.off AND NOT m.deleted ORDER BY p.seq DESC",
            [conversation],
            |r| {
                Ok(Pinned {
                    target: r.get(0)?,
                    person: r.get(1)?,
                    seq: r.get(2)?,
                })
            },
        )
    }

    pub fn set_bookmarks(&self, conversation: &str, items: &[Bookmark], seq: u64) -> Res<bool> {
        self.run(
            "INSERT INTO bookmarks (conversation, items, seq) VALUES (?1, ?2, ?3)
             ON CONFLICT (conversation) DO UPDATE SET items = ?2, seq = ?3 WHERE seq < ?3",
            params![conversation, to_json(&items)?, seq],
        )
        .map(|n| n > 0)
    }

    /// What its people call a private channel. Answers whether anything is another.
    pub fn set_called(
        &self,
        conversation: &str,
        name: Option<&str>,
        topic: Option<&str>,
        seq: u64,
    ) -> Res<bool> {
        self.run(
            "INSERT OR IGNORE INTO called (conversation) VALUES (?1)",
            [conversation],
        )?;
        let mut changed = 0;
        for (column, value) in [("name", name), ("topic", topic)] {
            if value.is_some() {
                changed += self.run(
                    &format!(
                        "UPDATE called SET {column} = ?2, {column}_seq = ?3
                         WHERE conversation = ?1 AND {column}_seq < ?3"
                    ),
                    params![conversation, value, seq],
                )?;
            }
        }
        Ok(changed > 0)
    }

    /// The numbers of what said last what a private channel is called and what it is for; 0 when nobody did yet.
    pub fn called_at(&self, conversation: &str) -> Res<(u64, u64)> {
        let found = self.row(
            "SELECT name_seq, topic_seq FROM called WHERE conversation = ?1",
            [conversation],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(found.unwrap_or_default())
    }

    /// The name that stands in a channel's creation.
    pub fn made_as(&self, conversation: &str) -> Res<Option<String>> {
        self.row(
            "SELECT json_extract(change, '$.name') FROM messages
             WHERE conversation = ?1 AND json_extract(change, '$.op') = 'create' ORDER BY seq LIMIT 1",
            [conversation],
            |r| r.get(0),
        )
    }

    /// Writes down what a private channel begins with, to go out as `entry`.
    pub fn call_first(&self, conversation: &str, entry: &str, name: &str, topic: &str) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO called (conversation, name, topic, entry) VALUES (?1, ?2, ?3, ?4)",
            [conversation, name, topic, entry],
        )
        .map(drop)
    }

    /// It went out.
    pub fn called_first(&self, conversation: &str, entry: &str) -> Res<()> {
        self.run(
            "UPDATE called SET entry = NULL WHERE conversation = ?1 AND entry = ?2",
            [conversation, entry],
        )
        .map(drop)
    }

    /// The channel was not made.
    pub fn call_nothing(&self, conversation: &str) -> Res<()> {
        self.run("DELETE FROM called WHERE conversation = ?1", [conversation])
            .map(drop)
    }

    /// What private channels begin with that did not go out yet: the channel, the id of the entry, and what it says.
    /// One that is not known here may come: the server may have made it without this machine hearing the answer.
    pub fn to_be_called(&self) -> Res<Vec<(String, String, Content)>> {
        self.rows(
            "SELECT conversation, entry, name, topic FROM called JOIN conversations ON id = conversation
             WHERE NOT gone AND entry IS NOT NULL",
            [],
            |r| {
                let (name, topic) = (r.get(2)?, r.get(3)?);
                Ok((r.get(0)?, r.get(1)?, Content::Called { name, topic }))
            },
        )
    }

    /// Whether a later change of this kind, `rename` or `topic`, is among the messages. One of the version before this
    /// is only there.
    pub fn changed_later(&self, conversation: &str, op: &str, seq: u64) -> Res<bool> {
        let found = self.row(
            "SELECT 1 FROM messages
             WHERE conversation = ?1 AND seq > ?2 AND json_extract(change, '$.op') = ?3 LIMIT 1",
            params![conversation, seq, op],
            |_| Ok(()),
        )?;
        Ok(found.is_some())
    }

    pub fn bookmarks(&self, conversation: &str) -> Res<Vec<Bookmark>> {
        Ok(self
            .row(
                "SELECT items FROM bookmarks WHERE conversation = ?1",
                [conversation],
                |r| json(r, 0),
            )?
            .unwrap_or_default())
    }

    pub fn set_emoji(
        &self,
        name: &str,
        file: Option<&FileRef>,
        person: &str,
        seq: u64,
    ) -> Res<bool> {
        self.run(
            "INSERT INTO emoji (name, person, file, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (name) DO UPDATE SET person = ?2, file = ?3, seq = ?4 WHERE seq < ?4",
            params![name, person, file.map(to_json).transpose()?, seq],
        )
        .map(|n| n > 0)
    }

    /// The team's emoji by name: the picture, and who added it.
    pub fn emoji(&self) -> Res<Vec<(String, FileRef, String)>> {
        self.rows(
            "SELECT name, file, person FROM emoji WHERE file IS NOT NULL ORDER BY name",
            [],
            |r| Ok((r.get(0)?, json(r, 1)?, r.get(2)?)),
        )
    }

    /* pages of messages */

    /// The last `limit` messages, or the last ones before `before` (the main list), oldest first.
    pub fn page(&self, conversation: &str, before: Option<u64>, limit: u32) -> Res<Vec<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages m WHERE conversation = ?1 AND (?2 IS NULL OR seq < ?2) AND {LISTED}
             ORDER BY seq DESC LIMIT ?3"
        );
        let mut found = self.rows(&sql, params![conversation, before, limit], message)?;
        found.reverse();
        Ok(found)
    }

    /// The first `limit` messages after `after` (the main list).
    pub fn page_after(&self, conversation: &str, after: u64, limit: u32) -> Res<Vec<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages m WHERE conversation = ?1 AND seq > ?2 AND {LISTED}
             ORDER BY seq LIMIT ?3"
        );
        self.rows(&sql, params![conversation, after, limit], message)
    }

    /// The last number before a time, or 0. What comes after it in the conversation is from then on.
    pub fn before(&self, conversation: &str, at: i64) -> Res<u64> {
        let last = self.row(
            "SELECT seq FROM messages WHERE conversation = ?1 AND at < ?2 ORDER BY seq DESC LIMIT 1",
            params![conversation, at],
            |r| r.get(0),
        )?;
        Ok(last.unwrap_or(0))
    }

    /// The replies of a thread, oldest first.
    pub fn thread(&self, root: &str) -> Res<Vec<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages WHERE thread = ?1 AND NOT deleted AND {SAME} ORDER BY seq"
        );
        self.rows(&sql, [root], message)
    }

    pub fn replies(&self, root: &str, me: &str) -> Res<Option<Replies>> {
        let sql = format!(
            "SELECT person, at, seq, EXISTS (SELECT 1 FROM json_each(mentions) WHERE value IN (?2, '*')),
               also AND seq <= coalesce((SELECT c.seen FROM conversations c WHERE c.id = messages.conversation), 0)
             FROM messages WHERE thread = ?1 AND NOT deleted AND {SAME} ORDER BY seq"
        );
        let all = self.rows(&sql, [root, me], |r| {
            Ok(Answer {
                person: r.get(0)?,
                at: r.get(1)?,
                seq: r.get(2)?,
                named: r.get(3)?,
                read_outside: r.get(4)?,
            })
        })?;
        let Some(last) = all.last() else {
            return Ok(None);
        };
        let began = self.message(root)?.filter(|m| m.person == me);
        // Who answers has read what is above, on any of their machines.
        let wrote = all.iter().filter(|answer| answer.person == me);
        let own = wrote.map(|answer| answer.seq).next_back();
        let own = own.or(began.map(|m| m.seq));
        let mark = self.row("SELECT seen FROM threads WHERE id = ?1", [root], |r| {
            r.get::<_, u64>(0)
        })?;
        let seen = own.unwrap_or(0).max(mark.unwrap_or(0));
        let after = all.iter().filter(|answer| answer.seq > seen);
        let seen = after
            .take_while(|answer| answer.read_outside)
            .last()
            .map_or(seen, |answer| answer.seq);
        let new = |answer: &&Answer| {
            answer.person != me
                && answer.seq > seen
                && !answer.read_outside
                && (own.is_some() || answer.named)
        };
        let mut replies = Replies {
            count: all.len() as u64,
            last_at: last.at,
            unread: all.iter().filter(new).count() as u64,
            people: Vec::new(),
            seen,
        };
        for answer in all {
            if !replies.people.contains(&answer.person) {
                replies.people.push(answer.person);
            }
        }
        Ok(Some(replies))
    }

    /// The threads that are this person's, by the message each is about; the last ones answered first.
    pub fn threads(&self, me: &str, limit: u32) -> Res<Vec<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages JOIN (
               SELECT r.thread AS root, max(r.seq) AS last, max(r.at) AS last_at FROM messages r
               JOIN messages t ON t.id = r.thread AND t.conversation = r.conversation
               JOIN conversations c ON c.id = r.conversation AND NOT c.gone
               WHERE NOT r.deleted GROUP BY r.thread
               HAVING max(t.person = ?1 OR r.person = ?1
                 OR EXISTS (SELECT 1 FROM json_each(r.mentions) WHERE value IN (?1, '*'))))
             ON root = id ORDER BY last_at DESC, last DESC LIMIT ?2"
        );
        self.rows(&sql, params![me, limit], message)
    }

    /// Who has a part in a thread: who began it and who answered.
    pub fn thread_people(&self, root: &str) -> Res<BTreeSet<String>> {
        let sql = format!(
            "SELECT DISTINCT person FROM messages WHERE id = ?1 OR (thread = ?1 AND {SAME})"
        );
        Ok(self.rows(&sql, [root], |r| r.get(0))?.into_iter().collect())
    }

    /// What a person wrote between these times, the last first.
    pub fn written_by(
        &self,
        person: &str,
        from: i64,
        before: i64,
        limit: u32,
    ) -> Res<Vec<Message>> {
        self.rows(
            &format!(
                "SELECT {MESSAGE} FROM messages WHERE person = ?1 AND at >= ?2 AND at < ?3 AND NOT deleted
                   AND change IS NULL AND conversation IN (SELECT id FROM conversations WHERE NOT gone)
                 ORDER BY at DESC LIMIT ?4"
            ),
            params![person, from, before, limit],
            message,
        )
    }

    /* what can not be opened yet */

    /// `at`: when it came, as [`Trust::latest`] has it.
    pub fn wait(&self, stored: &Stored, at: i64) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO waiting (conversation, seq, stored, at) VALUES (?1, ?2, ?3, ?4)",
            params![stored.conversation, stored.seq, to_json(stored)?, at],
        )
        .map(drop)
    }

    pub fn waiting(&self) -> Res<Vec<(Stored, i64)>> {
        self.rows(
            "SELECT stored, at FROM waiting ORDER BY conversation, seq",
            [],
            |r| Ok((json(r, 0)?, r.get(1)?)),
        )
    }

    pub fn waited(&self, stored: &Stored) -> Res<()> {
        self.run(
            "DELETE FROM waiting WHERE conversation = ?1 AND seq = ?2",
            params![stored.conversation, stored.seq],
        )
        .map(drop)
    }

    /// Whether something that came before this one still waits.
    pub fn waits_before(&self, stored: &Stored) -> Res<bool> {
        Ok(self
            .row(
                "SELECT 1 FROM waiting WHERE conversation = ?1 AND seq < ?2 LIMIT 1",
                params![stored.conversation, stored.seq],
                |_| Ok(()),
            )?
            .is_some())
    }

    /// How many entries of a conversation this machine has no key for.
    pub fn locked(&self, conversation: &str) -> Res<u64> {
        Ok(self
            .row(
                "SELECT count(*) FROM waiting WHERE conversation = ?1",
                [conversation],
                |r| r.get(0),
            )?
            .unwrap_or(0))
    }

    /* what waits to be sent */

    pub fn queue(&self, out: &Outgoing) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO outbox (id, conversation, item, at, error) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![out.id, out.conversation, to_json(&out.item)?, out.at, out.error],
        )
        .map(drop)
    }

    /// Another content for what waits already, in its place.
    pub fn queue_again(&self, out: &Outgoing) -> Res<()> {
        self.run(
            "UPDATE outbox SET item = ?2 WHERE id = ?1",
            params![out.id, to_json(&out.item)?],
        )
        .map(drop)
    }

    /// Takes out of it what waits for its time among the person's own things, and what waited there and was deleted.
    pub(crate) fn hold_scheduled_back(&self) -> Res<()> {
        self.run(
            "DELETE FROM outbox WHERE EXISTS (SELECT 1 FROM personal WHERE key = ?1 || outbox.id)",
            [crate::personal::LATER],
        )
        .map(drop)
    }

    pub fn outbox(&self) -> Res<Vec<Outgoing>> {
        self.rows(
            "SELECT id, conversation, item, at, error FROM outbox ORDER BY n",
            [],
            outgoing,
        )
    }

    pub fn outgoing(&self, id: &str) -> Res<Option<Outgoing>> {
        self.row(
            "SELECT id, conversation, item, at, error FROM outbox WHERE id = ?1",
            [id],
            outgoing,
        )
    }

    pub fn sent(&self, id: &str) -> Res<bool> {
        self.run("DELETE FROM outbox WHERE id = ?1", [id])
            .map(|n| n > 0)
    }

    pub fn set_error(&self, id: &str, error: Option<&str>) -> Res<bool> {
        self.run(
            "UPDATE outbox SET error = ?2 WHERE id = ?1",
            params![id, error],
        )
        .map(|n| n > 0)
    }

    /* files */

    /// Where a file is kept. The id comes from who sent it, so one that is no id names nothing.
    pub fn file_path(&self, id: &str) -> Res<PathBuf> {
        check_id(id)?;
        Ok(self.folder.join("files").join(id))
    }

    pub fn add_upload(&self, conversation: &str, file: &FileRef, at: i64) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO uploads (id, conversation, file, at) VALUES (?1, ?2, ?3, ?4)",
            params![file.id, conversation, to_json(file)?, at],
        )
        .map(drop)
    }

    pub fn upload(&self, id: &str, conversation: &str) -> Res<Option<FileRef>> {
        self.row(
            "SELECT file FROM uploads WHERE id = ?1 AND conversation = ?2",
            [id, conversation],
            |r| json(r, 0),
        )
    }

    /// The conversation a file was put into that is not sent yet.
    pub fn upload_to(&self, id: &str) -> Res<Option<String>> {
        self.row(
            "SELECT conversation FROM uploads WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
    }

    pub fn uploads_before(&self, at: i64) -> Res<Vec<String>> {
        self.rows("SELECT id FROM uploads WHERE at < ?1", [at], |r| r.get(0))
    }

    /// Whether a message has this file, also one that waits to go out.
    pub fn is_sent(&self, file: &str) -> Res<bool> {
        self.db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM messages WHERE files <> '[]' AND instr(files, ?1))
                     OR EXISTS (SELECT 1 FROM outbox WHERE instr(item, ?1))",
                [file],
                |r| r.get(0),
            )
            .map_err(broken)
    }

    pub fn drop_upload(&self, id: &str) -> Res<()> {
        self.run("DELETE FROM uploads WHERE id = ?1", [id])
            .map(drop)
    }
}

fn talk(r: &Row<'_>) -> rusqlite::Result<Talk> {
    let mut conversation: Option<Conversation> = maybe(r, 1)?;
    if let Some(known) = &mut conversation {
        let (name, topic): (Option<String>, Option<String>) = (r.get(7)?, r.get(8)?);
        known.name = name.unwrap_or(std::mem::take(&mut known.name));
        known.topic = topic.unwrap_or(std::mem::take(&mut known.topic));
    }
    Ok(Talk {
        id: r.get(0)?,
        conversation,
        trust: maybe(r, 2)?.unwrap_or_default(),
        cursor: r.get(3)?,
        seen: r.get(4)?,
        muted: r.get(5)?,
        gone: r.get(6)?,
    })
}

fn outgoing(r: &Row<'_>) -> rusqlite::Result<Outgoing> {
    Ok(Outgoing {
        id: r.get(0)?,
        conversation: r.get(1)?,
        item: json(r, 2)?,
        at: r.get(3)?,
        error: r.get(4)?,
    })
}
