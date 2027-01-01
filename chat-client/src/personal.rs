//! What a person keeps for themselves, on all of their machines: what is
//! starred, saved, begun and not sent.
//!
//! One value under each key. It travels as an entry of the conversation the
//! person has with themselves, so the server sees neither key nor value, and
//! a new machine finds it there. The last entry by number counts; what this
//! machine changed and has not sent yet goes before it here. It is no
//! message: nothing shows it, counts it or finds it.

use std::collections::BTreeMap;

use iii_chat_protocol::Res;
use iii_chat_protocol::conversation::direct_id;
use iii_chat_protocol::entry::Content;
use rusqlite::params;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::now_ms;
use crate::session::{Note, Session, new_id, passing};
use crate::store::{Item, Outgoing, Store, json, maybe, to_json};

/// Changes of one key within this time go out as one.
const JOIN_MS: i64 = 1_000;
/// What the server refused is offered again after this.
const REFUSED_MS: i64 = 10 * 60 * 1000;
/// Entries that a later one took the place of are deleted this many at a time, or when the first is this old.
const SUPERSEDED: usize = 20;
const SUPERSEDED_MS: i64 = 10 * 60 * 1000;

/* the keys, and what is under them */

/// `true`: the conversation stands on top of the list.
pub const STAR: &str = "star:";
/// A [`Section`], under an id of its own.
pub const SECTION: &str = "section:";
/// A [`Level`]. Without one, that of [`Prefs`] counts.
pub const LEVEL: &str = "level:";
/// A [`Saved`], by the message.
pub const SAVED: &str = "saved:";
/// A [`Reminder`], under an id of its own.
pub const REMIND: &str = "remind:";
/// A [`Later`], under the id its message will have.
pub const LATER: &str = "later:";
/// A [`Draft`], by the conversation, or with `:<thread>` after it by one of its threads.
pub const DRAFT: &str = "draft:";
/// Up to when the person saw what happened around them, in milliseconds.
pub const ACTIVITY_SEEN: &str = "activity_seen";
/// The [`Prefs`].
pub const PREFS: &str = "prefs";

