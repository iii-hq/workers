//! How what comes from a conversation is read: who signed it, whether they
//! may, what it says, and where it is kept.

use std::collections::{BTreeMap, BTreeSet};

use iii_chat_protocol::api::Stored;
use iii_chat_protocol::conversation::Conversation;
use iii_chat_protocol::entry::{Body, Content, Entry, Text};
use iii_chat_protocol::{ChatError, Res, check_id};

use crate::core::{Core, DOUBT_REMOVED, DOUBT_UNKNOWN};
use crate::store::{Message, Talk, Trust, Voucher};

/// What came of an entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// It is in; these messages changed.
    In(Vec<String>),
    /// It was there already.
    Before,
    /// Others come first.
    Gap,
    /// Signed by a machine this one has not heard of.
    Stranger,
}

impl Core {
    /// Takes the next entry of a conversation in. `sure`: the server's state is current, so a machine that is not
    /// known now will not be known in a moment.
    pub fn take_entry(&self, stored: &Stored, sure: bool) -> Res<Taken> {
        self.store.add_talk(&stored.conversation)?;
        let talk = self.store.talk(&stored.conversation)?.unwrap_or_default();
        if stored.seq <= talk.cursor {
            return Ok(Taken::Before);
        }
        if stored.seq != talk.cursor + 1 {
            return Ok(Taken::Gap);
        }
        let mut talk = Talk {
            id: stored.conversation.clone(),
            ..talk
        };
        let touched = match self.read_entry(stored, &mut talk, sure) {
            Ok(Some(touched)) => touched,
            Ok(None) => return Ok(Taken::Stranger),
            Err(error) if error.code == "STORAGE" => return Err(error),
            Err(error) => {
                tracing::warn!(conversation = stored.conversation, seq = stored.seq, %error, "an entry was left out");
                Vec::new()
            }
        };
        talk.cursor = stored.seq;
        talk.trust.latest = talk.trust.latest.max(stored.at);
        self.store.save_talk(&talk)?;
        Ok(Taken::In(touched))
    }

    fn read_entry(&self, stored: &Stored, talk: &mut Talk, sure: bool) -> Res<Option<Vec<String>>> {
        let Some(signed) = &stored.signed else {
            // Taken back by its author. The entry that did it comes later and says so.
            let Some(id) = &stored.id else {
                return Ok(Some(Vec::new()));
            };
            check_id(id)?;
            if !self.store.take(&stored.conversation, id)? {
                return Ok(Some(Vec::new()));
            }
            self.store.add_message(&Message {
                deleted: true,
                ..blank(stored, id, "")
            })?;
            return Ok(Some(vec![id.clone()]));
        };
        let claimed: Entry = signed.read()?;
        let person = self.people.get(&claimed.person);
        let Some((person, found)) = person.and_then(|p| Some((p, p.find(&claimed.machine)?)))
        else {
            if !sure {
                return Ok(None);
            }
            return Err(ChatError::untrusted(DOUBT_UNKNOWN));
        };
        let entry = Entry::check(signed, &found.1.machine.sign_key)?;
        if entry.conversation != stored.conversation {
            return Err(ChatError::untrusted(
                "this entry is of another conversation",
            ));
        }
        if !self.store.take(&entry.conversation, &entry.id)? {
            return Err(ChatError::untrusted("this entry came before"));
        }
        // Neither who writes nor the server can date it before what was there already.
        let at = stored.at.max(entry.at).max(talk.trust.latest);
        let doubt = person.doubt(found, at);

        if let Body::Op { change, .. } = &entry.body {
            let next = Conversation::follow(talk.conversation.as_ref(), &entry, signed)?;
            if next.kind.sealed() {
                let genesis = person.chains[found.0].genesis.clone();
                let voucher = Voucher {
                    person: entry.person.clone(),
                    genesis,
                    removed: doubt == Some(DOUBT_REMOVED),
                };
                let before = talk.conversation.as_ref().map(|c| &c.members);
                follow_people(&mut talk.trust, before, &next.members, &voucher, stored.seq);
            }
            self.store.add_message(&Message {
                change: Some(change.clone()),
                doubt: doubt.map(str::to_owned),
                ..blank(stored, &entry.id, &entry.person)
            })?;
            talk.conversation = Some(next);
            return Ok(Some(vec![entry.id]));
        }
        let conversation = talk
            .conversation
            .as_ref()
            .ok_or_else(|| ChatError::untrusted("a conversation begins with its creation"))?;
        if !conversation.members.contains(&entry.person) {
            return Err(ChatError::untrusted("written by somebody who is not in it"));
        }
        if !conversation.kind.sealed() && matches!(entry.body, Body::Sealed { .. })
            || conversation.kind.sealed() && matches!(entry.body, Body::Open { .. })
        {
            return Err(ChatError::untrusted("not the form this conversation takes"));
        }
        self.read_body(stored, &entry, doubt, at).map(Some)
    }

