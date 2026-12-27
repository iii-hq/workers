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
use iii_chat_protocol::entry::{Content, FileRef};
use iii_chat_protocol::{ChatError, Res, check_id};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

const SCHEMA: &str = "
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
}

/// What waits to be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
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
                content: Content::Edit { target, .. } | Content::React { target, .. },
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

pub fn broken(error: impl std::fmt::Display) -> ChatError {
    tracing::error!(%error, "the chat's local data failed");
    ChatError::new(
        "STORAGE",
        "The chat could not read or write its data on this machine.",
    )
}

fn to_json(value: &impl Serialize) -> Res<String> {
    serde_json::to_string(value).map_err(broken)
}

fn json<T: DeserializeOwned>(row: &Row<'_>, at: usize) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn maybe<T: DeserializeOwned>(row: &Row<'_>, at: usize) -> rusqlite::Result<Option<T>> {
    match row.get_ref(at)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => json(row, at).map(Some),
    }
}

const MESSAGE: &str = "id, conversation, seq, person, at, text, thread, files, mentions, agent, edited, deleted, change, doubt, edits";

fn message(row: &Row<'_>) -> rusqlite::Result<Message> {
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
    })
}

/// What a message shown in the main list is: not a reply, and not an empty place nobody answered.
const LISTED: &str = "thread IS NULL AND (NOT deleted OR EXISTS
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
        db.execute_batch(SCHEMA)?;
        Ok(Self {
            db,
            folder: folder.to_owned(),
        })
    }

    fn run(&self, sql: &str, params: impl rusqlite::Params) -> Res<usize> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.execute(params))
            .map_err(broken)
    }

    fn rows<T>(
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

    fn row<T>(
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
            for table in [
                "meta",
                "taken",
                "threads",
                "conversations",
                "messages",
                "reactions",
                "waiting",
                "outbox",
                "uploads",
            ] {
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
            "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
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
            "SELECT id, state, trust, cursor, seen, muted, gone FROM conversations",
            [],
            talk,
        )
    }

    pub fn talk(&self, id: &str) -> Res<Option<Talk>> {
        self.row(
            "SELECT id, state, trust, cursor, seen, muted, gone FROM conversations WHERE id = ?1",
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
        )
        .map(drop)
    }

    /// Notes that an entry came. False when it had come before: a signed text is good once.
    pub fn take(&self, conversation: &str, id: &str) -> Res<bool> {
        self.run(
            "INSERT OR IGNORE INTO taken VALUES (?1, ?2)",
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
            "INSERT INTO threads VALUES (?1, ?2, ?3, 1) ON CONFLICT (id) DO UPDATE SET seen = ?3, told = 1
             WHERE seen < ?3",
            params![read.thread, read.conversation, read.seq],
        )
        .map(|n| n > 0)
    }

    pub fn thread_read_here(&self, conversation: &str, root: &str, seq: u64) -> Res<bool> {
        self.run(
            "INSERT INTO threads VALUES (?1, ?2, ?3, 0) ON CONFLICT (id) DO UPDATE SET seen = ?3, told = 0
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

    /// Of the main list. Threads are read by themselves: [`Store::replies`].
    pub fn unread(&self, conversation: &str, me: &str) -> Res<Unread> {
        let sql = "SELECT count(*), coalesce(sum(EXISTS (SELECT 1 FROM json_each(m.mentions) WHERE value IN (?2, '*'))), 0)
             FROM messages m JOIN conversations c ON c.id = m.conversation
             WHERE m.conversation = ?1 AND m.seq > c.seen AND m.person <> ?2 AND m.change IS NULL
               AND NOT m.deleted AND m.thread IS NULL";
        Ok(self
            .row(sql, [conversation, me], |r| {
                Ok(Unread {
                    messages: r.get(0)?,
                    mentions: r.get(1)?,
                })
            })?
            .unwrap_or_default())
    }

    /// The last thing somebody said in it.
    pub fn last(&self, conversation: &str) -> Res<Option<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages WHERE conversation = ?1 AND change IS NULL AND NOT deleted
             ORDER BY seq DESC LIMIT 1"
        );
        self.row(&sql, [conversation], message)
    }

    /* messages */

    /// Adds a message once; its words can be searched from then on.
    pub fn add_message(&self, m: &Message) -> Res<()> {
        let added = self.run(
            "INSERT OR IGNORE INTO messages
               (id, conversation, seq, person, at, text, thread, files, mentions, agent, edited, deleted, change, doubt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
            ],
        )?;
        if added > 0 && m.change.is_none() && !m.deleted {
            self.index(&m.id, &m.text, &m.files)?;
        }
        Ok(())
    }

    fn index(&self, id: &str, text: &str, files: &[FileRef]) -> Res<()> {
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

    pub fn edit(
        &self,
        target: &Message,
        by: &str,
        text: &str,
        mentions: &[String],
        at: i64,
    ) -> Res<()> {
        self.run(
            "UPDATE messages SET text = ?2, mentions = ?3, edited = ?4, edits = json_insert(edits, '$[#]', ?5) WHERE id = ?1",
            params![target.id, text, to_json(&mentions)?, at, by],
        )?;
        self.index(&target.id, text, &target.files)
    }

    pub fn delete(&self, target: &Message, person: &str) -> Res<()> {
        self.run(
            "DELETE FROM words WHERE rowid = (SELECT n FROM messages WHERE id = ?1)",
            [&target.id],
        )?;
        self.run("DELETE FROM reactions WHERE target = ?1", [&target.id])?;
        self.run(
            "UPDATE messages SET person = ?2, text = '', files = '[]', mentions = '[]', deleted = 1 WHERE id = ?1",
            [&target.id, person],
        )?;
        for file in &target.files {
            if let Ok(path) = self.file_path(&file.id) {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }

    /// The person accepted another's new key: what was written with it is theirs.
    pub fn clear_doubt(&self, person: &str, doubt: &str) -> Res<()> {
        self.run(
            "UPDATE messages SET doubt = NULL WHERE person = ?1 AND doubt = ?2",
            [person, doubt],
        )
        .map(drop)
    }

    pub fn react(&self, target: &str, emoji: &str, person: &str, on: bool, seq: u64) -> Res<()> {
        if on {
            self.run(
                "INSERT OR IGNORE INTO reactions VALUES (?1, ?2, ?3, ?4)",
                params![target, emoji, person, seq],
            )
        } else {
            self.run(
                "DELETE FROM reactions WHERE target = ?1 AND emoji = ?2 AND person = ?3",
                [target, emoji, person],
            )
        }
        .map(drop)
    }

    /// Each emoji with who gave it, in the order it first came.
    pub fn reactions(&self, target: &str) -> Res<Vec<(String, Vec<String>)>> {
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for (emoji, person) in self.rows(
            "SELECT emoji, person FROM reactions WHERE target = ?1 ORDER BY seq",
            [target],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )? {
            match found.iter_mut().find(|(e, _)| *e == emoji) {
                Some((_, people)) => people.push(person),
                None => found.push((emoji, vec![person])),
            }
        }
        Ok(found)
    }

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

    /// The replies of a thread, oldest first.
    pub fn thread(&self, root: &str) -> Res<Vec<Message>> {
        let sql = format!(
            "SELECT {MESSAGE} FROM messages WHERE thread = ?1 AND NOT deleted AND {SAME} ORDER BY seq"
        );
        self.rows(&sql, [root], message)
    }

    pub fn replies(&self, root: &str, me: &str) -> Res<Option<Replies>> {
        let sql = format!(
            "SELECT person, at, seq, EXISTS (SELECT 1 FROM json_each(mentions) WHERE value IN (?2, '*'))
             FROM messages WHERE thread = ?1 AND NOT deleted AND {SAME} ORDER BY seq"
        );
        let all = self.rows(&sql, [root, me], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?;
        let Some((_, last_at, ..)) = all.last() else {
            return Ok(None);
        };
        let began = self.message(root)?.filter(|m| m.person == me);
        // Who answers has read what is above, on any of their machines.
        let wrote = all.iter().filter(|(person, ..)| person == me);
        let own = wrote.map(|(_, _, seq, _)| *seq).next_back();
        let own = own.or(began.map(|m| m.seq));
        let mark = self.row("SELECT seen FROM threads WHERE id = ?1", [root], |r| {
            r.get::<_, u64>(0)
        })?;
        let seen = own.unwrap_or(0).max(mark.unwrap_or(0));
        let new = |(person, _, seq, named): &&(String, i64, u64, bool)| {
            person != me && *seq > seen && (own.is_some() || *named)
        };
        let mut replies = Replies {
            count: all.len() as u64,
            last_at: *last_at,
            unread: all.iter().filter(new).count() as u64,
            people: Vec::new(),
            seen,
        };
        for (person, ..) in all {
            if !replies.people.contains(&person) {
                replies.people.push(person);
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

    /// The newest messages with every word, the last one also when it is only begun.
    pub fn search(
        &self,
        query: &str,
        conversation: Option<&str>,
        person: Option<&str>,
        limit: u32,
    ) -> Res<Vec<Message>> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| format!("\"{word}\"*"))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let columns = MESSAGE
            .split(", ")
            .map(|column| format!("m.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {columns} FROM words w JOIN messages m ON m.n = w.rowid
             JOIN conversations c ON c.id = m.conversation
             WHERE words MATCH ?1 AND NOT m.deleted AND NOT c.gone
               AND (?2 IS NULL OR m.conversation = ?2) AND (?3 IS NULL OR m.person = ?3)
             ORDER BY m.at DESC LIMIT ?4"
        );
        self.rows(
            &sql,
            params![words.join(" "), conversation, person, limit],
            message,
        )
    }

    /* what can not be opened yet */

    /// `at`: when it came, as [`Trust::latest`] has it.
    pub fn wait(&self, stored: &Stored, at: i64) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO waiting VALUES (?1, ?2, ?3, ?4)",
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

    pub fn outbox(&self) -> Res<Vec<Outgoing>> {
        self.rows(
            "SELECT id, conversation, item, at, error FROM outbox ORDER BY n",
            [],
            |r| {
                Ok(Outgoing {
                    id: r.get(0)?,
                    conversation: r.get(1)?,
                    item: json(r, 2)?,
                    at: r.get(3)?,
                    error: r.get(4)?,
                })
            },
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
            "INSERT OR REPLACE INTO uploads VALUES (?1, ?2, ?3, ?4)",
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

    pub fn drop_upload(&self, id: &str) -> Res<()> {
        self.run("DELETE FROM uploads WHERE id = ?1", [id])
            .map(drop)
    }
}

fn talk(r: &Row<'_>) -> rusqlite::Result<Talk> {
    Ok(Talk {
        id: r.get(0)?,
        conversation: maybe(r, 1)?,
        trust: maybe(r, 2)?.unwrap_or_default(),
        cursor: r.get(3)?,
        seen: r.get(4)?,
        muted: r.get(5)?,
        gone: r.get(6)?,
    })
}
