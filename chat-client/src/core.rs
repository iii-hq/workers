//! What this machine knows of a team's chat, and the rules by which it
//! believes it. No network here: the server's answers come in, signed texts
//! go out.
//!
//! The server is not believed on who somebody is, who is in a private
//! conversation or which key a message was written with. Those come from
//! signatures ([`Core::take_state`], [`Core::take_entry`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use iii_chat_protocol::api::{
    ASK_DOMAIN, Ask, FullState, Member, PersonRecord, Stored, StoredKeys,
};
use iii_chat_protocol::chain::{Chain, PersonBox, link_hash};
use iii_chat_protocol::conversation::{Conversation, KEY_DOMAIN, KeyBatch, Op};
use iii_chat_protocol::entry::{Author, Body, Content, Entry};
use iii_chat_protocol::keys::{DataKey, MachineKeys, SealKeys};
use iii_chat_protocol::{ChatError, Res, Signed, codes};

use crate::store::{Item, Message, Outgoing, Pin, Store};

/// Clocks of two machines may differ by this much before a date means something.
const SLACK_MS: i64 = 10 * 60 * 1000;

/// A message by a machine that was removed before it was written.
pub const DOUBT_REMOVED: &str = "removed_machine";
/// A message by a set of machines this person did not have before.
pub const DOUBT_CHANGED: &str = "changed_key";
/// The signature is of no machine of that person.
pub const DOUBT_UNKNOWN: &str = "unknown_machine";

/// The server shows another chain for this person than the one known here.
pub const STARTED_OVER: &str = "STARTED_OVER";

pub struct Person {
    /// Oldest first; the last is in use.
    pub chains: Vec<Chain>,
    /// The chain in use is not the one this machine knew. Nothing is encrypted to it until the person says so.
    pub changed: bool,
    pub verified: bool,
}

impl Person {
    pub fn chain(&self) -> &Chain {
        self.chains.last().expect("a person has a chain")
    }
}

/// The keys of one private conversation.
#[derive(Default)]
struct Ring {
    marks: BTreeMap<u32, String>,
    keys: BTreeMap<u32, DataKey>,
    /// To whom each epoch's key was given: person, chain, key.
    given: BTreeMap<u32, BTreeSet<(String, String, u32)>>,
    /// Who made each epoch's key.
    by: BTreeMap<u32, String>,
}

