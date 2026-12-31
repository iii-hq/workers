//! What this machine knows of a team's chat, and the rules by which it
//! believes it. No network here: the server's answers come in, signed texts
//! go out.
//!
//! The server is not believed on who somebody is, who is in a private
//! conversation or which key a message was written with. Those come from
//! signatures ([`Core::take_state`], [`Core::take_entry`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use iii_chat_protocol::api::{
    ASK_DOMAIN, Ask, FullState, LEAVE_DOMAIN, Leave, Member, PersonRecord, Stored, StoredKeys,
};
use iii_chat_protocol::chain::{Chain, MachineState, PersonBox, link_hash};
use iii_chat_protocol::conversation::{Conversation, KEY_DOMAIN, KeyBatch, Kind};
use iii_chat_protocol::entry::{Author, Body, Content, Entry, Text};
use iii_chat_protocol::keys::{DataKey, Machine, MachineKeys, MachineKind, SealKeys};
use iii_chat_protocol::{ChatError, Res, Signed, check_id, codes};

use crate::store::{Item, Message, Outgoing, Pin, Store, Talk, Trust, Voucher};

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
    /// Which of them this person believes: up to the one they knew.
    believed: Range<usize>,
    /// The chain in use is not the one this machine knew. Nothing is encrypted to it until the person says so.
    pub changed: bool,
    pub verified: bool,
}

impl Person {
    pub fn chain(&self) -> &Chain {
        self.chains.last().expect("a person has a chain")
    }

    /// Where a machine is: the place of its chain, and what the chain says of it.
    fn find(&self, machine: &str) -> Option<(usize, &MachineState)> {
        (0..self.chains.len())
            .rev()
            .find_map(|at| Some((at, self.chains[at].machine(machine)?)))
    }

    fn believes(&self, genesis: &str) -> bool {
        self.chains[self.believed.clone()]
            .iter()
            .any(|c| c.genesis == genesis)
    }

    /// Whether what this machine signs is believed when it came at `at`.
    fn doubt(&self, (place, machine): (usize, &MachineState), at: i64) -> Option<&'static str> {
        if !self.believed.contains(&place) {
            return Some(DOUBT_CHANGED);
        }
        // Until it was removed, or the person started over.
        let next = self.chains[..self.believed.end].get(place + 1);
        let ended = next
            .map(|c| c.machines[0].added_at)
            .into_iter()
            .chain(machine.removed_at)
            .min();
        ended
            .is_some_and(|ended| at > ended + SLACK_MS)
            .then_some(DOUBT_REMOVED)
    }

    fn pin(&self, verified: bool) -> Pin {
        let chain = self.chain();
        Pin {
            genesis: chain.genesis.clone(),
            len: chain.len,
            head: chain.head.clone(),
            since: self.believed.start as u32,
            verified,
        }
    }
}

/// The entry with the ids of the machines the person has seen in their list.
const KNOWN_MACHINES: &str = "known_machines";
const PEOPLE: &str = "people";

/// A machine of the chat: the person, their chain, its id.
type Signer = (String, String, String);

/// The keys of one private conversation.
#[derive(Default)]
struct Ring {
    marks: BTreeMap<u32, String>,
    keys: BTreeMap<u32, DataKey>,
    /// To whom each epoch's key was given: person, chain, key.
    given: BTreeMap<u32, BTreeSet<(String, String, u32)>>,
    /// Who gave each epoch's key.
    by: BTreeMap<u32, BTreeSet<Signer>>,
    /// How far who made it had read ([`KeyBatch::after`]).
    after: BTreeMap<u32, u64>,
}

/// A key this machine can give on.
pub struct KnownKey {
    pub epoch: u32,
    pub key: DataKey,
    pub after: u64,
}

