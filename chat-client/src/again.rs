//! Reads a conversation once more from its start, for what an older version
//! left out: that of 0.1 forgot what it did not know. It may have run here
//! before this one, or for a while after it.
//!
//! It goes on beside the chat, a page at a time, and from where it was when
//! the worker stopped. It follows who is in the conversation from the start
//! and checks each entry as if it had just come, but only adds what is not
//! here: what the person read, wrote or pinned stays, and nobody is told.

use iii_chat_protocol::Res;
use iii_chat_protocol::api::{ENTRIES, EntriesAnswer, EntriesGet, Stored};
use iii_chat_protocol::conversation::Conversation;
use rusqlite::params;

use crate::core::Core;
use crate::entries::{Round, Touched};
use crate::session::{Session, Stage};
use crate::store::{Message, More, Store, Talk, Trust, maybe, to_json};

/// A conversation that is being read again, and how far.
pub struct Again {
    /// As it was after the last entry that was read again.
    talk: Talk,
    /// The last change known here was among those read again, so what they lead to is no older than what is here.
    met: bool,
}

impl Store {
    /// The next conversation to read again. One that can not be read now stays for later.
    fn again(&self) -> Res<Option<Again>> {
        self.row(
            "SELECT a.conversation, a.after, a.state, a.trust, a.met FROM again a
             JOIN conversations c ON c.id = a.conversation WHERE NOT c.gone ORDER BY a.conversation LIMIT 1",
            [],
            |r| {
                Ok(Again {
                    talk: Talk {
                        id: r.get(0)?,
                        cursor: r.get(1)?,
                        conversation: maybe(r, 2)?,
                        trust: maybe(r, 3)?.unwrap_or_default(),
                        ..Talk::default()
                    },
                    met: r.get(4)?,
                })
            },
        )
    }

    fn save_again(&self, again: &Again) -> Res<()> {
        let talk = &again.talk;
        let state = talk.conversation.as_ref().map(to_json).transpose()?;
        self.run(
            "UPDATE again SET after = ?2, state = ?3, trust = ?4, met = ?5 WHERE conversation = ?1",
            params![
                talk.id,
                talk.cursor,
                state,
                to_json(&talk.trust)?,
                again.met
            ],
        )
        .map(drop)
    }

    fn end_again(&self, conversation: &str) -> Res<()> {
        self.note_taken_here(conversation)?;
        self.run("DELETE FROM again WHERE conversation = ?1", [conversation])?;
        self.run(
            "DELETE FROM again_taken WHERE conversation = ?1",
            [conversation],
        )
        .map(drop)
    }

    pub fn is_read_again(&self, conversation: &str) -> Res<bool> {
        let found = self.row(
            "SELECT 1 FROM again WHERE conversation = ?1",
            [conversation],
            |_| Ok(()),
        )?;
        Ok(found.is_some())
    }

    /// Begins again with the conversations whose changes the version before this one could not follow.
    pub(crate) fn read_newer_again(&self) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO again (conversation) SELECT id FROM conversations
             WHERE cursor > 0 AND (state IS NULL OR json_extract(state, '$.newer'))",
            [],
        )
        .map(drop)
    }

    /// Notes that this version read a conversation as far as it was read. One of 0.1 goes on without this note.
    pub(crate) fn note_taken_here(&self, conversation: &str) -> Res<()> {
        self.run(
            "INSERT OR REPLACE INTO taken_here (conversation, seq) SELECT id, cursor FROM conversations WHERE id = ?1",
            [conversation],
        )
        .map(drop)
    }

    /// Begins again with the conversations that an older version read on in, after this one did.
    pub(crate) fn read_what_others_took(&self) -> Res<()> {
        self.run(
            "INSERT OR IGNORE INTO again (conversation)
             SELECT c.id FROM conversations c LEFT JOIN taken_here t ON t.conversation = c.id
             WHERE c.cursor > coalesce(t.seq, 0)",
            [],
        )
        .map(drop)
    }

    /// As [`Store::take`], for this round.
    pub(crate) fn take_again(&self, conversation: &str, id: &str) -> Res<bool> {
        self.run(
            "INSERT OR IGNORE INTO again_taken (conversation, id) VALUES (?1, ?2)",
            [conversation, id],
        )
        .map(|n| n > 0)
    }

    pub(crate) fn note_added_again(&self, conversation: &str, id: &str) -> Res<()> {
        self.run(
            "UPDATE again_taken SET added = 1 WHERE conversation = ?1 AND id = ?2",
            [conversation, id],
        )
        .map(drop)
    }

    pub(crate) fn was_added_again(&self, conversation: &str, id: &str) -> Res<bool> {
        let found = self.row(
            "SELECT added FROM again_taken WHERE conversation = ?1 AND id = ?2",
            [conversation, id],
            |r| r.get(0),
        )?;
        Ok(found.unwrap_or(false))
    }

    /// Gives a message that is here what an older version did not read of it. False when there was nothing.
    pub(crate) fn add_what_is_new(&self, message: &Message) -> Res<bool> {
        let mut changed = false;
        if message.also || message.more != More::default() {
            let done = self.run(
                "UPDATE messages SET also = ?2, more = ?3
                 WHERE id = ?1 AND seq = ?4 AND NOT deleted AND (also <> ?2 OR more <> ?3)",
                params![
                    message.id,
                    message.also,
                    to_json(&message.more)?,
                    message.seq
                ],
            )?;
            changed |= done > 0;
        }
        if !message.previews.is_empty() {
            changed |= self.set_previews(&message.id, &message.previews, message.seq)?;
        }
        Ok(changed)
    }
}