pub struct Core {
    pub store: Store,
    pub me: String,
    pub keys: MachineKeys,
    pub version: Option<u64>,
    pub keys_after: u64,
    pub team: Vec<Member>,
    pub people: BTreeMap<String, Person>,
    pub asks: Vec<Ask>,
    secrets: Vec<(String, u32, SealKeys)>,
    rings: HashMap<String, Ring>,
}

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
    pub fn new(store: Store, me: String, keys: MachineKeys) -> Self {
        // The names of the last time, for when the server is away.
        let team = store.get("team").ok().flatten();
        let team = team.and_then(|team| serde_json::from_str(&team).ok());
        Self {
            store,
            me,
            keys,
            version: None,
            keys_after: 0,
            team: team.unwrap_or_default(),
            people: BTreeMap::new(),
            asks: Vec::new(),
            secrets: Vec::new(),
            rings: HashMap::new(),
        }
    }

    /* people */

    /// Checks a person's chains and says whether they are the ones known here. Somebody new is remembered.
    fn read_person(&self, record: &PersonRecord, pin: Option<&Pin>) -> Res<Person> {
        let chains = record
            .chains
            .iter()
            .map(|links| Chain::read(&record.person, links))
            .collect::<Res<Vec<_>>>()?;
        let (Some(chain), Some(links)) = (chains.last(), record.chains.last()) else {
            return Err(ChatError::invalid("a person has a chain"));
        };
        let same = pin.is_none_or(|pin| {
            pin.genesis == chain.genesis
                && links
                    .get(pin.len as usize - 1)
                    .is_some_and(|link| link_hash(link) == pin.head)
        });
        if same {
            self.store.pin(
                &record.person,
                &Pin {
                    genesis: chain.genesis.clone(),
                    len: chain.len,
                    head: chain.head.clone(),
                    verified: pin.is_some_and(|pin| pin.verified),
                },
            )?;
        }
        Ok(Person {
            changed: !same,
            verified: same && pin.is_some_and(|pin| pin.verified),
            chains,
        })
    }

    /// This person's own record, before the machine is in the chat. The first chain seen stays the one expected.
    pub fn take_own(&mut self, record: &PersonRecord) -> Res<&Person> {
        let pin = self.store.pins()?.remove(&self.me);
        let person = self.read_person(record, pin.as_ref())?;
        if person.changed {
            return Err(ChatError::new(
                STARTED_OVER,
                "The server shows another set of machines for you than before.",
            ));
        }
        self.people.insert(self.me.clone(), person);
        Ok(&self.people[&self.me])
    }

    pub fn take_boxes(&mut self, boxes: &[PersonBox]) -> Res<()> {
        let chain = self.own()?;
        let opened = boxes
            .iter()
            .filter(|sealed| {
                !self
                    .secrets
                    .iter()
                    .any(|(genesis, epoch, _)| *genesis == chain.genesis && *epoch == sealed.epoch)
            })
            .map(|sealed| {
                let secret = chain.open_box(&self.keys, sealed)?;
                Ok((chain.genesis.clone(), sealed.epoch, secret))
            })
            .collect::<Res<Vec<_>>>()?;
        self.secrets.extend(opened);
        Ok(())
    }

    pub fn own(&self) -> Res<&Chain> {
        self.people.get(&self.me).map(Person::chain).ok_or_else(|| {
            ChatError::new("NOT_READY", "The chat is not set up on this machine yet.")
        })
    }

    /// Every shared secret of this person, for another machine of theirs.
    pub fn secrets(&self) -> Res<Vec<(u32, SealKeys)>> {
        let genesis = &self.own()?.genesis;
        Ok(self
            .secrets
            .iter()
            .filter(|(g, _, _)| g == genesis)
            .map(|(_, epoch, secret)| (*epoch, secret.clone()))
            .collect())
    }

    /// The person accepted that this one's machines are others now.
    pub fn trust(&mut self, name: &str) -> Res<()> {
        let person = self.people.get_mut(name).ok_or_else(|| not_in_chat(name))?;
        let chain = person.chain();
        self.store.pin(
            name,
            &Pin {
                genesis: chain.genesis.clone(),
                len: chain.len,
                head: chain.head.clone(),
                verified: false,
            },
        )?;
        person.changed = false;
        Ok(())
    }

    pub fn set_verified(&mut self, name: &str, verified: bool) -> Res<()> {
        let person = self.people.get_mut(name).ok_or_else(|| not_in_chat(name))?;
        if person.changed {
            return Err(changed_key(name));
        }
        let chain = person.chain();
        self.store.pin(
            name,
            &Pin {
                genesis: chain.genesis.clone(),
                len: chain.len,
                head: chain.head.clone(),
                verified,
            },
        )?;
        person.verified = verified;
        Ok(())
    }

    /// The numbers this person and another compare.
    pub fn safety(&self, name: &str) -> Res<String> {
        let other = self.people.get(name).ok_or_else(|| not_in_chat(name))?;
        Ok(codes::safety(
            (&self.me, &self.own()?.genesis),
            (name, &other.chain().genesis),
        ))
    }

    pub fn display_name(&self, name: &str) -> String {
        self.team
            .iter()
            .find(|m| m.name == name)
            .map_or_else(|| name.to_owned(), |m| m.display_name.clone())
    }

    /* the server's state */

    /// Takes the server's state in. Who can not be checked is left out and said in the log.
    pub fn take_state(&mut self, version: u64, full: FullState) -> Res<()> {
        let pins = self.store.pins()?;
        self.team = full.team;
        let team = serde_json::to_string(&self.team).map_err(crate::store::broken)?;
        self.store.set("team", &team)?;
        let mut people = BTreeMap::new();
        for record in &full.people {
            match self.read_person(record, pins.get(&record.person)) {
                Ok(person) => {
                    people.insert(record.person.clone(), person);
                }
                Err(error) => {
                    tracing::error!(person = record.person, %error, "a person's machines do not check");
                }
            }
        }
        self.people = people;
        self.take_boxes(&full.boxes)?;
        for keys in &full.keys {
            self.take_keys(keys);
        }
        self.asks = full
            .asks
            .iter()
            .filter_map(|signed| {
                let ask: Ask = signed.read().ok()?;
                ask.machine.check().ok()?;
                signed.check(ASK_DOMAIN, &ask.machine.sign_key).ok()?;
                (ask.person == self.me).then_some(ask)
            })
            .collect();
        self.version = Some(version);
        Ok(())
    }

    fn take_keys(&mut self, keys: &StoredKeys) {
        self.keys_after = self.keys_after.max(keys.n);
        if let Err(error) = self.read_keys(&keys.signed) {
            tracing::warn!(%error, "keys of a conversation were not taken");
        }
    }

    fn read_keys(&mut self, signed: &Signed) -> Res<()> {
        let batch: KeyBatch = signed.read()?;
        let machine = self
            .people
            .get(&batch.person)
            .and_then(|p| {
                p.chains
                    .iter()
                    .rev()
                    .find_map(|c| c.machine(&batch.machine))
            })
            .ok_or_else(|| ChatError::untrusted("given by a machine nobody has"))?;
        signed.check(KEY_DOMAIN, &machine.machine.sign_key)?;
        let mut opened = None;
        for (genesis, epoch, secret) in &self.secrets {
            if let Some(key) = batch.open(&self.me, genesis, *epoch, secret)? {
                opened = Some(key);
                break;
            }
        }
        let ring = self.rings.entry(batch.conversation.clone()).or_default();
        let mark = ring
            .marks
            .entry(batch.epoch)
            .or_insert_with(|| batch.mark.clone());
        if *mark != batch.mark {
            return Err(ChatError::untrusted("two keys for one epoch"));
        }
        ring.by
            .entry(batch.epoch)
            .or_insert_with(|| batch.person.clone());
        if let Some(key) = opened {
            ring.keys.insert(batch.epoch, key);
        }
        ring.given.entry(batch.epoch).or_default().extend(
            batch
                .grants
                .into_iter()
                .map(|g| (g.person, g.genesis, g.key_epoch)),
        );
        Ok(())
    }

    /// Every key of a conversation this machine has, by epoch.
    pub fn keys_of(&self, conversation: &str) -> Vec<(u32, DataKey)> {
        self.rings
            .get(conversation)
            .map(|ring| ring.keys.iter().map(|(e, k)| (*e, k.clone())).collect())
            .unwrap_or_default()
    }

    /// The chains the key of a conversation is given to: every member's, all known and none changed.
    pub fn chains_of<'a>(&self, members: impl IntoIterator<Item = &'a String>) -> Res<Vec<&Chain>> {
        members
            .into_iter()
            .map(|name| {
                let person = self
                    .people
                    .get(name)
                    .ok_or_else(|| not_in_chat(&self.display_name(name)))?;
                if person.changed {
                    return Err(changed_key(&self.display_name(name)));
                }
                Ok(person.chain())
            })
            .collect()
    }

    /// The key to write with now, or the number of the next one when a new key has to be made: somebody in it changed
    /// machines, or somebody who had it is no longer in.
    pub fn current_key(&self, conversation: &Conversation) -> Res<Result<(u32, DataKey), u32>> {
        let wanted: BTreeSet<(String, String, u32)> = self
            .chains_of(&conversation.members)?
            .into_iter()
            .map(|c| (c.person.clone(), c.genesis.clone(), c.key().epoch))
            .collect();
        let Some(ring) = self.rings.get(&conversation.id) else {
            return Ok(Err(1));
        };
        let Some(epoch) = ring.marks.keys().last().copied() else {
            return Ok(Err(1));
        };
        let fits = ring.given.get(&epoch) == Some(&wanted)
            && ring
                .by
                .get(&epoch)
                .is_some_and(|by| conversation.members.contains(by));
        Ok(match ring.keys.get(&epoch) {
            Some(key) if fits => Ok((epoch, key.clone())),
            _ => Err(epoch + 1),
        })
    }

    pub fn author<'a>(&'a self, conversation: &'a str, id: &'a str, at: i64) -> Author<'a> {
        Author {
            keys: &self.keys,
            person: &self.me,
            conversation,
            id,
            at,
        }
    }

    /* entries */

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
        let mut conversation = talk.conversation;
        let touched = match self.read_entry(stored, &mut conversation, sure) {
            Ok(Some(touched)) => touched,
            Ok(None) => return Ok(Taken::Stranger),
            Err(error) if error.code == "STORAGE" => return Err(error),
            Err(error) => {
                tracing::warn!(conversation = stored.conversation, seq = stored.seq, %error, "an entry was left out");
                Vec::new()
            }
        };
        self.store
            .save_talk(&stored.conversation, conversation.as_ref(), stored.seq)?;
        Ok(Taken::In(touched))
    }

    fn read_entry(
        &self,
        stored: &Stored,
        conversation: &mut Option<Conversation>,
        sure: bool,
    ) -> Res<Option<Vec<String>>> {
        let Some(signed) = &stored.signed else {
            // Taken back by its author. The entry that did it comes later and says so.
            let Some(id) = &stored.id else {
                return Ok(Some(Vec::new()));
            };
            self.store.add_message(&Message {
                deleted: true,
                ..blank(stored, id, "")
            })?;
            return Ok(Some(vec![id.clone()]));
        };
        let claimed: Entry = signed.read()?;
        let person = self.people.get(&claimed.person);
        let found = person.and_then(|p| {
            p.chains
                .iter()
                .rev()
                .find_map(|c| c.machine(&claimed.machine).map(|m| (c, m)))
        });
        let Some((chain, machine)) = found else {
            if !sure {
                return Ok(None);
            }
            return Err(ChatError::untrusted(DOUBT_UNKNOWN));
        };
        let entry = Entry::check(signed, &machine.machine.sign_key)?;
        if entry.conversation != stored.conversation {
            return Err(ChatError::untrusted(
                "this entry is of another conversation",
            ));
        }
        let in_use = person.expect("it has a chain");
        let doubt = if in_use.changed && chain.genesis == in_use.chain().genesis {
            Some(DOUBT_CHANGED)
        } else if machine
            .removed_at
            .is_some_and(|removed| stored.at.min(entry.at) > removed + SLACK_MS)
        {
            Some(DOUBT_REMOVED)
        } else {
            None
        };

        if let Body::Op { change } = &entry.body {
            match (&mut *conversation, change) {
                (None, Op::Create { .. }) => {
                    *conversation = Some(Conversation::create(
                        &entry.conversation,
                        &entry.person,
                        entry.at,
                        change,
                    )?);
                }
                (Some(conversation), change) => conversation.apply(&entry.person, change)?,
                (None, _) => {
                    return Err(ChatError::untrusted(
                        "a conversation begins with its creation",
                    ));
                }
            }
            self.store.add_message(&Message {
                change: Some(change.clone()),
                doubt: doubt.map(str::to_owned),
                ..blank(stored, &entry.id, &entry.person)
            })?;
            return Ok(Some(vec![entry.id]));
        }
        let conversation = conversation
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
        self.read_body(stored, &entry, doubt).map(Some)
    }

    /// The content of an entry that checked. What has no key yet, or changes a message that has none, waits.
    fn read_body(&self, stored: &Stored, entry: &Entry, doubt: Option<&str>) -> Res<Vec<String>> {
        let wait = || {
            self.store.wait(stored)?;
            Ok(Vec::new())
        };
        let content = match &entry.body {
            Body::Open { content } => content.clone(),
            Body::Sealed { epoch, .. } => {
                let key = self
                    .rings
                    .get(&entry.conversation)
                    .and_then(|ring| ring.keys.get(epoch));
                match key {
                    Some(key) => entry.open(key)?,
                    None => return wait(),
                }
            }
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
            Body::Op { .. } => return Ok(Vec::new()),
        };
        content.check()?;
        match content {
            Content::Text {
                text,
                thread,
                files,
                mentions,
                agent,
            } => {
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
        }
    }

    /// Tries again what waited for a key. Answers the messages that changed, by conversation.
    pub fn retry_waiting(&self) -> Res<BTreeMap<String, Vec<String>>> {
        let mut changed: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for stored in self.store.waiting()? {
            let Some(signed) = &stored.signed else {
                self.store.waited(&stored)?;
                continue;
            };
            let entry: Entry = signed.read()?;
            self.store.waited(&stored)?;
            // Its signature was checked when it came; it goes back to waiting when it still can not be opened.
            match self.read_body(&stored, &entry, None) {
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

    /// What an item of the outbox becomes on the wire.
    pub fn sign_item(
        &self,
        out: &Outgoing,
        conversation: &Conversation,
        key: Option<(u32, &DataKey)>,
    ) -> Res<Signed> {
        let author = self.author(&out.conversation, &out.id, out.at);
        match &out.item {
            Item::Content { content } => author.content(conversation.kind, key, content),
            Item::Delete {
                target,
                edits,
                files,
            } => author.sign(Body::Delete {
                target: target.clone(),
                edits: edits.clone(),
                files: files.clone(),
            }),
        }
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

pub fn not_in_chat(name: &str) -> ChatError {
    ChatError::new(
        "NOT_IN_CHAT",
        format!("{name} has not opened the chat yet. Private messages need them to open it once."),
    )
}

pub fn changed_key(name: &str) -> ChatError {
    ChatError::new(
        "KEY_CHANGED",
        format!("{name}'s security key changed. Check it with them before you write in private."),
    )
}