    /// The content of an entry that checked. What has no key yet, or changes a message that has none, waits.
    fn read_body(
        &self,
        stored: &Stored,
        entry: &Entry,
        doubt: Option<&str>,
        at: i64,
    ) -> Res<Vec<String>> {
        let wait = || {
            self.store.wait(stored, at)?;
            Ok(Vec::new())
        };
        let content = match &entry.body {
            Body::Open { content } => content.clone(),
            Body::Sealed { epoch, .. } => match self.key(&entry.conversation, *epoch) {
                Some(key) => entry.open(key)?,
                None => return wait(),
            },
            Body::Delete { target, .. } => {
                let Some(message) = self.store.message(target)? else {
                    return wait();
                };
                let own = message.person == entry.person || message.person.is_empty();
                if !own || message.conversation != entry.conversation {
                    return Err(ChatError::untrusted("only who wrote a message deletes it"));
                }
                self.store.delete(&message, &entry.person)?;
                return Ok(vec![target.clone()]);
            }
            Body::Op { .. } | Body::Unknown => return Ok(Vec::new()),
        };
        content.check()?;
        match content {
            Content::Text(Text {
                text,
                thread,
                files,
                mentions,
                agent,
                ..
            }) => {
                let root = thread.as_deref().map(|root| self.store.message(root));
                if let Some(root) = root.transpose()?.flatten()
                    && root.conversation != entry.conversation
                {
                    return Err(ChatError::untrusted(
                        "a reply is in the conversation of what it answers",
                    ));
                }
                self.store.add_message(&Message {
                    text,
                    files,
                    mentions,
                    agent,
                    doubt: doubt.map(str::to_owned),
                    thread: thread.clone(),
                    ..blank(stored, &entry.id, &entry.person)
                })?;
                Ok(std::iter::once(entry.id.clone()).chain(thread).collect())
            }
            Content::Edit {
                target,
                text,
                mentions,
                ..
            } => {
                let Some(message) = self.store.message(&target)? else {
                    return wait();
                };
                if message.person != entry.person || message.conversation != entry.conversation {
                    return Err(ChatError::untrusted("only who wrote a message edits it"));
                }
                if !message.deleted {
                    self.store
                        .edit(&message, &entry.id, &text, &mentions, stored.at)?;
                }
                Ok(vec![target])
            }
            Content::React { target, emoji, on } => {
                let Some(message) = self.store.message(&target)? else {
                    return wait();
                };
                if message.conversation == entry.conversation && !message.deleted {
                    self.store
                        .react(&target, &emoji, &entry.person, on, stored.seq)?;
                }
                Ok(vec![target])
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Tries again what waited for a key. Answers the messages that changed, by conversation.
    pub fn retry_waiting(&self) -> Res<BTreeMap<String, Vec<String>>> {
        let mut changed: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (stored, at) in self.store.waiting()? {
            let Some(signed) = &stored.signed else {
                self.store.waited(&stored)?;
                continue;
            };
            let entry: Entry = signed.read()?;
            self.store.waited(&stored)?;
            // Its signature was checked when it came; it goes back to waiting when it still can not be opened.
            let person = self.people.get(&entry.person);
            let doubt = person.map_or(Some(DOUBT_UNKNOWN), |p| {
                p.find(&entry.machine)
                    .map_or(Some(DOUBT_UNKNOWN), |found| p.doubt(found, at))
            });
            match self.read_body(&stored, &entry, doubt, at) {
                Ok(touched) if touched.is_empty() => {}
                Ok(touched) => changed
                    .entry(stored.conversation)
                    .or_default()
                    .extend(touched),
                Err(error) if error.code == "STORAGE" => return Err(error),
                Err(error) => tracing::warn!(%error, "an entry that waited was left out"),
            }
        }
        Ok(changed)
    }
}

/// Notes who brought in whoever is new, and that somebody went.
fn follow_people(
    trust: &mut Trust,
    before: Option<&BTreeSet<String>>,
    after: &BTreeSet<String>,
    voucher: &Voucher,
    seq: u64,
) {
    let was = |name: &String| before.is_some_and(|before| before.contains(name));
    for name in after.iter().filter(|name| !was(name)) {
        trust.by.insert(name.clone(), voucher.clone());
    }
    for name in before.into_iter().flatten().filter(|n| !after.contains(*n)) {
        trust.by.remove(name);
        trust.out = seq;
    }
}

fn blank(stored: &Stored, id: &str, person: &str) -> Message {
    Message {
        id: id.to_owned(),
        conversation: stored.conversation.clone(),
        seq: stored.seq,
        person: person.to_owned(),
        at: stored.at,
        text: String::new(),
        thread: None,
        files: Vec::new(),
        mentions: Vec::new(),
        agent: false,
        edited: None,
        deleted: false,
        change: None,
        doubt: None,
        edits: Vec::new(),
    }
}
