//! What each function does, without an engine: who calls is given, what must
//! be told to whom comes back.
//!
//! The server keeps signed texts and checks them; it never holds a key that
//! opens a private conversation. It works out who is in a conversation from
//! the same signed operations the clients read.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use iii_chat_protocol::api::{
    self, ASK_DOMAIN, ASK_TTL_MS, Append, Appended, Ask, CLOCK_SLACK_MS, Done, EntriesAnswer,
    EntriesGet, Event, FileChunk, FileDrop, FileGet, FilePut, FullState, KeysAdd, LEAVE_DOMAIN,
    Leave, MachineAsk, MachineDismiss, MachineLeave, Member, MuteSet, PersonCreate, PersonExtend,
    PersonGet, PersonGetAnswer, PersonRecord, ReadMark, StateAnswer, StateGet, Stored, Typing,
};
use iii_chat_protocol::chain::{Chain, PersonBox};
use iii_chat_protocol::conversation::{
    CHANGED_MEANWHILE, Conversation, KEY_DOMAIN, KeyBatch, Kind, Op,
};
use iii_chat_protocol::entry::{Body, Content, Entry, FILE_CHUNK, MAX_EMOJI, MAX_ENTRY};
use iii_chat_protocol::keys::MachineKind;
use iii_chat_protocol::people::{About, PeopleGet, PresenceSet, ProfileSet, StatusSet};
use iii_chat_protocol::{ChatError, PROTOCOL, Res, Signed, b64, check_id, unb64};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::people::{At, People};
use crate::store::{Store, broken};

/// Entries in one answer, and how much they may weigh together.
const PAGE: u32 = 500;
const PAGE_BYTES: usize = 2 * 1024 * 1024;

/// Who calls, as the door knows them.
#[derive(Debug, Clone)]
pub struct Caller {
    pub name: String,
    /// The machine of the chat this connection proved to be; none for a new one.
    pub machine: Option<String>,
    /// The machine as the team knows it, whatever keys it shows; none for the host's.
    pub door: Option<String>,
}

/// Something to tell every connected machine of these people.
#[derive(Debug, Clone)]
pub struct Push {
    pub to: BTreeSet<String>,
    /// What the whole team reads: also for a machine that waits to be let in.
    pub open: bool,
    pub event: Event,
}

struct Talk {
    conversation: Conversation,
    head: u64,
}

struct Inner {
    store: Store,
    version: u64,
    team: Vec<Member>,
    chains: BTreeMap<String, Vec<Chain>>,
    talks: BTreeMap<String, Talk>,
    people: People,
}

pub struct Service {
    inner: Mutex<Inner>,
    pub max_file_bytes: u64,
}

fn not_found() -> ChatError {
    ChatError::new(
        "NOT_FOUND",
        "There is no such conversation, or you are not in it.",
    )
}

fn args<T: DeserializeOwned>(payload: Value) -> Res<T> {
    serde_json::from_value(payload).map_err(|e| ChatError::invalid(e.to_string()))
}

fn older_than_this() -> ChatError {
    ChatError::new(
        "OTHER_VERSION",
        "The team's chat server is older than this. Update chat-server.",
    )
}

fn answer<T: Serialize>(value: T) -> Res<Value> {
    serde_json::to_value(value).map_err(broken)
}