/// Of which new messages of a conversation the person is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    All,
    Mentions,
    Nothing,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Section {
    pub name: String,
    /// The lowest stands first.
    pub order: i64,
    pub conversations: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Saved {
    pub conversation: String,
    /// When it was saved.
    pub at: i64,
    pub done: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Reminder {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When it is due.
    pub at: i64,
    pub done: bool,
}

/// A message that goes out by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Later {
    pub conversation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub text: String,
    pub mentions: Vec<String>,
    /// It names whoever is active then.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub here: bool,
    /// An agent wrote it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
    /// When it goes.
    pub at: i64,
    /// Why it did not go. It waits for the person since then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What was begun and not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Draft {
    pub text: String,
    /// When it was written.
    pub at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Quiet {
    /// 1 is Monday, 7 is Sunday.
    pub days: Vec<u8>,
    /// `22:00`; `to` can be on the next day.
    pub from: String,
    pub to: String,
    /// Such as `America/Sao_Paulo`.
    pub zone: String,
    /// Not now: the days and hours are kept for when they are wanted again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

/// What a value does not say is as if the person never set it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Prefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<Level>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Quiet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previews: Option<bool>,
    /// The person is shown as away whatever they do.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub away: bool,
    /// What a newer version keeps among them: a change of the others leaves it there.
    #[serde(flatten)]
    #[schemars(skip)]
    pub more: serde_json::Map<String, Value>,
}

/// A value of this shape, or none when another version wrote something else there.
fn shaped<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(
            |error| tracing::warn!(%error, "something of the person's own is not readable"),
        )
        .ok()
}

/// A change that has not gone out.
struct Unsent {
    key: String,
    value: Option<Value>,
    /// The id of the entry that will hold it.
    out: String,
    due: i64,
}

/// What counts here: this machine's own change before that of the last entry.
const COUNTS: &str = "CASE WHEN out IS NULL THEN value ELSE mine END";

impl Store {
    pub fn personal(&self, key: &str) -> Res<Option<Value>> {
        let sql = format!("SELECT {COUNTS} FROM personal WHERE key = ?1");
        Ok(self.row(&sql, [key], |r| maybe(r, 0))?.flatten())
    }

    pub fn personal_as<T: DeserializeOwned>(&self, key: &str) -> Res<Option<T>> {
        Ok(self.personal(key)?.and_then(shaped))
    }

    /// Every key that begins with `prefix`, whole, with its value.
    pub fn personals(&self, prefix: &str) -> Res<BTreeMap<String, Value>> {
        // The keys from the prefix up to the last that begins with it.
        let sql = format!(
            "SELECT key, {COUNTS} AS now FROM personal WHERE key >= ?1 AND key < ?1 || char(0x10ffff) AND now IS NOT NULL"
        );
        let found = self.rows(&sql, [prefix], |r| Ok((r.get(0)?, json(r, 1)?)))?;
        Ok(found.into_iter().collect())
    }

    /// The same by what comes after the prefix, in the shape it has.
    pub fn personals_as<T: DeserializeOwned>(&self, prefix: &str) -> Res<BTreeMap<String, T>> {
        let all = self.personals(prefix)?.into_iter();
        Ok(all
            .filter_map(|(key, value)| Some((key[prefix.len()..].to_owned(), shaped(value)?)))
            .collect())
    }

    /// Notes a change made here, to go out at `due`. False when it was so already.
    fn set_personal(&self, key: &str, value: Option<&Value>, due: i64) -> Res<bool> {
        if self.personal(key)?.as_ref() == value {
            return Ok(false);
        }
        self.run(
            "INSERT INTO personal (key, mine, out, due) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (key) DO UPDATE SET mine = ?2, out = ?3, due = ?4",
            params![key, value.map(to_json).transpose()?, new_id(), due],
        )?;
        Ok(true)
    }

    /// What goes out by now, the oldest change first.
    fn unsent(&self, now: i64) -> Res<Vec<Unsent>> {
        self.rows(
            "SELECT key, mine, out, due FROM personal WHERE out IS NOT NULL AND due <= ?1 ORDER BY due LIMIT 50",
            [now],
            |r| {
                Ok(Unsent {
                    key: r.get(0)?,
                    value: maybe(r, 1)?,
                    out: r.get(2)?,
                    due: r.get(3)?,
                })
            },
        )
    }

    /// An entry of the person came. `own`: this machine wrote it. True when what counts here is another now.
    pub(crate) fn personal_came(
        &self,
        key: &str,
        value: Option<&Value>,
        seq: u64,
        entry: &str,
        own: bool,
    ) -> Res<bool> {
        let before = self.personal(key)?;
        let last: Option<(u64, Option<String>)> = self.row(
            "SELECT seq, entry FROM personal WHERE key = ?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (last, superseded) = last.unwrap_or_default();
        if seq > last {
            self.run(
                "INSERT INTO personal (key, value, seq, entry) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (key) DO UPDATE SET value = ?2, seq = ?3, entry = ?4",
                params![key, value.map(to_json).transpose()?, seq, entry],
            )?;
            // The machine that wrote the new one takes the old one away, so that not every one of them does.
            if let Some(old) = superseded.filter(|_| own) {
                self.run(
                    "INSERT OR IGNORE INTO superseded (id, at) VALUES (?1, ?2)",
                    params![old, now_ms()],
                )?;
            }
        }
        self.run(
            "UPDATE personal SET mine = NULL, out = NULL, due = NULL WHERE key = ?1 AND out = ?2",
            [key, entry],
        )?;
        Ok(self.personal(key)? != before)
    }

    /// The entries to delete now, when there are enough of them or the first has waited long enough.
    fn superseded(&self, now: i64) -> Res<Vec<String>> {
        let old: Vec<(String, i64)> = self.rows(
            "SELECT id, at FROM superseded ORDER BY at LIMIT 100",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let enough = old.len() >= SUPERSEDED
            || old
                .first()
                .is_some_and(|(_, at)| *at <= now - SUPERSEDED_MS);
        let ids = old.into_iter().map(|(id, _)| id);
        Ok(if enough { ids.collect() } else { Vec::new() })
    }
}

/// The person's own things, for whoever offers something with them.
pub struct Personal<'a>(&'a Session);

impl Session {
    pub fn personal(&self) -> Personal<'_> {
        Personal(self)
    }
}

impl Personal<'_> {
    pub fn get(&self, key: &str) -> Res<Option<Value>> {
        self.0.core().store.personal(key)
    }

    pub fn list(&self, prefix: &str) -> Res<BTreeMap<String, Value>> {
        self.0.core().store.personals(prefix)
    }

    /// Keeps `value` under `key`, or nothing any more. It is so here at once, with or without the server, and on the
    /// person's other machines a moment later.
    pub fn set(&self, key: &str, value: Option<Value>) -> Res<()> {
        self.0.need_ready()?;
        let content = Content::Personal {
            key: key.to_owned(),
            value,
        };
        content.check()?;
        let Content::Personal { value, .. } = &content else {
            unreachable!("it was made above");
        };
        let due = now_ms() + JOIN_MS;
        let changed = self.0.core().store.set_personal(key, value.as_ref(), due)?;
        if changed {
            self.0.note(Note::Personal {
                keys: vec![key.to_owned()],
            });
        }
        Ok(())
    }

    /// The same with a value of one of the shapes above.
    pub fn put(&self, key: &str, value: &impl Serialize) -> Res<()> {
        let value = serde_json::to_value(value).map_err(crate::store::broken)?;
        self.set(key, Some(value))
    }

    /// Sends what was changed and is due by `now`. Called now and then while the server is there.
    pub async fn send(&self, now: i64) -> Res<()> {
        let session = self.0;
        let due = {
            let core = session.core();
            !core.store.unsent(now)?.is_empty() || !core.store.superseded(now)?.is_empty()
        };
        if !due {
            return Ok(());
        }
        // Made in silence when the person never wrote to themselves: it is not in their list until they do.
        session.open_direct(&[]).await?;
        let _line = session.line.lock().await;
        self.flush(now).await
    }

    /// The same for who has the line.
    pub(crate) async fn flush(&self, now: i64) -> Res<()> {
        let session = self.0;
        let me = session.core().me.clone();
        let conversation = direct_id([me.as_str()]);
        if session.conversation(&conversation).is_err() {
            return Ok(());
        }
        let unsent = session.core().store.unsent(now)?;
        for change in unsent {
            let content = Content::Personal {
                key: change.key.clone(),
                value: change.value,
            };
            let out = Outgoing {
                id: change.out.clone(),
                conversation: conversation.clone(),
                item: Item::Content { content },
                at: change.due,
                error: None,
            };
            match session.post(&out).await {
                Err(error) if passing(&error) => return Err(error),
                Err(error) => {
                    tracing::warn!(%error, "something of the person's own was refused");
                    session.core().store.run(
                        "UPDATE personal SET due = ?3 WHERE key = ?1 AND out = ?2",
                        params![change.key, change.out, now + REFUSED_MS],
                    )?;
                }
                Ok(()) => {}
            }
        }
        self.tidy(&conversation, now).await
    }

    /// Deletes the entries that later ones took the place of.
    async fn tidy(&self, conversation: &str, now: i64) -> Res<()> {
        let session = self.0;
        let mut old = session.core().store.superseded(now)?;
        let Some(target) = old.pop() else {
            return Ok(());
        };
        let out = Outgoing {
            id: new_id(),
            conversation: conversation.to_owned(),
            item: Item::Delete {
                target: target.clone(),
                edits: old.clone(),
                files: Vec::new(),
            },
            at: now,
            error: None,
        };
        match session.post(&out).await {
            Err(error) if passing(&error) => return Err(error),
            Err(error) => tracing::warn!(%error, "what is out of date was not deleted"),
            Ok(()) => {}
        }
        let core = session.core();
        for id in old.iter().chain([&target]) {
            core.store
                .run("DELETE FROM superseded WHERE id = ?1", [id])?;
        }
        Ok(())
    }
}
