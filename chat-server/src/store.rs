//! The SQLite file: signed texts as they came, and what is looked up by.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iii_chat_protocol::api::{ReadMark, Stored, StoredKeys, ThreadRead};
use iii_chat_protocol::chain::PersonBox;
use iii_chat_protocol::conversation::{Conversation, KeyBatch};
use iii_chat_protocol::people::About;
use iii_chat_protocol::{ChatError, Res, Signed};
use rusqlite::{Connection, OptionalExtension, params};

/// What brings the data from one version to the next, oldest first: a file says in `user_version` how many of them it
/// had. A step that was released never changes; what is new is a new step at the end. The first is what the releases
/// without a version made, so that it does nothing to their files.
const STEPS: &[&str] = &["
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
CREATE TABLE IF NOT EXISTS doors (
  person TEXT NOT NULL, door TEXT NOT NULL, machine TEXT NOT NULL,
  PRIMARY KEY (person, door, machine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reads (
  person TEXT NOT NULL, conversation TEXT NOT NULL, thread TEXT NOT NULL DEFAULT '', seq INTEGER NOT NULL,
  PRIMARY KEY (person, conversation, thread)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS mutes (
  person TEXT NOT NULL, conversation TEXT NOT NULL,
  PRIMARY KEY (person, conversation)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, person TEXT NOT NULL, total INTEGER NOT NULL,
  at INTEGER NOT NULL) WITHOUT ROWID;
", "
CREATE TABLE about (person TEXT PRIMARY KEY, about TEXT NOT NULL) WITHOUT ROWID;
",
    // Whose each emoji of the team is. The first server of one takes no entry of this kind, so none is missing.
    "
CREATE TABLE emoji (
  name TEXT PRIMARY KEY, person TEXT NOT NULL, file TEXT NOT NULL) WITHOUT ROWID;
"];

/// Each step is kept whole or not at all, also when the machine goes off in the middle.
fn migrate(db: &Connection) -> anyhow::Result<()> {
    let done: usize = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    anyhow::ensure!(
        done <= STEPS.len(),
        "A newer version of chat-server wrote this data. Update chat-server."
    );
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
    pub db: Connection,
    files: PathBuf,
}

pub fn broken(error: impl std::fmt::Display) -> ChatError {
    tracing::error!(%error, "the chat's database failed");
    ChatError::new(
        "STORAGE",
        "The chat server could not read or write its data.",
    )
}

/// Rows as a vector, any failure as [`broken`].
macro_rules! rows {
    ($db:expr, $sql:expr, $params:expr, $row:expr) => {{
        let mut statement = $db.prepare_cached($sql).map_err(broken)?;
        statement
            .query_map($params, $row)
            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
            .map_err(broken)?
    }};
}

impl Store {
    pub fn open(folder: &Path) -> anyhow::Result<Self> {
        let files = folder.join("files");
        std::fs::create_dir_all(&files)?;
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
        Ok(Self { db, files })
    }

    /// Runs `write` as one: all of it is kept, or nothing.
    pub fn atomic<T>(&self, write: impl FnOnce(&Self) -> Res<T>) -> Res<T> {
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(broken)?;
        let result = write(self);
        let end = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
        self.db.execute_batch(end).map_err(broken)?;
        result
    }

    fn run(&self, sql: &str, params: impl rusqlite::Params) -> Res<usize> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.execute(params))
            .map_err(broken)
    }

    pub fn version(&self) -> Res<u64> {
        self.db
            .query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(broken)
            .map(|v| v.and_then(|v| v.parse().ok()).unwrap_or(1))
    }

    pub fn set_version(&self, version: u64) -> Res<()> {
        self.run(
            "INSERT INTO meta (key, value) VALUES ('version', ?1) ON CONFLICT (key) DO UPDATE SET value = ?1",
            [version.to_string()],
        )
        .map(drop)
    }

    /* people */

    /// Every person's chains, oldest first.
    pub fn chains(&self) -> Res<BTreeMap<String, Vec<Vec<Signed>>>> {
        let mut people: BTreeMap<String, Vec<Vec<Signed>>> = BTreeMap::new();
        for (person, chain, link) in rows!(
            self.db,
            "SELECT person, chain, payload, signature FROM links ORDER BY person, chain, seq",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?, signed(r, 2)?))
        ) {
            let chains = people.entry(person).or_default();
            if chains.len() <= chain {
                chains.resize(chain + 1, Vec::new());
            }
            chains[chain].push(link);
        }
        Ok(people)
    }

    /// What each person says of themselves.
    pub fn abouts(&self) -> Res<BTreeMap<String, About>> {
        let rows = rows!(self.db, "SELECT person, about FROM about", [], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        });
        Ok(rows
            .into_iter()
            .filter_map(|(person, about)| Some((person, serde_json::from_str(&about).ok()?)))
            .collect())
    }

    pub fn set_about(&self, person: &str, about: &About) -> Res<()> {
        if *about == About::default() {
            return self
                .run("DELETE FROM about WHERE person = ?1", [person])
                .map(drop);
        }
        let about = serde_json::to_string(about).map_err(broken)?;
        self.run(
            "INSERT INTO about (person, about) VALUES (?1, ?2) ON CONFLICT (person) DO UPDATE SET about = ?2",
            [person, &about],
        )
        .map(drop)
    }

    pub fn add_link(&self, person: &str, chain: usize, seq: usize, link: &Signed) -> Res<()> {
        self.run(
            "INSERT INTO links (person, chain, seq, payload, signature) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![person, chain, seq, link.payload, link.signature],
        )
        .map(drop)
    }

    pub fn add_box(&self, person: &str, chain: usize, sealed: &PersonBox) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO boxes (person, chain, epoch, machine, sealed) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                person,
                chain,
                sealed.epoch,
                sealed.machine_id,
                sealed.sealed
            ],
        )
        .map(drop)
    }

    pub fn boxes(&self, person: &str, chain: usize, machine: &str) -> Res<Vec<PersonBox>> {
        Ok(rows!(
            self.db,
            "SELECT epoch, machine, sealed FROM boxes WHERE person = ?1 AND chain = ?2 AND machine = ?3
             ORDER BY epoch",
            params![person, chain, machine],
            |r| Ok(PersonBox {
                epoch: r.get(0)?,
                machine_id: r.get(1)?,
                sealed: r.get(2)?,
            })
        ))
    }

    /// `door`: the machine as the team knows it. That of the first time stays: the same request sent again from another
    /// place, by who saw it, does not bring that place in.
    pub fn add_ask(
        &self,
        person: &str,
        machine: &str,
        door: Option<&str>,
        at: i64,
        ask: &Signed,
    ) -> Res<()> {
        self.run(
            "INSERT INTO asks (person, machine, door, at, payload, signature) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (person, machine) DO UPDATE
             SET at = excluded.at, payload = excluded.payload, signature = excluded.signature",
            params![person, machine, door, at, ask.payload, ask.signature],
        )
        .map(drop)
    }

    /// The person turned a waiting machine away: neither it nor its place on the team comes back as them.
    pub fn refuse(&self, person: &str, machine: &str) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO refused (person, machine) SELECT person, machine FROM asks WHERE person = ?1 AND machine = ?2
             UNION SELECT person, door FROM asks WHERE person = ?1 AND machine = ?2 AND door IS NOT NULL",
            [person, machine],
        )
        .map(drop)
    }

    pub fn is_refused(&self, person: &str, machine: &str) -> Res<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM refused WHERE person = ?1 AND machine = ?2")
            .and_then(|mut s| s.exists([person, machine]))
            .map_err(broken)
    }

    /// A machine of the chat came in by this place on the team.
    pub fn note_door(&self, person: &str, door: &str, machine: &str) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO doors (person, door, machine) VALUES (?1, ?2, ?3)",
            [person, door, machine],
        )
        .map(drop)
    }

    /// The same for a machine that is let in, by the place it asked from.
    pub fn note_door_asked(&self, person: &str, machine: &str) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO doors (person, door, machine) SELECT person, door, machine FROM asks
             WHERE person = ?1 AND machine = ?2 AND door IS NOT NULL",
            [person, machine],
        )
        .map(drop)
    }

    /// The machines that came in by this place, and whether each said that it goes.
    pub fn came_by(&self, person: &str, door: &str) -> Res<Vec<(String, bool)>> {
        Ok(rows!(
            self.db,
            "SELECT machine, EXISTS (SELECT 1 FROM leaves l WHERE l.person = d.person AND l.machine = d.machine)
             FROM doors d WHERE person = ?1 AND door = ?2",
            [person, door],
            |r| Ok((r.get(0)?, r.get(1)?))
        ))
    }

    /// Whether it is known where this machine came in, or that it went by itself.
    pub fn is_placed(&self, person: &str, machine: &str) -> Res<bool> {
        self.db
            .prepare_cached(
                "SELECT 1 FROM doors WHERE person = ?1 AND machine = ?2
                 UNION SELECT 1 FROM leaves WHERE person = ?1 AND machine = ?2",
            )
            .and_then(|mut s| s.exists([person, machine]))
            .map_err(broken)
    }

    pub fn drop_ask(&self, person: &str, machine: &str) -> Res<bool> {
        self.run(
            "DELETE FROM asks WHERE person = ?1 AND machine = ?2",
            [person, machine],
        )
        .map(|n| n > 0)
    }

    pub fn asks(&self, person: &str, since: i64) -> Res<Vec<Signed>> {
        Ok(rows!(
            self.db,
            "SELECT payload, signature FROM asks WHERE person = ?1 AND at > ?2 ORDER BY at",
            params![person, since],
            |r| signed(r, 0)
        ))
    }

    pub fn add_leave(&self, person: &str, machine: &str, leave: &Signed) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO leaves (person, machine, payload, signature) VALUES (?1, ?2, ?3, ?4)",
            params![person, machine, leave.payload, leave.signature],
        )
        .map(drop)
    }

    /// The machines that said they go, and what they signed.
    pub fn leaves(&self, person: &str) -> Res<Vec<(String, Signed)>> {
        Ok(rows!(
            self.db,
            "SELECT machine, payload, signature FROM leaves WHERE person = ?1",
            [person],
            |r| Ok((r.get(0)?, signed(r, 1)?))
        ))
    }

    /* conversations */

    pub fn conversations(&self) -> Res<Vec<(Conversation, u64)>> {
        rows!(
            self.db,
            "SELECT state, head FROM conversations",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?))
        )
        .into_iter()
        .map(|(state, head)| Ok((serde_json::from_str(&state).map_err(broken)?, head)))
        .collect()
    }

    pub fn save_conversation(&self, conversation: &Conversation, head: u64) -> Res<()> {
        let state = serde_json::to_string(conversation).map_err(broken)?;
        self.run(
            "INSERT INTO conversations (id, state, head) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET state = ?2, head = ?3",
            params![conversation.id, state, head],
        )
        .map(drop)
    }

    pub fn add_entry(&self, entry: &Stored, id: &str, person: &str, is_op: bool) -> Res<()> {
        let signed = entry.signed.as_ref();
        self.run(
            "INSERT INTO entries (conversation, seq, id, person, is_op, at, payload, signature)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                entry.conversation,
                entry.seq,
                id,
                person,
                is_op,
                entry.at,
                signed.map(|s| &s.payload),
                signed.map(|s| &s.signature),
            ],
        )
        .map(drop)
    }

    /// `(seq, at, person, is_op)` of an entry by the id its author chose.
    pub fn entry(&self, conversation: &str, id: &str) -> Res<Option<(u64, i64, String, bool)>> {
        self.db
            .prepare_cached(
                "SELECT seq, at, person, is_op FROM entries WHERE conversation = ?1 AND id = ?2",
            )
            .and_then(|mut s| {
                s.query_row([conversation, id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()
            })
            .map_err(broken)
    }

    /// Whether an entry of any conversation has this id.
    pub fn has_entry(&self, id: &str) -> Res<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM entries WHERE id = ?1")
            .and_then(|mut s| s.exists([id]))
            .map_err(broken)
    }

    pub fn erase(&self, conversation: &str, seq: u64) -> Res<()> {
        self.run(
            "UPDATE entries SET payload = NULL, signature = NULL WHERE conversation = ?1 AND seq = ?2",
            params![conversation, seq],
        )
        .map(drop)
    }

    /// What was erased leaves the write-ahead log as well.
    pub fn scrub(&self) -> Res<()> {
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(broken)
    }

    pub fn entries(&self, conversation: &str, after: u64, limit: u32) -> Res<Vec<Stored>> {
        Ok(rows!(
            self.db,
            "SELECT seq, at, payload, signature, id FROM entries
             WHERE conversation = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
            params![conversation, after, limit],
            |r| {
                let payload: Option<String> = r.get(2)?;
                let signature: Option<String> = r.get(3)?;
                let id = if payload.is_none() { r.get(4)? } else { None };
                Ok(Stored {
                    id,
                    conversation: conversation.to_owned(),
                    seq: r.get(0)?,
                    at: r.get(1)?,
                    signed: payload
                        .zip(signature)
                        .map(|(payload, signature)| Signed { payload, signature }),
                })
            }
        ))
    }

    /* keys */

    /// The mark of each epoch's key.
    pub fn epochs(&self, conversation: &str) -> Res<BTreeMap<u32, String>> {
        Ok(rows!(
            self.db,
            "SELECT DISTINCT epoch, mark FROM key_batches WHERE conversation = ?1",
            [conversation],
            |r| Ok((r.get(0)?, r.get(1)?))
        )
        .into_iter()
        .collect())
    }

    pub fn add_batch(&self, batch: &KeyBatch, signed: &Signed) -> Res<()> {
        self.run(
            "INSERT INTO key_batches (conversation, epoch, mark, payload, signature)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                batch.conversation,
                batch.epoch,
                batch.mark,
                signed.payload,
                signed.signature
            ],
        )?;
        Ok(())
    }

    pub fn batches(&self, after: u64) -> Res<Vec<(String, StoredKeys)>> {
        Ok(rows!(
            self.db,
            "SELECT conversation, n, payload, signature FROM key_batches WHERE n > ?1 ORDER BY n",
            [after],
            |r| Ok((
                r.get(0)?,
                StoredKeys {
                    n: r.get(1)?,
                    signed: signed(r, 2)?,
                }
            ))
        ))
    }

    /* what each person keeps for themselves */

    pub fn reads(&self, person: &str) -> Res<BTreeMap<String, u64>> {
        Ok(rows!(
            self.db,
            "SELECT conversation, seq FROM reads WHERE person = ?1 AND thread = ''",
            [person],
            |r| Ok((r.get(0)?, r.get(1)?))
        )
        .into_iter()
        .collect())
    }

    /// How far a person read the threads they opened, the newest of them.
    pub fn threads_read(&self, person: &str) -> Res<Vec<ThreadRead>> {
        Ok(rows!(
            self.db,
            "SELECT conversation, thread, seq FROM reads WHERE person = ?1 AND thread <> '' ORDER BY seq DESC LIMIT 5000",
            [person],
            |r| {
                Ok(ThreadRead {
                    conversation: r.get(0)?,
                    thread: r.get(1)?,
                    seq: r.get(2)?,
                })
            }
        ))
    }

    /// Moves the mark of a conversation, or of one of its threads; true when it changed. It goes back only when asked
    /// to.
    pub fn mark_read(&self, person: &str, mark: &ReadMark) -> Res<bool> {
        let thread = mark.thread.as_deref().unwrap_or_default();
        self.run(
            "INSERT INTO reads (person, conversation, thread, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (person, conversation, thread)
             DO UPDATE SET seq = ?4 WHERE seq < ?4 OR (?5 AND seq <> ?4)",
            params![person, mark.conversation, thread, mark.seq, mark.back],
        )
        .map(|n| n > 0)
    }

    pub fn mutes(&self, person: &str) -> Res<Vec<String>> {
        Ok(rows!(
            self.db,
            "SELECT conversation FROM mutes WHERE person = ?1",
            [person],
            |r| r.get(0)
        ))
    }

    pub fn set_mute(&self, person: &str, conversation: &str, muted: bool) -> Res<bool> {
        let sql = if muted {
            "INSERT OR IGNORE INTO mutes (person, conversation) VALUES (?1, ?2)"
        } else {
            "DELETE FROM mutes WHERE person = ?1 AND conversation = ?2"
        };
        self.run(sql, [person, conversation]).map(|n| n > 0)
    }

    /* files */

    fn chunk(&self, id: &str, index: u32) -> PathBuf {
        self.files.join(id).join(index.to_string())
    }

    /// `(conversation, person, total)`.
    pub fn file(&self, id: &str) -> Res<Option<(String, String, u32)>> {
        self.db
            .query_row(
                "SELECT conversation, person, total FROM files WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(broken)
    }

    pub fn add_file(
        &self,
        id: &str,
        conversation: &str,
        person: &str,
        total: u32,
        at: i64,
    ) -> Res<()> {
        self.run(
            "INSERT INTO files (id, conversation, person, total, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, conversation, person, total, at],
        )
        .map(drop)
    }

    pub fn write_chunk(&self, id: &str, index: u32, data: &[u8]) -> Res<()> {
        let path = self.chunk(id, index);
        std::fs::create_dir_all(path.parent().expect("a folder")).map_err(broken)?;
        // Whole or not there: a chunk cut short by a stop is written again.
        let part = path.with_extension("part");
        std::fs::write(&part, data).map_err(broken)?;
        std::fs::rename(part, path).map_err(broken)
    }

    pub fn read_chunk(&self, id: &str, index: u32) -> Res<Option<Vec<u8>>> {
        match std::fs::read(self.chunk(id, index)) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(broken(e)),
        }
    }

    /// Whether an entry that can be read here has this id in it.
    pub fn names(&self, conversation: &str, id: &str) -> Res<bool> {
        self.db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM entries WHERE conversation = ?1 AND instr(payload, ?2))",
                [conversation, id],
                |r| r.get(0),
            )
            .map_err(broken)
    }

    pub fn drop_file(&self, id: &str) -> Res<()> {
        self.run("DELETE FROM files WHERE id = ?1", [id])?;
        match std::fs::remove_dir_all(self.files.join(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(broken(e)),
            _ => Ok(()),
        }
    }

    /// `(messages, files)` kept.
    /// Who has an emoji of the team, and its picture.
    pub fn emoji(&self, name: &str) -> Res<Option<(String, String)>> {
        self.db
            .query_row(
                "SELECT person, file FROM emoji WHERE name = ?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(broken)
    }

    pub fn emoji_count(&self) -> Res<usize> {
        self.db
            .query_row("SELECT count(*) FROM emoji", [], |r| r.get(0))
            .map_err(broken)
    }

    /// Without a file nobody has it any more.
    pub fn set_emoji(&self, name: &str, person: &str, file: Option<&str>) -> Res<()> {
        match file {
            Some(file) => self.run(
                "INSERT INTO emoji (name, person, file) VALUES (?1, ?2, ?3)
                 ON CONFLICT (name) DO UPDATE SET person = ?2, file = ?3",
                [name, person, file],
            ),
            None => self.run("DELETE FROM emoji WHERE name = ?1", [name]),
        }
        .map(drop)
    }

    pub fn counts(&self) -> Res<(u64, u64)> {
        self.db
            .query_row(
                "SELECT (SELECT count(*) FROM entries WHERE NOT is_op AND payload IS NOT NULL),
                        (SELECT count(*) FROM files)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(broken)
    }
}

fn signed(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Signed> {
    Ok(Signed {
        payload: row.get(at)?,
        signature: row.get(at + 1)?,
    })
}