pub struct Core {
    pub store: Store,
    pub me: String,
    pub keys: MachineKeys,
    pub version: Option<u64>,
    pub keys_after: u64,
    pub team: Vec<Member>,
    pub people: BTreeMap<String, Person>,
    /// Whose chains, as the server shows them, do not check.
    refused: BTreeSet<String>,
    pub asks: Vec<Ask>,
    /// This person's machines that said they go, for one that stays to take out.
    pub left: Vec<String>,
    /// While this machine waits to be let in and reads the open channels: how many private conversations wait with it.
    pub locked: Option<u32>,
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
        let mut core = Self {
            store,
            me,
            keys,
            version: None,
            keys_after: 0,
            team: team.unwrap_or_default(),
            people: BTreeMap::new(),
            refused: BTreeSet::new(),
            asks: Vec::new(),
            left: Vec::new(),
            locked: None,
            secrets: Vec::new(),
            rings: HashMap::new(),
        };
        if let Err(error) = core.known_people() {
            tracing::warn!(%error, "people are known again once the server answers");
        }
        core
    }

    /// The machines of everybody as they were the last time, for when the server is away. Checked like the server's.
    fn known_people(&mut self) -> Res<()> {
        let Some(people) = self.store.get(PEOPLE)? else {
            return Ok(());
        };
        let people: Vec<PersonRecord> =
            serde_json::from_str(&people).map_err(crate::store::broken)?;
        self.take_people(&people)
    }

    fn take_people(&mut self, records: &[PersonRecord]) -> Res<()> {
        let pins = self.store.pins()?;
        let mut people = BTreeMap::new();
        self.refused.clear();
        for record in records {
            match self.read_person(record, pins.get(&record.person)) {
                Ok(person) => {
                    people.insert(record.person.clone(), person);
                }
                Err(error) => {
                    tracing::error!(person = record.person, %error, "a person's machines do not check");
                    self.refused.insert(record.person.clone());
                }
            }
        }
        self.people = people;
        Ok(())
    }

    /* people */

    /// Checks a person's chains and says whether they are the ones known here. Somebody new is remembered.
    fn read_person(&self, record: &PersonRecord, pin: Option<&Pin>) -> Res<Person> {
        let chains = Chain::read_all(&record.person, &record.chains)?;
        if chains.is_empty() {
            return Err(ChatError::invalid("a person has a chain"));
        }
        // The chain known here may have grown. Each names the end of the one before it, so what is before is as known.
        let known = |pin: &Pin| {
            chains
                .iter()
                .zip(&record.chains)
                .position(|(chain, links)| {
                    let head = links.get((pin.len as usize).wrapping_sub(1));
                    chain.genesis == pin.genesis && head.is_some_and(|l| link_hash(l) == pin.head)
                })
        };
        let believed = match pin {
            None => 0..chains.len(),
            Some(pin) => match known(pin) {
                Some(place) => (pin.since as usize).min(place)..place + 1,
                None => 0..0,
            },
        };
        let same = believed.end == chains.len();
        let person = Person {
            changed: !same,
            verified: same && pin.is_some_and(|pin| pin.verified),
            believed,
            chains,
        };
        if same {
            self.store
                .pin(&record.person, &person.pin(person.verified))?;
        }
        Ok(person)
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

    /// The person's machines that read the chat now, the recovery code left out.
    fn machines_in_use(&self) -> Res<Vec<&Machine>> {
        let person = |m: &&Machine| m.kind == MachineKind::Machine;
        Ok(self.own()?.actives().filter(person).collect())
    }

    fn known_machines(&self) -> Res<Option<BTreeSet<String>>> {
        let known = self.store.get(KNOWN_MACHINES)?;
        Ok(known.and_then(|known| serde_json::from_str(&known).ok()))
    }

    fn save_known_machines(&self, known: &BTreeSet<String>) -> Res<()> {
        let known = serde_json::to_string(known).map_err(crate::store::broken)?;
        self.store.set(KNOWN_MACHINES, &known)
    }

    /// The machines that came in since the person looked at them last, and not by this one's hand.
    pub fn new_machines(&self) -> Res<Vec<Machine>> {
        let Some(known) = self.known_machines()? else {
            // The first time, whatever is there was there before.
            self.know_machines()?;
            return Ok(Vec::new());
        };
        let new = |m: &&Machine| m.id != self.keys.id() && !known.contains(&m.id);
        Ok(self
            .machines_in_use()?
            .into_iter()
            .filter(new)
            .cloned()
            .collect())
    }

    /// The person has seen every machine of theirs. True when there was one they had not.
    pub fn know_machines(&self) -> Res<bool> {
        let now: BTreeSet<String> = self
            .machines_in_use()?
            .into_iter()
            .map(|m| m.id.clone())
            .collect();
        let known = self.known_machines()?;
        if known.as_ref() == Some(&now) {
            return Ok(false);
        }
        self.save_known_machines(&now)?;
        Ok(known.is_some())
    }

    pub fn know_machine(&self, id: &str) -> Res<()> {
        let mut known = self.known_machines()?.unwrap_or_default();
        known.insert(id.to_owned());
        self.save_known_machines(&known)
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
        let last = person.chains.len();
        // When the one known before is not among them, those before the last are not hers to vouch for.
        let since = if person.believed.is_empty() {
            last - 1
        } else {
            person.believed.start
        };
        person.believed = since..last;
        person.changed = false;
        person.verified = false;
        self.store.pin(name, &person.pin(false))?;
        self.store.clear_doubt(name, DOUBT_CHANGED)
    }

    pub fn set_verified(&mut self, name: &str, verified: bool) -> Res<()> {
        let person = self.people.get_mut(name).ok_or_else(|| not_in_chat(name))?;
        if person.changed {
            return Err(changed_key(name));
        }
        self.store.pin(name, &person.pin(verified))?;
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
        self.team = full.team;
        let team = serde_json::to_string(&self.team).map_err(crate::store::broken)?;
        self.store.set("team", &team)?;
        self.take_people(&full.people)?;
        let people = serde_json::to_string(&full.people).map_err(crate::store::broken)?;
        self.store.set(PEOPLE, &people)?;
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
        self.left = {
            let (chain, this) = (self.own()?, self.keys.id());
            let left = full.left.iter().filter_map(|signed| {
                let leave: Leave = signed.read().ok()?;
                let machine = chain.active(&leave.machine)?;
                signed.check(LEAVE_DOMAIN, &machine.sign_key).ok()?;
                (leave.person == self.me && leave.genesis == chain.genesis && leave.machine != this)
                    .then_some(leave.machine)
            });
            left.collect()
        };
        self.locked = full.locked;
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
        let (place, machine) = self
            .people
            .get(&batch.person)
            .and_then(|p| p.find(&batch.machine))
            .ok_or_else(|| ChatError::untrusted("given by a machine nobody has"))?;
        signed.check(KEY_DOMAIN, &machine.machine.sign_key)?;
        let genesis = self.people[&batch.person].chains[place].genesis.clone();
        let ring = self.rings.entry(batch.conversation.clone()).or_default();
        let mark = ring
            .marks
            .entry(batch.epoch)
            .or_insert_with(|| batch.mark.clone());
        if *mark != batch.mark {
            return Err(ChatError::untrusted("two keys for one epoch"));
        }
        // All of this is noted before the key is opened: with one that does not open, the next epoch is made.
        ring.by.entry(batch.epoch).or_default().insert((
            batch.person.clone(),
            genesis,
            batch.machine.clone(),
        ));
        let after = ring.after.entry(batch.epoch).or_insert(batch.after);
        *after = batch.after.min(*after);
        ring.given.entry(batch.epoch).or_default().extend(
            batch
                .grants
                .iter()
                .map(|g| (g.person.clone(), g.genesis.clone(), g.key_epoch)),
        );
        for (genesis, epoch, secret) in &self.secrets {
            if let Some(key) = batch.open(&self.me, genesis, *epoch, secret)? {
                ring.keys.insert(batch.epoch, key);
                break;
            }
        }
        Ok(())
    }

    /// Every key of a conversation this machine has.
    pub fn keys_of(&self, conversation: &str) -> Vec<KnownKey> {
        let Some(ring) = self.rings.get(conversation) else {
            return Vec::new();
        };
        ring.keys
            .iter()
            .map(|(epoch, key)| KnownKey {
                epoch: *epoch,
                key: key.clone(),
                after: ring.after.get(epoch).copied().unwrap_or(0),
            })
            .collect()
    }

    /// The chains of these people, all known and none changed.
    pub fn chains_of<'a>(&self, people: impl IntoIterator<Item = &'a String>) -> Res<Vec<&Chain>> {
        people
            .into_iter()
            .map(|name| {
                let shown = self.display_name(name);
                let person = self.people.get(name).ok_or_else(|| {
                    if self.refused.contains(name) {
                        ChatError::untrusted(format!(
                            "The chat server shows keys for {shown} that don't check. Nothing private is sent to them until it shows the real ones."
                        ))
                    } else {
                        not_in_chat(&shown)
                    }
                })?;
                if person.changed {
                    return Err(changed_key(&shown));
                }
                Ok(person.chain())
            })
            .collect()
    }

    fn on_team(&self, name: &str) -> bool {
        name == self.me || self.team.iter().any(|m| m.name == name && m.active)
    }

    /// Whom the key of a private conversation is given to: its members who are still on the team. An error says why
    /// nothing can be written now: a key changed, or such a key brought somebody in.
    pub fn readers(&self, conversation: &Conversation) -> Res<Vec<&Chain>> {
        let here: Vec<&String> = conversation
            .members
            .iter()
            .filter(|m| self.on_team(m))
            .collect();
        if conversation.kind == Kind::Direct
            && conversation.members.len() > 1
            && here.iter().all(|m| **m == self.me)
        {
            let mut others = conversation.members.iter().filter(|m| **m != self.me);
            return Err(ChatError::new(
                "NOT_ON_TEAM",
                match (others.next(), others.next()) {
                    (Some(one), None) => {
                        format!("{} is not on the team any more.", self.display_name(one))
                    }
                    _ => "Everyone else in this conversation left the team.".into(),
                },
            ));
        }
        let chains = self.chains_of(here.iter().copied())?;
        let trust = self.store.talk(&conversation.id)?.unwrap_or_default().trust;
        for name in here {
            let by = trust.by.get(name);
            let believed = by.is_some_and(|by| {
                !by.removed
                    && self
                        .people
                        .get(&by.person)
                        .is_some_and(|p| p.believes(&by.genesis))
            });
            if !believed {
                let who = by.map_or("Somebody".into(), |by| self.display_name(&by.person));
                let name = self.display_name(name);
                return Err(ChatError::new(
                    KEY_CHANGED,
                    if by.is_some_and(|by| by.removed) {
                        format!(
                            "{name} was added from a machine {who} had removed. Take {name} out, and add them again if they belong here."
                        )
                    } else {
                        format!(
                            "{who}'s security key changed, and the new one brought {name} in here. Check it with {who} before you write, or take {name} out."
                        )
                    },
                ));
            }
        }
        Ok(chains)
    }

    /// The key to write with now, or the number of the next one when a new key has to be made: somebody in it changed
    /// machines, or somebody who had it is no longer in, or who made it is not to be believed any more.
    pub fn current_key(&self, conversation: &Conversation) -> Res<Result<(u32, DataKey), u32>> {
        let wanted: BTreeSet<(String, String, u32)> = self
            .readers(conversation)?
            .into_iter()
            .map(|c| (c.person.clone(), c.genesis.clone(), c.key().epoch))
            .collect();
        let Some(ring) = self.rings.get(&conversation.id) else {
            return Ok(Err(1));
        };
        let Some(epoch) = ring.marks.keys().last().copied() else {
            return Ok(Err(1));
        };
        let out = self
            .store
            .talk(&conversation.id)?
            .map_or(0, |t| t.trust.out);
        let in_use = |(person, genesis, machine): &Signer| {
            conversation.members.contains(person)
                && self.people.get(person).is_some_and(|p| {
                    !p.changed
                        && p.chain().genesis == *genesis
                        && p.chain().active(machine).is_some()
                })
        };
        let fits = ring.given.get(&epoch) == Some(&wanted)
            && ring.after.get(&epoch).is_some_and(|after| *after >= out)
            && ring.by.get(&epoch).is_some_and(|by| by.iter().all(in_use));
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

pub fn not_in_chat(name: &str) -> ChatError {
    ChatError::new(
        "NOT_IN_CHAT",
        format!("{name} has not opened the chat yet. Private messages need them to open it once."),
    )
}

/// Nothing private is written until the person accepted a new key.
pub const KEY_CHANGED: &str = "KEY_CHANGED";

pub fn changed_key(name: &str) -> ChatError {
    ChatError::new(
        KEY_CHANGED,
        format!("{name}'s security key changed. Check it with them before you write in private."),
    )
}