impl Service {
    pub fn open(folder: &std::path::Path, max_file_bytes: u64) -> anyhow::Result<Self> {
        let store = Store::open(folder)?;
        let mut chains = BTreeMap::new();
        for (person, links) in store.chains()? {
            let read = Chain::read_all(&person, &links)?;
            chains.insert(person, read);
        }
        let talks = store
            .conversations()?
            .into_iter()
            .map(|(conversation, head)| (conversation.id.clone(), Talk { conversation, head }))
            .collect();
        Ok(Self {
            inner: Mutex::new(Inner {
                version: store.version()?,
                people: People::new(store.abouts()?),
                store,
                team: Vec::new(),
                chains,
                talks,
            }),
            max_file_bytes,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The team as the `identity` worker has it now. Tells everybody when it changed.
    pub fn set_team(&self, team: Vec<Member>) -> Res<Vec<Push>> {
        let mut inner = self.lock();
        if inner.team == team {
            return Ok(Vec::new());
        }
        inner.team = team;
        let everyone = inner.everyone();
        Ok(vec![inner.changed(everyone)?])
    }

    /// A machine proved which one of the chat it is.
    pub fn came_in(&self, caller: &Caller) -> Res<()> {
        match (&caller.door, &caller.machine) {
            (Some(door), Some(machine)) => self.lock().store.note_door(&caller.name, door, machine),
            _ => Ok(()),
        }
    }

    /// Whether this connection is told of what everybody on the team reads.
    pub fn hears_open(&self, caller: &Caller) -> bool {
        self.lock().may_look(caller).unwrap_or(false)
    }

    /// The signing key of a machine this person has in use.
    pub fn machine_key(&self, person: &str, machine: &str) -> Option<String> {
        let inner = self.lock();
        Some(inner.chain(person)?.active(machine)?.sign_key.clone())
    }

    /// `(people in the chat, conversations, messages, files)`.
    pub fn counts(&self) -> Res<(usize, usize, u64, u64)> {
        let inner = self.lock();
        let (messages, files) = inner.store.counts()?;
        Ok((inner.chains.len(), inner.talks.len(), messages, files))
    }

    /// Who came and went, and what people say of themselves, since the last time, for everybody on the team. `here`: the
    /// machines that are connected.
    pub fn people_news(&self, here: &BTreeSet<At>, now: i64) -> Res<Vec<Push>> {
        let mut inner = self.lock();
        let Inner {
            store,
            team,
            chains,
            people,
            ..
        } = &mut *inner;
        let on_team = |person: &str| team.iter().any(|m| m.name == person && m.active);
        people.keep(now, |person, machine| {
            let chain = chains.get(person).and_then(|c| c.last());
            chain.is_some_and(|c| c.active(machine).is_some())
                && here.contains(&(person.to_owned(), machine.to_owned()))
        });
        for (person, about) in people.over(now) {
            store.set_about(&person, &about)?;
        }
        let events = people.news(now, on_team);
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let to = inner.everyone();
        let push = |event| Push {
            to: to.clone(),
            open: false,
            event,
        };
        Ok(events.into_iter().map(push).collect())
    }

    pub fn call(
        &self,
        caller: &Caller,
        function_id: &str,
        payload: Value,
        now: i64,
    ) -> Res<(Value, Vec<Push>)> {
        let mut inner = self.lock();
        let me = &caller.name;
        // What a machine that is not in the chat yet may do. What it brings is signed by one that is.
        inner.not_refused(me, caller.door.as_deref())?;
        match function_id {
            api::PERSON_GET => return inner.person_get(me, args(payload)?),
            api::PERSON_CREATE => return inner.person_create(caller, args(payload)?),
            api::MACHINE_ASK => {
                return inner.machine_ask(me, caller.door.as_deref(), args(payload)?, now);
            }
            api::PERSON_EXTEND => return inner.person_extend(me, args(payload)?),
            _ => {}
        }
        let machine = caller
            .machine
            .as_deref()
            .filter(|machine| inner.in_use(me, machine));
        let Some(machine) = machine else {
            if inner.may_look(caller)? {
                match function_id {
                    api::STATE => return inner.glance(me, args(payload)?, now),
                    api::ENTRIES => {
                        let get: EntriesGet = args(payload)?;
                        inner.open_talk(&get.conversation)?;
                        return inner.entries(me, get);
                    }
                    api::FILE_GET => {
                        let get: FileGet = args(payload)?;
                        inner.open_talk(&get.conversation)?;
                        return inner.file_get(me, get);
                    }
                    _ => {}
                }
            }
            return Err(ChatError::new(
                "MACHINE_NOT_IN_USE",
                "This machine is not in the chat.",
            ));
        };
        match function_id {
            api::MACHINE_DISMISS => inner.machine_dismiss(me, args(payload)?),
            api::MACHINE_LEAVE => inner.machine_leave(me, machine, args(payload)?),
            api::STATE => inner.state(me, machine, args(payload)?, now),
            api::ENTRIES => inner.entries(me, args(payload)?),
            api::APPEND => inner.append(me, machine, args(payload)?, now),
            api::KEYS_ADD => inner.keys_add(me, machine, args(payload)?),
            api::READ => inner.read(me, args(payload)?),
            api::MUTE => inner.mute(me, args(payload)?),
            api::TYPING => inner.typing(me, args(payload)?),
            api::FILE_PUT => inner.file_put(me, args(payload)?, now, self.max_file_bytes),
            api::FILE_GET => inner.file_get(me, args(payload)?),
            api::FILE_DROP => inner.file_drop(me, args(payload)?),
            api::PRESENCE_SET => {
                let set: PresenceSet = args(payload)?;
                inner.people.at_machine(me, machine, set.active, now);
                Ok((answer(Done { ok: true })?, Vec::new()))
            }
            api::PRESENCE_GET => {
                args::<PeopleGet>(payload)?;
                let people = inner.people.now(now, |person| inner.on_team(person));
                Ok((answer(people)?, Vec::new()))
            }
            api::PERSON_SET_STATUS => {
                let set: StatusSet = args(payload)?;
                set.status.as_ref().map(|s| s.check()).transpose()?;
                inner.say(me, now, |about| about.status = set.status)
            }
            api::PERSON_SET_PROFILE => {
                let set: ProfileSet = args(payload)?;
                set.check()?;
                inner.say(me, now, |about| {
                    about.title = set.title.unwrap_or(std::mem::take(&mut about.title));
                    about.zone = set.zone.unwrap_or(std::mem::take(&mut about.zone));
                    about.paused_until = set.paused_until.or(about.paused_until);
                })
            }
            _ => Err(ChatError::new(
                "NOT_ALLOWED",
                format!("{function_id} is not a function for members."),
            )),
        }
    }
}

type Outcome = Res<(Value, Vec<Push>)>;

impl Inner {
    fn chain(&self, person: &str) -> Option<&Chain> {
        self.chains.get(person)?.last()
    }

    fn everyone(&self) -> BTreeSet<String> {
        self.team.iter().map(|m| m.name.clone()).collect()
    }

    fn on_team(&self, person: &str) -> bool {
        self.team.iter().any(|m| m.name == person && m.active)
    }

    /// The version moves, and these people are told to read the state again.
    fn changed(&mut self, to: BTreeSet<String>) -> Res<Push> {
        let version = self.version + 1;
        self.store.set_version(version)?;
        self.version = version;
        Ok(Push {
            to,
            open: true,
            event: Event::State { version },
        })
    }

    fn only(person: &str) -> BTreeSet<String> {
        BTreeSet::from([person.to_owned()])
    }

    fn readers(&self, conversation: &Conversation) -> BTreeSet<String> {
        if conversation.kind == Kind::Open {
            self.everyone()
        } else {
            conversation.members.clone()
        }
    }

    fn in_use(&self, person: &str, machine: &str) -> bool {
        self.chain(person)
            .is_some_and(|c| c.active(machine).is_some())
    }

    /// Whether a machine that is not in the chat reads the open channels: a new one of somebody who is in it, while
    /// it waits to be let in. Not one that was in and was taken out, whatever keys it shows now: its place on the team
    /// tells, so without one it reads nothing.
    fn may_look(&self, caller: &Caller) -> Res<bool> {
        let Some(door) = &caller.door else {
            return Ok(false);
        };
        let me = caller.name.as_str();
        if self.chain(me).is_none()
            || self.taken_out(me, door)?
            || self.store.is_refused(me, door)?
        {
            return Ok(false);
        }
        // A machine taken out before this server noted places could be behind any that is new to it.
        Ok(!self.store.came_by(me, door)?.is_empty() || self.all_placed(me)?)
    }

    /// Whether the machines that came in by this place on the team are out of the chat, and not all because they left.
    fn taken_out(&self, person: &str, door: &str) -> Res<bool> {
        let before = self.store.came_by(person, door)?;
        Ok(before.iter().any(|(_, left)| !left)
            && !before.iter().any(|(m, _)| self.in_use(person, m)))
    }

    /// Whether it is known where every machine of the person that is out of the chat had come in.
    fn all_placed(&self, person: &str) -> Res<bool> {
        for state in self
            .chains
            .get(person)
            .into_iter()
            .flatten()
            .flat_map(|c| &c.machines)
        {
            let machine = &state.machine;
            if machine.kind == MachineKind::Machine
                && !self.in_use(person, &machine.id)
                && !self.store.is_placed(person, &machine.id)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Kept and shown to the team, without what is over. Others are told by [`Service::people_news`].
    fn say(&mut self, me: &str, now: i64, change: impl FnOnce(&mut About)) -> Outcome {
        let mut about = self.people.about(me);
        change(&mut about);
        let about = about.at(now);
        self.store.set_about(me, &about)?;
        self.people.say(me, about);
        Ok((answer(Done { ok: true })?, Vec::new()))
    }

    fn open_talk(&self, id: &str) -> Res<()> {
        let talk = self.talks.get(id);
        talk.filter(|talk| talk.conversation.kind == Kind::Open)
            .map(drop)
            .ok_or_else(not_found)
    }

    fn talk(&self, person: &str, id: &str) -> Res<&Talk> {
        self.talks
            .get(id)
            .filter(|talk| talk.conversation.may_read(person))
            .ok_or_else(not_found)
    }

    /* people and machines */

    fn record(&self, person: &str) -> Res<Option<PersonRecord>> {
        Ok(self
            .store
            .chains()?
            .remove(person)
            .map(|chains| PersonRecord {
                person: person.to_owned(),
                chains,
            }))
    }

    /// Whom the person turned away with "Not mine" does not start over in their name, nor ask once more.
    fn not_refused(&self, me: &str, machine: Option<&str>) -> Res<()> {
        let refused = machine.map(|machine| self.store.is_refused(me, machine));
        if refused.transpose()? == Some(true) {
            return Err(ChatError::new(
                "MACHINE_REFUSED",
                "This machine was turned away from another machine of this person.",
            ));
        }
        Ok(())
    }

    fn person_get(&self, me: &str, get: PersonGet) -> Outcome {
        self.not_refused(me, get.machine.as_deref())?;
        let record = self.record(me)?;
        let boxes = match (&record, &get.machine) {
            (Some(record), Some(machine)) => {
                self.store.boxes(me, record.chains.len() - 1, machine)?
            }
            _ => Vec::new(),
        };
        Ok((answer(PersonGetAnswer { record, boxes })?, Vec::new()))
    }

    fn check_boxes(chain: &Chain, boxes: &[PersonBox], held: impl Fn(&str) -> bool) -> Res<()> {
        let current = chain.key().epoch;
        for sealed in boxes {
            if chain.active(&sealed.machine_id).is_none()
                || sealed.epoch == 0
                || sealed.epoch > current
                || sealed.sealed.len() > 512
            {
                return Err(ChatError::invalid(
                    "a key is sealed to a machine not in use",
                ));
            }
        }
        // Without this one a machine would be in the chat and read nothing.
        let missing = chain.actives().any(|machine| {
            !held(&machine.id)
                && !boxes
                    .iter()
                    .any(|b| b.epoch == current && b.machine_id == machine.id)
        });
        if missing {
            return Err(ChatError::invalid("every machine gets the person's key"));
        }
        Ok(())
    }

    fn person_create(&mut self, caller: &Caller, create: PersonCreate) -> Outcome {
        let me = caller.name.as_str();
        let door = caller.door.as_deref();
        let chain = Chain::read(me, &create.links)?;
        if chain.len != 2 || !chain.machines.iter().any(|m| m.confirmed) {
            return Err(ChatError::invalid(
                "a chain begins with a confirmed recovery code",
            ));
        }
        let before = self.chains.get(me).map_or(0, Vec::len);
        if before > 0 && !create.start_over {
            return Err(ChatError::new(
                "ALREADY_IN_CHAT",
                "You are in the chat already, from another machine.",
            ));
        }
        // Or whoever holds a lost machine would put the person out of their own chat.
        if let Some(door) = door
            && self.taken_out(me, door)?
        {
            return Err(ChatError::new(
                "MACHINE_REMOVED",
                "This machine was taken out of your chat, so it cannot start over in your name. Let it in from another machine of yours, or use your recovery code.",
            ));
        }
        if self
            .chains
            .get(me)
            .is_some_and(|chains| chains.iter().any(|c| c.genesis == chain.genesis))
        {
            return Err(ChatError::invalid("this chain was used before"));
        }
        if chain.before.as_ref() != self.chain(me).map(|c| &c.head) {
            return Err(ChatError::new(
                CHANGED_MEANWHILE,
                "Your machines changed meanwhile. Try again.",
            ));
        }
        Self::check_boxes(&chain, &create.boxes, |_| false)?;
        self.store.atomic(|store| {
            for (seq, link) in create.links.iter().enumerate() {
                store.add_link(me, before, seq, link)?;
            }
            for sealed in &create.boxes {
                store.add_box(me, before, sealed)?;
            }
            // Who starts over asked to be let in before, and does not need it any more.
            for machine in chain.machines.iter().map(|m| &m.machine) {
                if let Some(door) = door.filter(|_| machine.kind == MachineKind::Machine) {
                    store.note_door(me, door, &machine.id)?;
                }
                store.drop_ask(me, &machine.id)?;
            }
            Ok(())
        })?;
        self.chains.entry(me.to_owned()).or_default().push(chain);
        let everyone = self.everyone();
        let push = self.changed(everyone)?;
        Ok((answer(Done { ok: true })?, vec![push]))
    }

    fn person_extend(&mut self, me: &str, extend: PersonExtend) -> Outcome {
        let index = self.chains.get(me).map_or(0, Vec::len);
        let mut chain = self
            .chain(me)
            .cloned()
            .ok_or_else(|| ChatError::new("NOT_FOUND", "You are not in the chat yet."))?;
        if extend.links.is_empty() || extend.links.len() > 20 {
            return Err(ChatError::invalid("nothing to add"));
        }
        let first = chain.len as usize;
        let epoch = chain.key().epoch;
        for link in &extend.links {
            chain.push(link).map_err(|e| {
                if e.code == "UNTRUSTED" {
                    ChatError::new(
                        CHANGED_MEANWHILE,
                        "Your machines changed meanwhile. Try again.",
                    )
                } else {
                    e
                }
            })?;
        }
        let known: Vec<String> = if chain.key().epoch == epoch {
            let before = self.chain(me).expect("it was there");
            before.actives().map(|m| m.id.clone()).collect()
        } else {
            Vec::new()
        };
        Self::check_boxes(&chain, &extend.boxes, |id| known.iter().any(|k| k == id))?;
        self.store.atomic(|store| {
            for (n, link) in extend.links.iter().enumerate() {
                store.add_link(me, index - 1, first + n, link)?;
            }
            for sealed in &extend.boxes {
                store.add_box(me, index - 1, sealed)?;
            }
            for machine in chain.machines.iter().map(|m| &m.machine) {
                // It may be taken out again before it says that it is in.
                store.note_door_asked(me, &machine.id)?;
                store.drop_ask(me, &machine.id)?;
            }
            Ok(())
        })?;
        *self
            .chains
            .get_mut(me)
            .and_then(|c| c.last_mut())
            .expect("it was there") = chain;
        let everyone = self.everyone();
        let push = self.changed(everyone)?;
        Ok((answer(Done { ok: true })?, vec![push]))
    }

    fn machine_ask(
        &mut self,
        me: &str,
        door: Option<&str>,
        request: MachineAsk,
        now: i64,
    ) -> Outcome {
        let ask: Ask = request.ask.read()?;
        ask.machine.check()?;
        request.ask.check(ASK_DOMAIN, &ask.machine.sign_key)?;
        if ask.person != me {
            return Err(ChatError::untrusted("this machine asks for another person"));
        }
        if (now - ask.at).abs() > CLOCK_SLACK_MS {
            return Err(ChatError::new(
                "CLOCK_OFF",
                "This machine's clock is more than 10 minutes off. Set it and try again.",
            ));
        }
        let chain = self
            .chain(me)
            .ok_or_else(|| ChatError::new("NOT_FOUND", "You are not in the chat yet."))?;
        if let Some(state) = chain.machine(&ask.machine.id) {
            if state.removed_at.is_some() {
                return Err(ChatError::new(
                    "MACHINE_REMOVED",
                    "This machine was removed.",
                ));
            }
            return Ok((answer(Done { ok: true })?, Vec::new()));
        }
        let waiting = self.store.asks(me, now - ASK_TTL_MS)?;
        let known = waiting.iter().any(|w| {
            w.read::<Ask>()
                .is_ok_and(|w| w.machine.id == ask.machine.id)
        });
        if !known && waiting.len() >= 10 {
            return Err(ChatError::invalid("too many machines are waiting"));
        }
        self.store
            .add_ask(me, &ask.machine.id, door, now, &request.ask)?;
        let push = if known {
            Vec::new()
        } else {
            vec![self.changed(Self::only(me))?]
        };
        Ok((answer(Done { ok: true })?, push))
    }

    fn machine_dismiss(&mut self, me: &str, dismiss: MachineDismiss) -> Outcome {
        let turned_away = self.store.atomic(|store| {
            store.refuse(me, &dismiss.machine)?;
            store.drop_ask(me, &dismiss.machine)
        })?;
        let push = if turned_away {
            vec![self.changed(Self::only(me))?]
        } else {
            Vec::new()
        };
        Ok((answer(Done { ok: true })?, push))
    }

    fn machine_leave(&mut self, me: &str, machine: &str, request: MachineLeave) -> Outcome {
        let leave: Leave = request.leave.read()?;
        let chain = self.chain(me).filter(|c| c.genesis == leave.genesis);
        let key = chain.and_then(|c| Some(c.active(machine)?.sign_key.clone()));
        let key = key.filter(|_| leave.person == me && leave.machine == machine);
        let key = key.ok_or_else(|| ChatError::untrusted("a machine speaks for itself"))?;
        request.leave.check(LEAVE_DOMAIN, &key)?;
        self.store.add_leave(me, machine, &request.leave)?;
        let push = self.changed(Self::only(me))?;
        Ok((answer(Done { ok: true })?, vec![push]))
    }

    /* reading */

    fn people(&self) -> Res<Vec<PersonRecord>> {
        let chains = self.store.chains()?.into_iter();
        Ok(chains
            .map(|(person, chains)| PersonRecord { person, chains })
            .collect())
    }

    /// The state for a machine that waits to be let in. Of the person's private conversations it learns how many there
    /// are, and not with whom.
    fn glance(&self, me: &str, get: StateGet, now: i64) -> Outcome {
        let is_open = |id: &String| self.open_talk(id).is_ok();
        let talks = || self.talks.values();
        let heads = talks()
            .filter(|t| t.conversation.kind == Kind::Open)
            .map(|t| (t.conversation.id.clone(), t.head))
            .collect();
        let locked = talks()
            .map(|t| &t.conversation)
            .filter(|c| c.kind.sealed() && !c.archived && c.may_read(me))
            .count();
        let full = if get.known == Some(self.version) {
            None
        } else {
            let mut reads = self.store.reads(me)?;
            reads.retain(|id, _| is_open(id));
            let mut threads = self.store.threads_read(me)?;
            threads.retain(|read| is_open(&read.conversation));
            let mut muted = self.store.mutes(me)?;
            muted.retain(is_open);
            Some(FullState {
                team: self.team.clone(),
                people: self.people()?,
                reads,
                threads,
                muted,
                locked: Some(locked as u32),
                ..FullState::default()
            })
        };
        let state = StateAnswer {
            version: self.version,
            now,
            heads,
            full,
        };
        Ok((answer(state)?, Vec::new()))
    }

    fn state(&self, me: &str, machine: &str, get: StateGet, now: i64) -> Outcome {
        let heads = self
            .talks
            .values()
            .filter(|t| t.conversation.may_read(me))
            .map(|t| (t.conversation.id.clone(), t.head))
            .collect();
        let full = if get.known == Some(self.version) {
            None
        } else {
            let chain = self.chains.get(me).map_or(0, Vec::len) - 1;
            Some(FullState {
                team: self.team.clone(),
                people: self.people()?,
                keys: self
                    .store
                    .batches(get.keys_after)?
                    .into_iter()
                    .filter(|(conversation, _)| self.talk(me, conversation).is_ok())
                    .map(|(_, keys)| keys)
                    .collect(),
                reads: self.store.reads(me)?,
                threads: self.store.threads_read(me)?,
                muted: self.store.mutes(me)?,
                asks: self.store.asks(me, now - ASK_TTL_MS)?,
                left: self
                    .store
                    .leaves(me)?
                    .into_iter()
                    .filter(|(gone, _)| self.chain(me).is_some_and(|c| c.active(gone).is_some()))
                    .map(|(_, leave)| leave)
                    .collect(),
                boxes: self.store.boxes(me, chain, machine)?,
                locked: None,
            })
        };
        let state = StateAnswer {
            version: self.version,
            now,
            heads,
            full,
        };
        Ok((answer(state)?, Vec::new()))
    }

    fn entries(&self, me: &str, get: EntriesGet) -> Outcome {
        let head = self.talk(me, &get.conversation)?.head;
        let limit = get.limit.unwrap_or(PAGE).clamp(1, PAGE);
        let mut entries = self.store.entries(&get.conversation, get.after, limit)?;
        let mut weight = 0;
        let fits = entries
            .iter()
            .take_while(|entry| {
                weight += entry.signed.as_ref().map_or(0, |s| s.payload.len());
                weight <= PAGE_BYTES
            })
            .count();
        entries.truncate(fits.max(1));
        Ok((answer(EntriesAnswer { entries, head })?, Vec::new()))
    }

    /* writing */

    fn append(&mut self, me: &str, machine: &str, append: Append, now: i64) -> Outcome {
        if append.entry.payload.len() > MAX_ENTRY {
            return Err(ChatError::invalid("this entry is too large"));
        }
        let sign_key = self
            .chain(me)
            .and_then(|c| c.active(machine))
            .map(|m| m.sign_key.clone())
            .expect("the caller's machine is in use");
        let entry = Entry::check(&append.entry, &sign_key)?;
        if entry.person != me || entry.machine != machine {
            return Err(ChatError::untrusted("this entry is of another machine"));
        }
        if entry.at > now + CLOCK_SLACK_MS {
            return Err(ChatError::new(
                "CLOCK_OFF",
                "This machine's clock is ahead. Set it and try again.",
            ));
        }
        if let Some((seq, at, person, _)) = self.store.entry(&entry.conversation, &entry.id)? {
            if person != me {
                return Err(ChatError::invalid("this id is taken"));
            }
            return Ok((answer(Appended { seq, at })?, Vec::new()));
        }
        // Everywhere: a machine that reads that other conversation later would take one for the other.
        if self.store.has_entry(&entry.id)? {
            return Err(ChatError::invalid("this id is taken"));
        }

        let batches = append
            .keys
            .iter()
            .map(|signed| self.batch(me, machine, signed))
            .collect::<Res<Vec<_>>>()?;
        if !batches.is_empty() && !matches!(entry.body, Body::Op { .. }) {
            return Err(ChatError::invalid(
                "keys come with a change of the conversation",
            ));
        }

        let mut erased = None;
        // The emoji it changes, and the picture that nobody needs then.
        let mut emoji = None;
        let mut told = BTreeSet::new();
        let conversation = match &entry.body {
            Body::Op { change, .. } => {
                let next = self.after(me, &entry, change, &append.entry)?;
                self.check_op_keys(&next, change, &batches)?;
                // Whoever is taken out is told as well.
                if let Some(talk) = self.talks.get(&next.id) {
                    told.extend(self.readers(&talk.conversation));
                }
                told.extend(self.readers(&next));
                Some(next)
            }
            body => {
                let talk = self.talk(me, &entry.conversation)?;
                let conversation = &talk.conversation;
                if !conversation.members.contains(me) {
                    return Err(ChatError::new(
                        "NOT_ALLOWED",
                        "Join the channel to write in it.",
                    ));
                }
                if conversation.archived {
                    return Err(ChatError::new("NOT_ALLOWED", "This channel is archived."));
                }
                match body {
                    // A kind this server does not know is kept as it was signed, for who knows it.
                    Body::Open { content } if conversation.kind == Kind::Open => {
                        // A part that is not well made, or that a later version wrote, is for its readers to leave
                        // out: the entry is kept as it was signed, and its words are not lost.
                        let mut content = content.clone();
                        content.tidy();
                        content.check()?;
                        content.fits(conversation)?;
                        if let Content::Emoji { name, file } = &content {
                            let file = file.as_ref().map(|f| f.id.clone());
                            let had = self.check_emoji(me, name, file.is_some())?;
                            emoji = Some((name.clone(), file, had));
                        }
                    }
                    Body::Open { .. } => {
                        return Err(ChatError::invalid(
                            "this conversation takes only encrypted text",
                        ));
                    }
                    Body::Sealed { epoch, .. } if conversation.kind.sealed() => {
                        let latest = self.store.epochs(&conversation.id)?.into_keys().last();
                        if latest != Some(*epoch) {
                            return Err(ChatError::new(
                                "KEY_OLD",
                                "The conversation has a newer key.",
                            ));
                        }
                    }
                    Body::Sealed { .. } => {
                        return Err(ChatError::invalid(
                            "an open channel takes no encrypted text",
                        ));
                    }
                    Body::Delete {
                        target,
                        edits,
                        files,
                    } => {
                        let (seq, _, person, is_op) =
                            self.store.entry(&conversation.id, target)?.ok_or_else(|| {
                                ChatError::new("NOT_FOUND", "There is no such message.")
                            })?;
                        if person != me || is_op {
                            return Err(ChatError::new(
                                "NOT_ALLOWED",
                                "Only who wrote a message deletes it.",
                            ));
                        }
                        let mut gone = vec![seq];
                        for edit in edits {
                            match self.store.entry(&conversation.id, edit)? {
                                Some((seq, _, person, false)) if person == me => gone.push(seq),
                                _ => {}
                            }
                        }
                        erased = Some((gone, files.clone()));
                    }
                    Body::Unknown => return Err(older_than_this()),
                    Body::Op { .. } => unreachable!("handled above"),
                }
                None
            }
        };

        let head = self.talks.get(&entry.conversation).map_or(0, |t| t.head) + 1;
        let stored = Stored {
            conversation: entry.conversation.clone(),
            seq: head,
            at: now,
            signed: Some(append.entry),
            id: None,
        };
        let is_op = conversation.is_some();
        let talk = match conversation {
            Some(conversation) => conversation,
            None => self.talks[&entry.conversation].conversation.clone(),
        };
        self.store.atomic(|store| {
            store.add_entry(&stored, &entry.id, me, is_op)?;
            store.save_conversation(&talk, head)?;
            for (batch, signed) in batches.iter().zip(&append.keys) {
                store.add_batch(batch, signed)?;
            }
            for seq in erased.iter().flat_map(|(gone, _)| gone) {
                store.erase(&talk.id, *seq)?;
            }
            if let Some((name, file, _)) = &emoji {
                store.set_emoji(name, me, file.as_deref())?;
            }
            Ok(())
        })?;
        if erased.is_some() {
            self.store.scrub()?;
        }
        for id in erased.iter().flat_map(|(_, files)| files) {
            let of_this = self
                .store
                .file(id)?
                .is_some_and(|(conversation, person, _)| conversation == talk.id && person == me);
            if of_this {
                self.store.drop_file(id)?;
            }
        }

        if let Some((_, file, Some((person, old)))) = emoji
            && file.as_ref() != Some(&old)
            && self
                .store
                .file(&old)?
                .is_some_and(|(of, by, _)| of == talk.id && by == person)
        {
            self.store.drop_file(&old)?;
        }

        let readers = self.readers(&talk);
        let open = talk.kind == Kind::Open;
        self.talks.insert(
            talk.id.clone(),
            Talk {
                conversation: talk,
                head,
            },
        );
        let appended = Appended { seq: head, at: now };
        let mut pushes = Vec::new();
        if is_op {
            pushes.push(self.changed(told)?);
        }
        pushes.push(Push {
            to: readers,
            open,
            event: Event::Entry { entry: stored },
        });
        Ok((answer(appended)?, pushes))
    }

    /// An emoji of the team is of who added it: they or an admin replace it or take it away. Answers who has it now, and
    /// its picture.
    fn check_emoji(&self, me: &str, name: &str, adds: bool) -> Res<Option<(String, String)>> {
        let Some(had) = self.store.emoji(name)? else {
            if adds && self.store.emoji_count()? >= MAX_EMOJI {
                return Err(ChatError::new(
                    "TOO_MANY",
                    format!("The team has {MAX_EMOJI} emoji already. Take one away first."),
                ));
            }
            return Ok(None);
        };
        let admin = self.team.iter().any(|m| m.name == me && m.admin);
        if had.0 == me || admin {
            Ok(Some(had))
        } else if adds {
            Err(ChatError::new(
                "NAME_TAKEN",
                format!("There is an emoji :{name}: already."),
            ))
        } else {
            Err(ChatError::new(
                "NOT_ALLOWED",
                "Only who added an emoji, or an admin, takes it away.",
            ))
        }
    }

    /// The conversation once `change` is done, or why it is not.
    fn after(&self, me: &str, entry: &Entry, change: &Op, signed: &Signed) -> Res<Conversation> {
        // Who may read and write follows from the changes, so one it can not check is not taken.
        if *change == Op::Unknown {
            return Err(older_than_this());
        }
        let taken = |name: &str| {
            self.talks.values().any(|t| {
                // Of a private channel nobody hears, not even that there is one of this name.
                t.conversation.kind == Kind::Open
                    && t.conversation.id != entry.conversation
                    && t.conversation.name == name
            })
        };
        let named = match change {
            Op::Create { name, .. } | Op::Rename { name } => Some(name),
            _ => None,
        };
        if let Some(name) = named.filter(|n| !n.is_empty() && taken(n)) {
            return Err(ChatError::new(
                "NAME_TAKEN",
                format!("There is a channel named {name} already."),
            ));
        }
        let newcomers: &[String] = match change {
            Op::Create { members, .. } => members,
            Op::Add { people } => people,
            _ => &[],
        };
        if let Some(stranger) = newcomers.iter().find(|p| !self.on_team(p)) {
            return Err(ChatError::new(
                "NOT_ON_TEAM",
                format!("{stranger} is not on the team."),
            ));
        }
        if let Op::Create { main, .. } = change {
            if self.talks.contains_key(&entry.conversation) {
                return Err(ChatError::new(
                    "EXISTS",
                    "This conversation exists already.",
                ));
            }
            if *main && self.talks.values().any(|t| t.conversation.main) {
                return Err(ChatError::new(
                    "EXISTS",
                    "There is a channel for everyone already.",
                ));
            }
            let next = Conversation::follow(None, entry, signed)?;
            next.tells_nothing(change)?;
            return Ok(next);
        }
        let before = &self.talk(me, &entry.conversation)?.conversation;
        before.tells_nothing(change)?;
        Conversation::follow(Some(before), entry, signed)
    }

    /// A private conversation begins with a key for each member, and who comes in gets the one in use. They get the ones
    /// before it, too, as far as who adds them has them.
    fn check_op_keys(&self, next: &Conversation, change: &Op, batches: &[KeyBatch]) -> Res<()> {
        let (epochs, newcomers): (Vec<u32>, &[String]) = match change {
            Op::Create { members, .. } => (vec![1], members),
            Op::Add { people } => (self.store.epochs(&next.id)?.into_keys().collect(), people),
            _ if batches.is_empty() => return Ok(()),
            _ => return Err(ChatError::invalid("this change brings no keys")),
        };
        if !next.kind.sealed() {
            return if batches.is_empty() {
                Ok(())
            } else {
                Err(ChatError::invalid("an open channel has no key"))
            };
        }
        for batch in batches {
            self.check_batch(next, batch, &epochs)?;
        }
        if let Some(epoch) = epochs.last() {
            for person in newcomers {
                let given = batches
                    .iter()
                    .any(|b| b.epoch == *epoch && b.grants.iter().any(|g| g.person == *person));
                if !given {
                    return Err(ChatError::new(
                        "NOT_IN_CHAT",
                        format!(
                            "{person} has not opened the chat yet, so there is no key to give them."
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// A batch signed by this machine.
    fn batch(&self, me: &str, machine: &str, signed: &Signed) -> Res<KeyBatch> {
        let key = self
            .chain(me)
            .and_then(|c| c.active(machine))
            .map(|m| m.sign_key.clone())
            .expect("the caller's machine is in use");
        signed.check(KEY_DOMAIN, &key)?;
        let batch: KeyBatch = signed.read()?;
        if batch.v != PROTOCOL || batch.person != me || batch.machine != machine {
            return Err(ChatError::untrusted("these keys are of another machine"));
        }
        Ok(batch)
    }

    fn check_batch(&self, to: &Conversation, batch: &KeyBatch, epochs: &[u32]) -> Res<()> {
        let head = self.talks.get(&to.id).map_or(0, |t| t.head);
        if batch.conversation != to.id
            || batch.grants.is_empty()
            || !epochs.contains(&batch.epoch)
            || batch.after > head
        {
            return Err(ChatError::invalid(
                "these keys are not of this conversation",
            ));
        }
        let known = self.store.epochs(&to.id)?;
        if known
            .get(&batch.epoch)
            .is_some_and(|mark| *mark != batch.mark)
        {
            return Err(ChatError::new(
                "KEY_EXISTS",
                "This epoch has another key already.",
            ));
        }
        for grant in &batch.grants {
            let current = self.chain(&grant.person);
            if !to.members.contains(&grant.person)
                || current
                    .is_none_or(|c| c.genesis != grant.genesis || c.key().epoch != grant.key_epoch)
            {
                return Err(ChatError::new(
                    CHANGED_MEANWHILE,
                    "The people or their machines changed meanwhile. Try again.",
                ));
            }
        }
        Ok(())
    }

    fn keys_add(&mut self, me: &str, machine: &str, add: KeysAdd) -> Outcome {
        let mut told = BTreeSet::new();
        let mut batches = Vec::new();
        for signed in &add.keys {
            let batch = self.batch(me, machine, signed)?;
            let conversation = &self.talk(me, &batch.conversation)?.conversation;
            if !conversation.kind.sealed() {
                return Err(ChatError::invalid("an open channel has no key"));
            }
            let latest = self
                .store
                .epochs(&conversation.id)?
                .into_keys()
                .last()
                .unwrap_or(0);
            let allowed: Vec<u32> = (1..=latest + 1).collect();
            self.check_batch(conversation, &batch, &allowed)?;
            told.extend(batch.grants.iter().map(|g| g.person.clone()));
            batches.push(batch);
        }
        self.store.atomic(|store| {
            for (batch, signed) in batches.iter().zip(&add.keys) {
                store.add_batch(batch, signed)?;
            }
            Ok(())
        })?;
        let push = self.changed(told)?;
        Ok((answer(Done { ok: true })?, vec![push]))
    }

    fn read(&mut self, me: &str, mut mark: ReadMark) -> Outcome {
        mark.seq = mark.seq.min(self.talk(me, &mark.conversation)?.head);
        mark.thread.as_deref().map(check_id).transpose()?;
        let pushes = if self.store.mark_read(me, &mark)? {
            vec![Push {
                to: Self::only(me),
                open: false,
                event: Event::Read {
                    conversation: mark.conversation,
                    thread: mark.thread,
                    seq: mark.seq,
                },
            }]
        } else {
            Vec::new()
        };
        Ok((answer(Done { ok: true })?, pushes))
    }

    fn mute(&mut self, me: &str, mute: MuteSet) -> Outcome {
        self.talk(me, &mute.conversation)?;
        let pushes = if self.store.set_mute(me, &mute.conversation, mute.muted)? {
            vec![self.changed(Self::only(me))?]
        } else {
            Vec::new()
        };
        Ok((answer(Done { ok: true })?, pushes))
    }

    fn typing(&self, me: &str, typing: Typing) -> Outcome {
        let mut to = self
            .talk(me, &typing.conversation)?
            .conversation
            .members
            .clone();
        if !to.remove(me) {
            return Err(not_found());
        }
        let push = Push {
            to,
            open: false,
            event: Event::Typing {
                conversation: typing.conversation,
                thread: typing.thread,
                person: me.to_owned(),
            },
        };
        Ok((answer(Done { ok: true })?, vec![push]))
    }

    /* files */

    fn file_put(&mut self, me: &str, put: FilePut, now: i64, max: u64) -> Outcome {
        check_id(&put.id)?;
        let conversation = &self.talk(me, &put.conversation)?.conversation;
        if !conversation.members.contains(me) {
            return Err(ChatError::new(
                "NOT_ALLOWED",
                "Join the channel to write in it.",
            ));
        }
        let data = unb64(&put.data)?;
        // An encrypted chunk carries its nonce and its check.
        let chunk = FILE_CHUNK + 64;
        let most = max.div_ceil(FILE_CHUNK as u64).max(1);
        if put.total == 0
            || put.index >= put.total
            || u64::from(put.total) > most
            || data.len() > chunk
        {
            return Err(ChatError::new(
                "FILE_TOO_LARGE",
                format!("A file has at most {} MB.", max / (1024 * 1024)),
            ));
        }
        match self.store.file(&put.id)? {
            Some((conversation, person, total)) => {
                if conversation != put.conversation || person != me || total != put.total {
                    return Err(ChatError::invalid("this id is of another file"));
                }
            }
            None => self
                .store
                .add_file(&put.id, &put.conversation, me, put.total, now)?,
        }
        self.store.write_chunk(&put.id, put.index, &data)?;
        Ok((answer(Done { ok: true })?, Vec::new()))
    }

    /// One that is not there any more is as good as dropped.
    fn file_drop(&self, me: &str, drop: FileDrop) -> Outcome {
        check_id(&drop.id)?;
        if let Some((conversation, person, _)) = self.store.file(&drop.id)? {
            if conversation != drop.conversation || person != me {
                return Err(ChatError::new(
                    "NOT_ALLOWED",
                    "Only who put a file here takes it away.",
                ));
            }
            if self.store.names(&conversation, &drop.id)? {
                return Err(ChatError::new("FILE_IN_USE", "A message has this file."));
            }
            self.store.drop_file(&drop.id)?;
        }
        Ok((answer(Done { ok: true })?, Vec::new()))
    }

    fn file_get(&self, me: &str, get: FileGet) -> Outcome {
        check_id(&get.id)?;
        self.talk(me, &get.conversation)?;
        let gone = || ChatError::new("FILE_GONE", "This file was deleted.");
        let (conversation, _, total) = self.store.file(&get.id)?.ok_or_else(gone)?;
        if conversation != get.conversation {
            return Err(gone());
        }
        let data = self
            .store
            .read_chunk(&get.id, get.index)?
            .ok_or_else(gone)?;
        let chunk = FileChunk {
            total,
            data: b64(&data),
        };
        Ok((answer(chunk)?, Vec::new()))
    }
}
