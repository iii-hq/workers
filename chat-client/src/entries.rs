//! How what comes from a conversation is read: who signed it, whether they
//! may, what it says, and where it is kept.
//!
//! An entry is read once, in the order of the numbers. What can not be read
//! yet is kept: until its key comes (`waiting`), or until a newer version
//! knows its kind ([`crate::unknown`]).

use std::collections::BTreeSet;

use iii_chat_protocol::api::Stored;
use iii_chat_protocol::conversation::{Conversation, Kind, Op, is_unnamed};
use iii_chat_protocol::entry::{Body, Content, Entry, Preview, Text};
use iii_chat_protocol::{ChatError, MAX_TIME, Res, check_id, is_moment};

use crate::core::{Core, DOUBT_CHANGED, DOUBT_REMOVED, DOUBT_UNKNOWN};
use crate::store::{Edit, Message, More, Talk, Trust, Voucher};

/// What came of an entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// It is in, and this is another for it.
    In(Touched),
    /// It was there already.
    Before,
    /// Others come first.
    Gap,
    /// Signed by a machine this one has not heard of.
    Stranger,
}

/// What an entry changed, for whoever shows it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub conversation: String,
    /// The messages to show again. The first is the one it is about.
    pub messages: Vec<String>,
    /// The person may want to be told of that first one.
    pub news: bool,
    /// Something of the conversation itself is another, as a list shows it.
    pub lists: bool,
    /// What the person keeps for themselves, by key.
    pub personal: Vec<String>,
    /// The team's emoji are others.
    pub emoji: bool,
    /// Messages of other conversations that show it, each with its conversation.
    pub copies: Vec<(String, String)>,
    /// Where words that waited for the person to send them went with it: the conversation, and the thread.
    pub held: Vec<(String, Option<String>)>,
}

impl Touched {
    fn lists() -> Self {
        Self {
            lists: true,
            ..Self::default()
        }
    }

    fn message(id: &str) -> Self {
        Self {
            messages: vec![id.to_owned()],
            lists: true,
            ..Self::default()
        }
    }

    fn news(self) -> Self {
        Self { news: true, ..self }
    }

    /// Itself when something changed, and nothing to show otherwise.
    fn when(self, changed: bool) -> Self {
        if changed { self } else { Self::default() }
    }
}

/// When an entry is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Round {
    /// It just came.
    First,
    /// An older version read it before, and may have left it out ([`crate::again`]).
    Again,
}

