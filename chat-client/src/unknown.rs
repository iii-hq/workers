//! What a newer version of the chat wrote and this one can not read.
//!
//! Its author was checked when it came. It is kept as it was signed, shows
//! nothing, and is read in its place, without a notice, once this worker
//! knows other kinds than the one that kept it. So is what somebody did with
//! a new key that this person did not accept yet, and that nothing would show
//! to be in doubt: a reaction, a pin, a bookmark, an emoji.

use iii_chat_protocol::api::Stored;
use iii_chat_protocol::entry::{Body, Content, Entry};
use iii_chat_protocol::{Res, hash};
use rusqlite::params;

use crate::core::{Core, DOUBT_REMOVED};
use crate::entries::{Checked, Round, Touched};
use crate::store::{Store, Voucher, json, to_json};

/// What the worker that last read what is here could read.
const READ_BY: &str = "read_by";

/// What this one can. Not the version alone: a release is built before its number is in `Cargo.toml`, so two that
/// follow each other may say the same one.
fn reader() -> Res<String> {
    let shapes = to_json(&schemars::schema_for!(Body))?;
    let version = env!("CARGO_PKG_VERSION");
    Ok(format!("{version} {}", hash(&[shapes.as_bytes()])))
}

struct Kept {
    stored: Stored,
    /// What was in it, when it was encrypted: its key may be gone by then.
    plain: Option<String>,
    at: i64,
}

impl Kept {
    /// Whether this version knows what it is.
    fn content(&self, entry: &Entry) -> Res<Option<Content>> {
        let content = match (&self.plain, &entry.body) {
            (Some(plain), _) => Content::read(plain)?,
            (None, Body::Open { content }) => content.clone(),
            _ => return Ok(None),
        };
        Ok(Some(content).filter(|content| *content != Content::Unknown))
    }
}

impl Store {
    pub(crate) fn keep_unknown(
        &self,
        stored: &Stored,
        entry: &Entry,
        plain: Option<&str>,
        at: i64,
    ) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO unknown (conversation, seq, id, person, stored, plain, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                stored.conversation,
                stored.seq,
                entry.id,
                entry.person,
                to_json(stored)?,
                plain,
                at
            ],
        )
        .map(drop)
    }

    pub fn is_unknown(&self, id: &str) -> Res<bool> {
        let found = self.row("SELECT 1 FROM unknown WHERE id = ?1", [id], |_| Ok(()))?;
        Ok(found.is_some())
    }

    /// Its author took it back.
    pub(crate) fn drop_unknown(&self, id: &str, person: &str) -> Res<bool> {
        self.run(
            "DELETE FROM unknown WHERE id = ?1 AND person = ?2",
            [id, person],
        )
        .map(|n| n > 0)
    }

    /// Of everybody, or of one `person`.
    fn unknown(&self, person: Option<&str>) -> Res<Vec<Kept>> {
        self.rows(
            "SELECT stored, plain, at FROM unknown WHERE ?1 IS NULL OR person = ?1 ORDER BY conversation, seq",
            [person],
            |r| {
                Ok(Kept {
                    stored: json(r, 0)?,
                    plain: r.get(1)?,
                    at: r.get(2)?,
                })
            },
        )
    }
}

impl Core {
    /// Reads what is kept here once more when this worker can read other things than the one that kept it. Nobody is
    /// told: it is old.
    pub(crate) fn read_unknown(&self) -> Res<()> {
        let reader = reader()?;
        if self.store.get(READ_BY)?.as_ref() == Some(&reader) {
            return Ok(());
        }
        self.store.atomic(|| {
            // Who is in these may be others than it says here.
            self.store.read_newer_again()?;
            self.read_all_kept(None)?;
            self.store.set(READ_BY, &reader)
        })
    }

    /// Reads what somebody did with a key that is accepted now.
    pub(crate) fn read_accepted(&self, person: &str) -> Res<Vec<Touched>> {
        self.store.atomic(|| self.read_all_kept(Some(person)))
    }

    fn read_all_kept(&self, person: Option<&str>) -> Res<Vec<Touched>> {
        let mut all = Vec::new();
        for kept in self.store.unknown(person)? {
            match self.read_kept(&kept) {
                Ok(touched) => all.push(Touched {
                    conversation: kept.stored.conversation,
                    news: false,
                    ..touched
                }),
                Err(error) if error.code == "STORAGE" => return Err(error),
                Err(error) => tracing::warn!(%error, "an entry that was kept was left out"),
            }
        }
        Ok(all)
    }

    fn read_kept(&self, kept: &Kept) -> Res<Touched> {
        let nothing = Touched::default();
        let stored = &kept.stored;
        let Some(signed) = &stored.signed else {
            return Ok(nothing);
        };
        let entry: Entry = signed.read()?;
        let Some(mut talk) = self.store.talk(&stored.conversation)? else {
            return Ok(nothing);
        };
        let doubt = self.doubt_of(&entry, kept.at);
        if let Body::Op { change, .. } = &entry.body {
            if *change == iii_chat_protocol::conversation::Op::Unknown {
                return Ok(nothing);
            }
            self.store.drop_unknown(&entry.id, &entry.person)?;
            // Only those of open channels are here, where nobody gives a key and nobody is vouched for.
            let voucher = Voucher {
                person: entry.person.clone(),
                genesis: String::new(),
                removed: doubt == Some(DOUBT_REMOVED),
            };
            let touched = self.read_change(stored, &entry, change, &mut talk, &voucher, doubt)?;
            self.store.save_talk(&talk)?;
            return Ok(touched);
        }
        let Some(content) = kept.content(&entry)? else {
            return Ok(nothing);
        };
        let Some(conversation) = &talk.conversation else {
            return Ok(nothing);
        };
        self.store.drop_unknown(&entry.id, &entry.person)?;
        let checked = Checked {
            stored,
            entry: &entry,
            conversation,
            doubt,
            at: kept.at,
            round: Round::First,
        };
        self.read_content(&checked, content, kept.plain.as_deref())
    }
}
