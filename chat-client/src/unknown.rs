//! What a newer version of the chat wrote and this one can not read.
//!
//! Its author was checked when it came. It is kept as it was signed, shows
//! nothing, and is read in its place, without a notice, once this worker is
//! of another version.

use iii_chat_protocol::Res;
use iii_chat_protocol::api::Stored;
use iii_chat_protocol::entry::{Body, Content, Entry};
use rusqlite::params;

use crate::core::{Core, DOUBT_REMOVED};
use crate::entries::{Checked, Round};
use crate::store::{Store, Voucher, json, to_json};

/// The entry with the version of this worker that read what is here.
const READ_BY: &str = "read_by";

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

    fn unknown(&self) -> Res<Vec<Kept>> {
        self.rows(
            "SELECT stored, plain, at FROM unknown ORDER BY conversation, seq",
            [],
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
    /// Reads what is kept here once more when this worker is of another version than the one that kept it. Nobody is
    /// told: it is old.
    pub(crate) fn read_unknown(&self) -> Res<()> {
        let version = env!("CARGO_PKG_VERSION");
        if self.store.get(READ_BY)?.as_deref() == Some(version) {
            return Ok(());
        }
        self.store.atomic(|| {
            // Who is in these may be others than it says here.
            self.store.read_newer_again()?;
            for kept in self.store.unknown()? {
                if let Err(error) = self.read_kept(&kept) {
                    if error.code == "STORAGE" {
                        return Err(error);
                    }
                    tracing::warn!(%error, "an entry of a newer version was left out");
                }
            }
            self.store.set(READ_BY, version)
        })
    }

    fn read_kept(&self, kept: &Kept) -> Res<()> {
        let stored = &kept.stored;
        let Some(signed) = &stored.signed else {
            return Ok(());
        };
        let entry: Entry = signed.read()?;
        let Some(mut talk) = self.store.talk(&stored.conversation)? else {
            return Ok(());
        };
        let doubt = self.doubt_of(&entry, kept.at);
        if let Body::Op { change, .. } = &entry.body {
            if *change == iii_chat_protocol::conversation::Op::Unknown {
                return Ok(());
            }
            self.store.drop_unknown(&entry.id, &entry.person)?;
            // Only those of open channels are here, where nobody gives a key and nobody is vouched for.
            let voucher = Voucher {
                person: entry.person.clone(),
                genesis: String::new(),
                removed: doubt == Some(DOUBT_REMOVED),
            };
            self.read_change(stored, &entry, change, &mut talk, &voucher, doubt)?;
            return self.store.save_talk(&talk);
        }
        let Some(content) = kept.content(&entry)? else {
            return Ok(());
        };
        let Some(conversation) = &talk.conversation else {
            return Ok(());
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
            .map(drop)
    }
}