/// An entry that checked, and what it takes to read what it says.
pub(crate) struct Checked<'a> {
    pub stored: &'a Stored,
    pub entry: &'a Entry,
    pub conversation: &'a Conversation,
    pub doubt: Option<&'a str>,
    /// When it came, as [`Trust::latest`] has it.
    pub at: i64,
    pub round: Round,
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
        let Some(touched) = self.read_next(stored, &mut talk, sure, Round::First)? else {
            return Ok(Taken::Stranger);
        };
        self.store.save_talk(&talk)?;
        Ok(Taken::In(touched))
    }

    /// Reads the entry after `talk.cursor`. What does not check is left out, and said in the log. None: signed by a
    /// machine not heard of.
    pub(crate) fn read_next(
        &self,
        stored: &Stored,
        talk: &mut Talk,
        sure: bool,
        round: Round,
    ) -> Res<Option<Touched>> {
        // The server says when it came, and nothing shows a time that no calendar has.
        let dated;
        let stored = if is_moment(stored.at) {
            stored
        } else {
            let at = stored.at.clamp(0, MAX_TIME);
            dated = Stored {
                at,
                ..stored.clone()
            };
            &dated
        };
        let mut touched = match self.read_entry(stored, talk, sure, round) {
            Ok(Some(touched)) => touched,
            Ok(None) => return Ok(None),
            Err(error) if error.code == "STORAGE" => return Err(error),
            Err(error) => {
                tracing::warn!(conversation = stored.conversation, seq = stored.seq, %error, "an entry was left out");
                Touched::default()
            }
        };
        talk.cursor = stored.seq;
        talk.trust.latest = talk.trust.latest.max(stored.at);
        touched.conversation = stored.conversation.clone();
        touched.news &= round == Round::First;
        Ok(Some(touched))
    }

    /// Notes that an entry came. False when it had come before in the same round: a signed text is good once.
    fn first_time(&self, conversation: &str, id: &str, round: Round) -> Res<bool> {
        match round {
            Round::First => self.store.take(conversation, id),
            Round::Again => {
                // One that the older version could not even read was not noted.
                self.store.take(conversation, id)?;
                self.store.take_again(conversation, id)
            }
        }
    }

    fn read_entry(
        &self,
        stored: &Stored,
        talk: &mut Talk,
        sure: bool,
        round: Round,
    ) -> Res<Option<Touched>> {
        let Some(signed) = &stored.signed else {
            return self.read_erased(stored, round).map(Some);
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
        if !self.first_time(&entry.conversation, &entry.id, round)? {
            return Err(ChatError::untrusted("this entry came before"));
        }
        // Neither who writes nor the server can date it before what was there already.
        let at = stored.at.max(entry.at).max(talk.trust.latest);
        let doubt = person.doubt(found, at);

        if let Body::Op { change, .. } = &entry.body {
            let voucher = Voucher {
                person: entry.person.clone(),
                genesis: person.chains[found.0].genesis.clone(),
                removed: doubt == Some(DOUBT_REMOVED),
            };
            return self
                .read_change(stored, &entry, change, talk, &voucher, doubt)
                .map(Some);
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
        let checked = Checked {
            stored,
            entry: &entry,
            conversation,
            doubt,
            at,
            round,
        };
        self.read_body(&checked).map(Some)
    }

    /// Taken back by its author before it was read here. The entry that did it comes later and says so.
    fn read_erased(&self, stored: &Stored, round: Round) -> Res<Touched> {
        let Some(id) = &stored.id else {
            return Ok(Touched::default());
        };
        check_id(id)?;
        if round == Round::Again || !self.store.take(&stored.conversation, id)? {
            return Ok(Touched::default());
        }
        self.store.add_message(&Message {
            deleted: true,
            ..blank(stored, id, "")
        })?;
        Ok(Touched {
            copies: self.store.empty_copies(id)?,
            held: self.store.drop_answers(id)?,
            ..Touched::message(id)
        })
    }

    /// A change of the conversation itself.
    pub(crate) fn read_change(
        &self,
        stored: &Stored,
        entry: &Entry,
        change: &Op,
        talk: &mut Talk,
        voucher: &Voucher,
        doubt: Option<&str>,
    ) -> Res<Touched> {
        let signed = stored.signed.as_ref().expect("it was read");
        let before = talk.conversation.as_ref();
        // In an open channel nothing follows from who is in it, so one that is not known is only kept.
        if let Some(open) = before.filter(|c| *change == Op::Unknown && !c.kind.sealed()) {
            self.store.keep_unknown(stored, entry, None, stored.at)?;
            tracing::debug!(conversation = open.id, "a change is of a newer version");
            return Ok(Touched::default());
        }
        let next = match (Conversation::follow(before, entry, signed), before) {
            // In a private one who may read does follow from it. After it, a change that is known may not fit either.
            (Err(_), Some(before))
                if before.kind.sealed() && (before.newer || *change == Op::Unknown) =>
            {
                talk.conversation = Some(before.pass_over(entry, signed)?);
                return Ok(Touched::lists());
            }
            (next, _) => next?,
        };
        if next.kind.sealed() {
            let before = before.map(|c| &c.members);
            follow_people(&mut talk.trust, before, &next.members, voucher, stored.seq);
        }
        let added = self.store.add_message(&Message {
            change: Some(change.clone()),
            doubt: doubt.map(str::to_owned),
            ..blank(stored, &entry.id, &entry.person)
        })?;
        // By a version that told the server.
        if next.kind == Kind::Private {
            match change {
                Op::Rename { name } => {
                    self.store
                        .set_called(&next.id, Some(name), None, stored.seq)?;
                }
                Op::Topic { topic } => {
                    self.store
                        .set_called(&next.id, None, Some(topic), stored.seq)?;
                }
                _ => {}
            }
        }
        talk.conversation = Some(next);
        Ok(Touched::message(&entry.id).when(added))
    }

    /// What an entry that checked says. What has no key yet, or changes a message that has none, waits.
    fn read_body(&self, checked: &Checked) -> Res<Touched> {
        let entry = checked.entry;
        match &entry.body {
            Body::Open { content } => self.read_content(checked, content.clone(), None),
            Body::Sealed { epoch, .. } => match self.key(&entry.conversation, *epoch) {
                Some(key) => {
                    let plain = entry.unseal(key)?;
                    self.read_content(checked, Content::read(&plain)?, Some(&plain))
                }
                None => self.wait(checked),
            },
            Body::Delete { target, .. } => self.read_delete(checked, target),
            Body::Unknown => self.keep(checked, None),
            Body::Op { .. } => Ok(Touched::default()),
        }
    }

    fn wait(&self, checked: &Checked) -> Res<Touched> {
        // What waited for the older version still does.
        if checked.round == Round::Again {
            return Ok(Touched::default());
        }
        self.store.wait(checked.stored, checked.at)?;
        Ok(Touched::lists())
    }

    /// Keeps what a newer version will read. `plain`: what was in it, when it was encrypted.
    fn keep(&self, checked: &Checked, plain: Option<&str>) -> Res<Touched> {
        self.store
            .keep_unknown(checked.stored, checked.entry, plain, checked.at)?;
        Ok(Touched::default())
    }

    /// Something about a message that is not here: it was left out, or it is to come.
    fn without_message(
        &self,
        checked: &Checked,
        target: &str,
        plain: Option<&str>,
    ) -> Res<Touched> {
        if self.store.is_unknown(target)? {
            return self.keep(checked, plain);
        }
        let comes = self.store.waits_before(checked.stored)?
            || self.store.is_read_again(&checked.entry.conversation)?;
        if comes {
            return self.wait(checked);
        }
        Ok(Touched::default())
    }

    pub(crate) fn read_content(
        &self,
        checked: &Checked,
        mut content: Content,
        plain: Option<&str>,
    ) -> Res<Touched> {
        content.tidy();
        content.check()?;
        content.fits(checked.conversation)?;
        if let Some(doubt) = checked.doubt
            && !shows_doubt(&content)
        {
            // Nobody would see that it is in doubt. It is read once the person's new key is accepted.
            if doubt != DOUBT_CHANGED {
                return Err(ChatError::untrusted(doubt));
            }
            return self.keep(checked, plain);
        }
        let (stored, entry) = (checked.stored, checked.entry);
        let conversation = &entry.conversation;
        // What the older version could read it did, unless the message was not there.
        let older = checked.round == Round::Again && !content.is_new();
        match content {
            Content::Text(text) => self.read_text(checked, text),
            Content::Edit {
                target,
                text,
                mentions,
                previews,
            } => match self.store.message(&target)? {
                None => self.without_message(checked, &target, plain),
                Some(message) => {
                    let edit = Edit {
                        id: &entry.id,
                        seq: stored.seq,
                        at: stored.at,
                        text: &text,
                        mentions: &mentions,
                        previews: previews.as_deref(),
                    };
                    self.read_edit(checked, &message, &edit)
                }
            },
            Content::React { target, emoji, on } => {
                let Some(message) = self.store.message(&target)? else {
                    return self.without_message(checked, &target, plain);
                };
                let done = older && !self.store.was_added_again(conversation, &target)?;
                if message.conversation == *conversation && !message.deleted {
                    let (person, when) = (&entry.person, (stored.seq, stored.at));
                    if !done {
                        self.store.react(&target, &emoji, person, on, when)?;
                    } else if on {
                        self.store.reacted_at(&target, &emoji, person, stored.at)?;
                    }
                }
                Ok(Touched::message(&target).news().when(!done))
            }
            Content::Pin { target, on } => {
                let Some(message) = self.store.message(&target)? else {
                    return self.without_message(checked, &target, plain);
                };
                if message.conversation != *conversation {
                    return Err(ChatError::untrusted(
                        "a message is pinned in its conversation",
                    ));
                }
                let person = &entry.person;
                let changed =
                    self.store
                        .pin_message(conversation, &target, person, on, stored.seq)?;
                Ok(Touched::message(&target).when(changed))
            }
            Content::Bookmarks { items } => {
                let changed = self.store.set_bookmarks(conversation, &items, stored.seq)?;
                Ok(Touched::lists().when(changed))
            }
            Content::Emoji { name, file } => {
                let file = file.as_ref();
                let changed = self
                    .store
                    .set_emoji(&name, file, &entry.person, stored.seq)?;
                Ok(Touched {
                    emoji: changed,
                    ..Touched::default()
                })
            }
            Content::Personal { key, value } => {
                let own = entry.machine == self.keys.id();
                let changed =
                    self.store
                        .personal_came(&key, value.as_ref(), stored.seq, &entry.id, own)?;
                Ok(Touched {
                    personal: changed.then_some(key).into_iter().collect(),
                    ..Touched::default()
                })
            }
            Content::Called { name, topic } => self.read_called(checked, name, topic),
            Content::Unknown => self.keep(checked, plain),
        }
    }

    /// What its people call a private channel. It is shown as the same change of an open one is, but for what the channel
    /// begins with.
    fn read_called(
        &self,
        checked: &Checked,
        name: Option<String>,
        topic: Option<String>,
    ) -> Res<Touched> {
        let (stored, entry) = (checked.stored, checked.entry);
        let id = entry.conversation.as_str();
        // One that comes to be read late does not undo what was changed since.
        let mut renames = !self.store.changed_later(id, "rename", stored.seq)?;
        let mut tells = !self.store.changed_later(id, "topic", stored.seq)?;
        let begins = name.is_some() && topic.is_some();
        if begins {
            self.store.called_first(id, &entry.id)?;
            // One of before began with the name it was made with.
            if self
                .store
                .made_as(id)?
                .is_some_and(|name| !is_unnamed(&name))
            {
                return Ok(Touched::default());
            }
            let (name, topic) = self.store.called_at(id)?;
            renames &= name == 0;
            tells &= topic == 0;
        }
        let changed = self.store.set_called(
            id,
            name.as_deref().filter(|_| renames),
            topic.as_deref().filter(|_| tells),
            stored.seq,
        )?;
        let change = match (name, topic) {
            _ if begins => return Ok(Touched::lists().when(changed)),
            (Some(name), _) => Op::Rename { name },
            (None, Some(topic)) => Op::Topic { topic },
            (None, None) => return Ok(Touched::default()),
        };
        let added = self.store.add_message(&Message {
            change: Some(change),
            ..blank(stored, &entry.id, &entry.person)
        })?;
        Ok(Touched::message(&entry.id).when(added || changed))
    }

    fn read_text(&self, checked: &Checked, text: Text) -> Res<Touched> {
        let (stored, entry) = (checked.stored, checked.entry);
        let root = text.thread.as_deref().map(|root| self.store.message(root));
        if let Some(root) = root.transpose()?.flatten()
            && root.conversation != entry.conversation
        {
            return Err(ChatError::untrusted(
                "a reply is in the conversation of what it answers",
            ));
        }
        let message = Message {
            text: text.text,
            files: text.files,
            mentions: text.mentions,
            agent: text.agent,
            doubt: checked.doubt.map(str::to_owned),
            thread: text.thread,
            also: text.also,
            previews: text.previews,
            more: More {
                me: text.me,
                here: text.here,
                // The answers to a question are where it was asked.
                ask: text.ask.filter(|_| text.forward.is_none()),
                things: text.things,
                voice: text.voice,
                forward: text.forward,
                app: text.app,
            },
            ..blank(stored, &entry.id, &entry.person)
        };
        let added = self.store.add_message(&message)?;
        self.store.note_copy(&message)?;
        let mut touched = Touched::message(&entry.id);
        touched.messages.extend(message.thread.clone());
        if checked.round == Round::First {
            return Ok(touched.news());
        }
        if added {
            self.store
                .note_added_again(&entry.conversation, &entry.id)?;
            return Ok(touched);
        }
        // The older version has the message, without what is new in it.
        let changed = self.store.add_what_is_new(&message)?;
        self.store.note_copy(&message)?;
        Ok(touched.when(changed))
    }

    fn read_edit(&self, checked: &Checked, message: &Message, edit: &Edit) -> Res<Touched> {
        let entry = checked.entry;
        if message.person != entry.person || message.conversation != entry.conversation {
            return Err(ChatError::untrusted("only who wrote a message edits it"));
        }
        let touched = Touched::message(&message.id);
        let doubted = checked
            .doubt
            .map_or(Ok(false), |doubt| self.store.set_doubt(&message.id, doubt))?;
        if checked.round == Round::First {
            if !message.deleted {
                self.store.edit(message, edit)?;
                self.store.note_copy(message)?;
            }
            return Ok(touched.news());
        }
        if message.edits.iter().any(|id| id == edit.id) {
            // The older version took its words, and left its previews out.
            let set =
                |previews: &[Preview]| self.store.set_previews(&message.id, previews, edit.seq);
            let changed = edit.previews.map_or(Ok(false), set)?;
            self.store.note_copy(message)?;
            return Ok(touched.when(changed || doubted));
        }
        let late = message.deleted || message.edited.is_some_and(|last| last > edit.at);
        if !late {
            self.store.edit(message, edit)?;
            self.store.note_copy(message)?;
        }
        Ok(touched.when(!late || doubted))
    }

    fn read_delete(&self, checked: &Checked, target: &str) -> Res<Touched> {
        let entry = checked.entry;
        if self.store.drop_unknown(target, &entry.person)? {
            return Ok(Touched::default());
        }
        let Some(message) = self.store.message(target)? else {
            return self.without_message(checked, target, None);
        };
        let own = message.person == entry.person || message.person.is_empty();
        if !own || message.conversation != entry.conversation {
            return Err(ChatError::untrusted("only who wrote a message deletes it"));
        }
        if checked.round == Round::Again && message.deleted {
            return Ok(Touched::default());
        }
        self.store.delete(&message, &entry.person)?;
        if let Some(doubt) = checked.doubt {
            self.store.set_doubt(target, doubt)?;
        }
        Ok(Touched {
            copies: self.store.empty_copies(target)?,
            held: self.store.drop_answers(target)?,
            ..Touched::message(target)
        })
    }

    /// Tries again what waited for a key, or for what had none.
    pub fn retry_waiting(&self) -> Res<Vec<Touched>> {
        let mut all = Vec::new();
        for (stored, at) in self.store.waiting()? {
            self.store.waited(&stored)?;
            let (Some(signed), Some(conversation)) = (
                &stored.signed,
                self.store
                    .talk(&stored.conversation)?
                    .and_then(|t| t.conversation),
            ) else {
                continue;
            };
            let entry: Entry = signed.read()?;
            // Its signature was checked when it came; it goes back to waiting when it still can not be opened.
            let checked = Checked {
                stored: &stored,
                entry: &entry,
                conversation: &conversation,
                doubt: self.doubt_of(&entry, at),
                at,
                round: Round::First,
            };
            match self.read_body(&checked) {
                Ok(touched) => all.push(Touched {
                    conversation: stored.conversation.clone(),
                    // It is no news when it can be read.
                    news: false,
                    ..touched
                }),
                Err(error) if error.code == "STORAGE" => return Err(error),
                Err(error) => tracing::warn!(%error, "an entry that waited was left out"),
            }
        }
        Ok(all)
    }

    /// Whether what somebody signed is believed when it came at `at`.
    pub(crate) fn doubt_of(&self, entry: &Entry, at: i64) -> Option<&'static str> {
        let person = self.people.get(&entry.person);
        match person.and_then(|p| Some((p, p.find(&entry.machine)?))) {
            Some((person, found)) => person.doubt(found, at),
            None => Some(DOUBT_UNKNOWN),
        }
    }
}

/// Whether what somebody signed with a key that is in doubt can be shown as that: a message says so, and what is done
/// to it says it there.
fn shows_doubt(content: &Content) -> bool {
    matches!(
        content,
        Content::Text(_) | Content::Edit { .. } | Content::Unknown
    )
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
        also: false,
        previews: Vec::new(),
        more: More::default(),
    }
}