/// The last change of a private conversation, which names the one before it.
fn last(conversation: Option<&Conversation>) -> Option<&str> {
    let private = conversation.filter(|c| c.kind.sealed());
    private.map(|c| c.last.as_str())
}

impl Core {
    /// Reads the next entries of `again`. True when it is through.
    fn read_page_again(&self, again: &mut Again, page: &[Stored]) -> Res<(Vec<Touched>, bool)> {
        let id = again.talk.id.clone();
        let now = self.store.talk(&id)?.unwrap_or_default();
        let known = last(now.conversation.as_ref()).map(str::to_owned);
        let mut all = Vec::new();
        for stored in page {
            // What comes from here on is read by this version anyway.
            let next = stored.seq == again.talk.cursor + 1 && stored.seq <= now.cursor;
            if !next || stored.conversation != id {
                break;
            }
            all.extend(self.read_next(stored, &mut again.talk, true, Round::Again)?);
            again.met |=
                known.is_some() && last(again.talk.conversation.as_ref()) == known.as_deref();
        }
        let done = page.is_empty() || again.talk.cursor >= now.cursor;
        if !done {
            self.store.save_again(again)?;
            return Ok((all, false));
        }
        if self.is_better(again, &now) {
            self.store.save_talk(&Talk {
                conversation: again.talk.conversation.clone(),
                trust: Trust {
                    latest: now.trust.latest.max(again.talk.trust.latest),
                    ..again.talk.trust.clone()
                },
                ..now
            })?;
            all.push(Touched {
                conversation: id.clone(),
                lists: true,
                ..Touched::default()
            });
        }
        self.store.end_again(&id)?;
        // What waited for a message that was not here.
        all.extend(self.retry_waiting()?);
        Ok((all, true))
    }

    /// Whether who is in the conversation is better known from reading it again: nothing was known, or changes came
    /// after the last one that was. Never when that one was not among them: a server could leave out that somebody was
    /// taken out.
    fn is_better(&self, again: &Again, now: &Talk) -> bool {
        match (&now.conversation, &again.talk.conversation) {
            (None, Some(_)) => true,
            (Some(known), Some(read)) => {
                again.met && known.kind.sealed() && (known.newer || known.last != read.last)
            }
            _ => false,
        }
    }
}

impl Session {
    /// Reads a page of what is to be read again. False when nothing is left, or nothing can be done about it now.
    pub async fn read_again(&self) -> Res<bool> {
        if self.stage() != Stage::Ready {
            return Ok(false);
        }
        let next = {
            let core = self.core();
            // Without the state no key is known.
            if core.version.is_none() {
                return Ok(false);
            }
            core.store.again()?
        };
        let Some(mut again) = next else {
            return Ok(false);
        };
        let get = EntriesGet {
            conversation: again.talk.id.clone(),
            after: again.talk.cursor,
            limit: None,
        };
        let page: EntriesAnswer = self.ask(ENTRIES, get).await?;
        let core = self.core();
        // This machine may have been taken out meanwhile, with all it had.
        if !core.store.is_read_again(&again.talk.id)? {
            return Ok(true);
        }
        let read = || core.read_page_again(&mut again, &page.entries);
        let (touched, _) = core.store.atomic(read)?;
        drop(core);
        self.tell_touched(touched);
        Ok(true)
    }

    /// The same until it is through or the server does not answer.
    pub async fn read_all_again(&self) -> Res<()> {
        while self.read_again().await? {}
        Ok(())
    }
}
