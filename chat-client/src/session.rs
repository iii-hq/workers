//! One team's chat on this machine: comes in, keeps up with the server, and
//! does what the person asks.
//!
//! What a person writes goes to the outbox first and leaves from there, so it
//! is not lost when the connection is. Everything else needs the server and
//! says so when it is away.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use iii_chat_protocol::api::{
    APPEND, ASK_DOMAIN, Append, Appended, Ask, ENTRIES, EntriesAnswer, EntriesGet, Event,
    FILE_DROP, FILE_GET, FILE_PUT, FileChunk, FileDrop, FileGet, FilePut, KEYS_ADD, KeysAdd,
    LEAVE_DOMAIN, Leave, MACHINE_ASK, MACHINE_DISMISS, MACHINE_LEAVE, MUTE, MachineAsk,
    MachineDismiss, MachineLeave, MuteSet, PERSON_CREATE, PERSON_EXTEND, PERSON_GET, PersonCreate,
    PersonExtend, PersonGet, PersonGetAnswer, READ, STATE, StateAnswer, StateGet, Stored, TYPING,
    ThreadRead, Typing, UNKNOWN,
};
use iii_chat_protocol::chain::{self, Chain, LinkBody, PersonBox, PersonKey};
use iii_chat_protocol::conversation::{
    CHANGED_MEANWHILE, Conversation, EpochKey, KeyBatch, Kind, Op, channel_id, channel_name,
    direct_id, unnamed,
};
use iii_chat_protocol::entry::{Body, Content, FILE_CHUNK, FileRef, Text, file_context};
use iii_chat_protocol::keys::{DataKey, Machine, MachineKeys, MachineKind, SealKeys};
use iii_chat_protocol::{ChatError, Res, Signed, b64, check_id, codes, unb64};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc::UnboundedSender;

use crate::core::{Core, NOTES_OPENED, STARTED_OVER, not_in_chat};
use crate::entries::{Taken, Touched};
use crate::previews::Reach;
use crate::store::{Item, Outgoing, Store, broken};
use crate::{now_ms, view};

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The server, over whatever carries it.
pub trait Remote: Send + Sync {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>>;
    /// Says to the server which machine of the chat this connection is.
    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>>;
}

/// How far this machine is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Not known yet: the server was never reached.
    Unknown,
    /// The person opens the chat for the first time, on any machine.
    NewPerson,
    /// The person has other machines, and one of them lets this one in.
    NewMachine,
    Ready,
    /// Another machine took this one out.
    Removed,
    /// The server shows other machines for this person than before. The person says whether they started over.
    StartedOver,
    /// Another machine of the person said that this one is not theirs.
    Refused,
}

/// What changed, for whoever shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Status,
    /// People, channels, read marks.
    Lists,
    Messages {
        conversation: String,
        ids: Vec<String>,
    },
    Typing {
        conversation: String,
        thread: Option<String>,
        person: String,
    },
    /// The team's emoji are others.
    Emoji,
    /// What the person keeps for themselves is another under these keys.
    Personal {
        keys: Vec<String>,
    },
    /// These are at a machine now, or not any more, or say something else of themselves.
    People {
        people: Vec<String>,
    },
    /// New messages from others that came just now.
    Arrived {
        ids: Vec<String>,
    },
    /// A machine asks to read this person's chat, or reads it from now on without this one having let it in.
    Machine {
        name: String,
        waiting: bool,
    },
    /// What an agent wrote for the person to send is another there.
    Held {
        conversation: String,
        thread: Option<String>,
    },
}

pub struct Session {
    core: Mutex<Core>,
    remote: RwLock<Option<Arc<dyn Remote>>>,
    stage: RwLock<Stage>,
    /// One sync, and one round of sending, at a time.
    pub(crate) line: tokio::sync::Mutex<()>,
    entering: tokio::sync::Mutex<()>,
    asked_at: std::sync::atomic::AtomicI64,
    notes: UnboundedSender<Note>,
    machine_name: String,
    /// The recovery code until the person says that they kept it. It is never written down here.
    recovery: Mutex<Option<String>>,
    /// The machines the person was told of since the start.
    announced: Mutex<BTreeSet<String>>,
    /// Who changes the person's preferences has it.
    pub(crate) prefs: Mutex<()>,
    /// The messages that wait for what their links say of themselves, and their conversations ([`crate::previews`]).
    held: Mutex<BTreeMap<String, String>>,
    reach: Mutex<Reach>,
    /// One round of sending what is due at a time ([`crate::schedule`]).
    pub(crate) later: tokio::sync::Mutex<()>,
    /// Whoever joins a channel holds it: twice at once is once.
    joining: tokio::sync::Mutex<()>,
    /// How far the server's clock is ahead of this machine's, in milliseconds.
    ahead: std::sync::atomic::AtomicI64,
}

/// The entry that says that nobody confirmed having kept the recovery code.
const CODE_NOT_KEPT: &str = "code_not_kept";
/// When this machine came in.
pub(crate) const READY: &str = "ready";
/// What the server said that it does beyond the first release.
const FEATURES: &str = "features";

/// A request to come in ends after an hour; it is made again before that.
const ASK_AGAIN_MS: i64 = 50 * 60 * 1000;
/// How long a machine that waits reads the open channels before it shows its code: mostly they are there at once.
const LOOK_FIRST: Duration = Duration::from_secs(2);
/// A file that was put and is not sent by then goes.
const UNSENT_FOR: i64 = 7 * 24 * 60 * 60 * 1000;

/// The server can not be reached now; the same call may work later.
pub const OFFLINE: &str = "OFFLINE";

pub fn offline() -> ChatError {
    ChatError::new(
        OFFLINE,
        "The team's chat can't be reached now. Try again in a moment.",
    )
}

fn file_gone() -> ChatError {
    ChatError::new("FILE_GONE", "This file was deleted.")
}

/// A newer version changed who is in a private channel: whom to encrypt to is not known here.
pub fn newer_here() -> ChatError {
    ChatError::new("OTHER_VERSION", "Update Team chat to write here.")
}

/// Whether the same call can work later without anybody doing anything.
pub fn passing(error: &ChatError) -> bool {
    matches!(
        error.code.as_str(),
        OFFLINE | "TEAM_HELLO_FIRST" | "IDENTITY_UNAVAILABLE" | "STORAGE" | "INTERNAL"
    )
}

fn call_it(id: &str, content: Content) -> Outgoing {
    Outgoing {
        id: new_id(),
        conversation: id.to_owned(),
        item: Item::Content { content },
        at: now_ms(),
        error: None,
    }
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Moves the read mark of a conversation. None: it stood there already. Else the threads with an answer that was read, or
/// is unread again, with it.
fn marks(
    core: &Core,
    id: &str,
    moves: impl FnOnce(&Store) -> Res<bool>,
) -> Res<Option<Vec<String>>> {
    let seen = || Ok::<u64, ChatError>(core.store.talk(id)?.map_or(0, |t| t.seen));
    let before = seen()?;
    if !moves(&core.store)? {
        return Ok(None);
    }
    core.store.also_between(id, before, seen()?).map(Some)
}

impl Session {
    pub fn new(core: Core, machine_name: String, notes: UnboundedSender<Note>) -> Self {
        let known = core.store.get(READY).ok().flatten().is_some();
        Self {
            core: Mutex::new(core),
            remote: RwLock::new(None),
            // A machine that was in once shows what it has while it connects.
            stage: RwLock::new(if known { Stage::Ready } else { Stage::Unknown }),
            line: tokio::sync::Mutex::new(()),
            entering: tokio::sync::Mutex::new(()),
            asked_at: Default::default(),
            notes,
            machine_name,
            recovery: Mutex::default(),
            announced: Mutex::default(),
            prefs: Mutex::default(),
            held: Mutex::default(),
            reach: Mutex::default(),
            later: tokio::sync::Mutex::new(()),
            joining: tokio::sync::Mutex::new(()),
            ahead: Default::default(),
        }
    }

    pub(crate) fn held(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn reach(&self) -> Reach {
        *self.reach.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What the links of messages may lead to. Tests bring pages of their own, on this machine.
    pub fn set_reach(&self, reach: Reach) {
        *self.reach.lock().unwrap_or_else(|p| p.into_inner()) = reach;
    }

    /// Now, as the team's server has it: a machine whose clock is off sends nothing too early. Its own time before the
    /// server was heard.
    pub fn now(&self) -> i64 {
        now_ms() + self.ahead.load(Ordering::Relaxed)
    }

    pub fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn stage(&self) -> Stage {
        *self.stage.read().unwrap_or_else(|p| p.into_inner())
    }

    fn set_stage(&self, stage: Stage) {
        let mut held = self.stage.write().unwrap_or_else(|p| p.into_inner());
        if *held != stage {
            *held = stage;
            drop(held);
            self.note(Note::Status);
        }
    }

    pub(crate) fn note_of(&self, out: &Outgoing) {
        self.note(Note::Messages {
            conversation: out.conversation.clone(),
            ids: vec![out.shows().to_owned()],
        });
    }

    pub fn note(&self, note: Note) {
        let _ = self.notes.send(note);
    }

    pub fn online(&self) -> bool {
        self.remote().is_ok()
    }

    pub fn set_remote(&self, remote: Option<Arc<dyn Remote>>) {
        self.core().around.connected(remote.is_some());
        *self.remote.write().unwrap_or_else(|p| p.into_inner()) = remote;
        self.note(Note::Status);
        self.look_around(now_ms());
    }

    fn remote(&self) -> Res<Arc<dyn Remote>> {
        self.remote
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(offline)
    }

    pub(crate) async fn ask<T: DeserializeOwned>(
        &self,
        function_id: &str,
        args: impl Serialize,
    ) -> Res<T> {
        let payload = serde_json::to_value(args).map_err(broken)?;
        let answer = self.remote()?.call(function_id, payload).await?;
        serde_json::from_value(answer).map_err(|error| {
            tracing::error!(function_id, %error, "the server answered something else");
            ChatError::new(
                "OTHER_VERSION",
                "Update chat-client: the team's server answers another way.",
            )
        })
    }

    /// What the server said when it was last reached.
    pub fn set_features(&self, features: &[String]) -> Res<()> {
        let features = serde_json::to_string(features).map_err(broken)?;
        self.core().store.set(FEATURES, &features)
    }

    /// Whether the server does this, as it said last: `unknown` or `people`.
    pub fn server_does(&self, feature: &str) -> bool {
        let said = self.core().store.get(FEATURES).ok().flatten();
        let said = said.and_then(|said| serde_json::from_str::<Vec<String>>(&said).ok());
        said.is_some_and(|said| said.iter().any(|f| f == feature))
    }

    pub fn need_ready(&self) -> Res<()> {
        if self.stage() == Stage::Ready {
            Ok(())
        } else {
            Err(ChatError::new(
                "NOT_READY",
                "The chat is not set up on this machine yet.",
            ))
        }
    }

    /* coming in */

    /// Finds out how far this machine is in, and goes as far as it can without the person.
    pub async fn enter(&self) -> Res<Stage> {
        let _one = self.entering.lock().await;
        let id = self.core().keys.id();
        let get = PersonGet {
            machine: Some(id.clone()),
        };
        let answer: PersonGetAnswer = match self.ask(PERSON_GET, get).await {
            Err(error) if error.code == "MACHINE_REFUSED" => {
                if self.stage() != Stage::Refused {
                    // What it read of the open channels while it waited.
                    self.core().store.wipe(None)?;
                }
                self.set_stage(Stage::Refused);
                return Ok(Stage::Refused);
            }
            answer => answer?,
        };
        let stage = match &answer.record {
            None => Stage::NewPerson,
            Some(record) => {
                let mut core = self.core();
                let chain = match core.take_own(record) {
                    Ok(person) => person.chain().clone(),
                    Err(error) if error.code == STARTED_OVER => {
                        drop(core);
                        self.set_stage(Stage::StartedOver);
                        return Ok(Stage::StartedOver);
                    }
                    Err(error) => return Err(error),
                };
                match chain.machine(&id) {
                    None if core.store.get(READY)?.is_some() => Stage::Removed,
                    None => Stage::NewMachine,
                    Some(state) if state.removed_at.is_some() => Stage::Removed,
                    Some(_) => {
                        core.take_boxes(&answer.boxes)?;
                        Stage::Ready
                    }
                }
            }
        };
        match stage {
            Stage::NewMachine => {
                let asked = self.asked_at.load(Ordering::Relaxed);
                if now_ms() - asked > ASK_AGAIN_MS {
                    self.ask_to_come_in().await?;
                }
                let mut look = std::pin::pin!(self.look_in());
                let looked = match tokio::time::timeout(LOOK_FIRST, look.as_mut()).await {
                    Ok(looked) => looked,
                    // There is much to read. The person can let this machine in meanwhile.
                    Err(_) => {
                        self.set_stage(stage);
                        look.await
                    }
                };
                if looked.is_err() {
                    self.set_stage(stage);
                }
                looked?;
            }
            Stage::Removed => self.core().store.wipe(None)?,
            Stage::Ready => {
                let keys = self.core().keys.clone();
                self.remote()?.prove(&keys).await?;
                let core = self.core();
                if core.store.get(READY)?.is_none() {
                    core.store.set(READY, &now_ms().to_string())?;
                }
            }
            _ => {}
        }
        self.set_stage(stage);
        if stage == Stage::Ready {
            self.sync().await?;
            self.join_main().await?;
        }
        Ok(stage)
    }

    /// The person says that they started over on another machine: this one forgets the old chat and asks to come in.
    pub async fn accept_start_over(&self) -> Res<()> {
        if self.stage() != Stage::StartedOver {
            return Err(ChatError::invalid("nothing was started over"));
        }
        {
            let mut core = self.core();
            core.store.wipe(Some(&core.me))?;
            core.version = None;
        }
        self.enter().await.map(drop)
    }

    /// Reads the open channels while this machine waits to be let in. Not on a server from before it let them, nor once
    /// this machine was taken out.
    async fn look_in(&self) -> Res<()> {
        let _line = self.line.lock().await;
        match self.pull().await {
            Err(error) if error.code == "MACHINE_NOT_IN_USE" => Ok(()),
            other => other,
        }
    }

    /// While this machine waits to be let in and reads the open channels: how many private conversations wait with it.
    pub fn locked(&self) -> Option<u32> {
        let waits = self.stage() == Stage::NewMachine;
        waits.then(|| self.core().locked).flatten()
    }

    fn machine(&self) -> Machine {
        self.core()
            .keys
            .machine(&self.machine_name, MachineKind::Machine)
    }

    /// Asks the person's other machines to let this one in. Asked again now and then, as a request ends in an hour.
    pub async fn ask_to_come_in(&self) -> Res<()> {
        let ask = {
            let machine = self.machine();
            let core = self.core();
            let ask = Ask {
                person: core.me.clone(),
                machine,
                at: now_ms(),
            };
            Signed::make(&core.keys, ASK_DOMAIN, &ask)?
        };
        self.ask::<Value>(MACHINE_ASK, MachineAsk { ask }).await?;
        self.asked_at.store(now_ms(), Ordering::Relaxed);
        Ok(())
    }

    /// The code this new machine shows, to compare with the one an older machine shows.
    pub fn pairing_code(&self) -> Option<String> {
        if self.stage() != Stage::NewMachine {
            return None;
        }
        let genesis = self.core().own().ok()?.genesis.clone();
        Some(codes::pairing(&genesis, &self.machine()))
    }

    /// The person's first machine. Answers the recovery code, which is shown once.
    pub async fn create(&self, start_over: bool) -> Res<String> {
        let code = codes::recovery();
        let recovery = codes::recovery_keys(&code)?;
        let (me, keys) = {
            let core = self.core();
            (core.me.clone(), core.keys.clone())
        };
        let known: PersonGetAnswer = self.ask(PERSON_GET, PersonGet { machine: None }).await?;
        let chains = known.record.map_or(Ok(Vec::new()), |record| {
            Chain::read_all(&me, &record.chains)
        })?;
        let (links, _, _, boxes) = chain::create(
            &me,
            chains.last().map(|c| c.head.as_str()),
            &keys,
            &self.machine_name,
            &recovery,
            now_ms(),
        )?;
        let create = PersonCreate {
            links,
            boxes,
            start_over,
        };
        self.ask::<Value>(PERSON_CREATE, create).await?;
        if start_over {
            // The chain known so far was given up on purpose.
            self.core().store.wipe(Some(&me))?;
        }
        self.keep_code(&code)?;
        self.enter().await?;
        Ok(code)
    }

    fn keep_code(&self, code: &str) -> Res<()> {
        self.core().store.set(CODE_NOT_KEPT, "1")?;
        *self.recovery.lock().unwrap_or_else(|p| p.into_inner()) = Some(code.to_owned());
        Ok(())
    }

    /// Whether the person still has to say that they kept the recovery code this machine made, and the code while this
    /// worker has it.
    pub fn code_not_kept(&self) -> Res<(bool, Option<String>)> {
        let open = self.core().store.get(CODE_NOT_KEPT)?.is_some();
        let code = self.recovery.lock().unwrap_or_else(|p| p.into_inner());
        Ok((open, code.clone().filter(|_| open)))
    }

    pub fn code_kept(&self) -> Res<()> {
        *self.recovery.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.core().store.unset(CODE_NOT_KEPT)?;
        self.note(Note::Status);
        Ok(())
    }

    /// When this machine came in: what was said before is no news to it, and nothing is before it is in.
    pub fn since(&self) -> i64 {
        let since = self.core().store.get(READY).ok().flatten();
        since.and_then(|at| at.parse().ok()).unwrap_or(i64::MAX)
    }

    /// Lets this new machine in with the recovery code.
    pub async fn recover(&self, code: &str) -> Res<()> {
        let recovery = codes::recovery_keys(code)?;
        let id = recovery.id();
        let get = PersonGet {
            machine: Some(id.clone()),
        };
        let answer: PersonGetAnswer = self.ask(PERSON_GET, get).await?;
        let record = answer
            .record
            .ok_or_else(|| ChatError::new("NOT_FOUND", "You have not opened the chat before."))?;
        let mut chain = self.core().take_own(&record)?.chain().clone();
        // Without its confirmation a server could show a chain of its own.
        let known = chain.active(&id).is_some() && chain.machine(&id).is_some_and(|m| m.confirmed);
        if !known {
            return Err(ChatError::new(
                "WRONG_CODE",
                "This recovery code is not yours, or a newer one took its place.",
            ));
        }
        let secrets = answer
            .boxes
            .iter()
            .map(|sealed| Ok((sealed.epoch, chain.open_box(&recovery, sealed)?)))
            .collect::<Res<Vec<_>>>()?;
        let machine = self.machine();
        let link = chain.link(
            &recovery,
            now_ms(),
            LinkBody::Add {
                machine: machine.clone(),
            },
        )?;
        chain.push(&link)?;
        self.extend(&chain, vec![link], &secrets, &[&machine])
            .await?;
        self.enter().await.map(drop)
    }

    /// Sends new links with every shared secret sealed to `to`.
    async fn extend(
        &self,
        chain: &Chain,
        links: Vec<Signed>,
        secrets: &[(u32, SealKeys)],
        to: &[&Machine],
    ) -> Res<()> {
        let boxes = to
            .iter()
            .flat_map(|machine| {
                secrets
                    .iter()
                    .map(|(epoch, secret)| chain.box_for(*epoch, secret, machine))
            })
            .collect::<Res<Vec<PersonBox>>>()?;
        self.ask::<Value>(PERSON_EXTEND, PersonExtend { links, boxes })
            .await
            .map(drop)
    }

    /* the person's machines */

    /// Lets in a machine that waits, once the person saw the same code on both.
    pub async fn approve(&self, machine_id: &str, code: &str) -> Res<()> {
        self.need_ready()?;
        let (chain, link, secrets, machine) = {
            let core = self.core();
            let machine = core
                .asks
                .iter()
                .find(|ask| ask.machine.id == machine_id)
                .map(|ask| ask.machine.clone())
                .ok_or_else(|| {
                    ChatError::new("NOT_FOUND", "This machine is not waiting any more.")
                })?;
            let mut chain = core.own()?.clone();
            if codes::pairing(&chain.genesis, &machine) != code {
                return Err(ChatError::new("WRONG_CODE", "The codes are not the same."));
            }
            let link = chain.link(
                &core.keys,
                now_ms(),
                LinkBody::Add {
                    machine: machine.clone(),
                },
            )?;
            chain.push(&link)?;
            (chain, link, core.secrets()?, machine)
        };
        self.extend(&chain, vec![link], &secrets, &[&machine])
            .await?;
        self.core().know_machine(&machine.id)?;
        self.sync().await
    }

    /// The person saw the machines that came in without this one.
    pub fn machines_seen(&self) -> Res<()> {
        if self.core().know_machines()? {
            self.note(Note::Lists);
        }
        Ok(())
    }

    /// Says once which machines ask to come in, or came in without this one.
    fn tell_of_machines(&self) -> Res<()> {
        let core = self.core();
        let mut announced = self.announced.lock().unwrap_or_else(|p| p.into_inner());
        let asks = core.asks.iter().map(|ask| (&ask.machine, true));
        let new = core.new_machines()?;
        for (machine, waiting) in asks.chain(new.iter().map(|m| (m, false))) {
            if announced.insert(format!("{} {waiting}", machine.id)) {
                self.note(Note::Machine {
                    name: machine.name.clone(),
                    waiting,
                });
            }
        }
        Ok(())
    }

    pub async fn dismiss(&self, machine_id: &str) -> Res<()> {
        self.need_ready()?;
        let dismiss = MachineDismiss {
            machine: machine_id.to_owned(),
        };
        self.ask::<Value>(MACHINE_DISMISS, dismiss).await?;
        self.sync().await
    }

    /// Takes a machine out. The person's key changes, and with it, at the next message, the key of each private
    /// conversation: the machine keeps what it has and reads nothing new.
    pub async fn remove_machine(&self, machine_id: &str) -> Res<()> {
        self.need_ready()?;
        self.take_out(machine_id).await?;
        self.sync().await
    }

    async fn take_out(&self, machine_id: &str) -> Res<()> {
        let (chain, links) = {
            let core = self.core();
            let mut chain = core.own()?.clone();
            let secret = SealKeys::generate();
            let link = Self::removal(&core, &chain, machine_id, &secret)?;
            chain.push(&link)?;
            (chain, (link, secret))
        };
        let (link, secret) = links;
        let epoch = chain.key().epoch;
        let to: Vec<&Machine> = chain.actives().collect();
        self.extend(&chain, vec![link], &[(epoch, secret)], &to)
            .await
    }

    /// Takes out the machines of this person that said they go.
    async fn take_out_who_left(&self) -> Res<()> {
        let left = self.core().left.clone();
        for machine in &left {
            match self.take_out(machine).await {
                Err(error) if passing(&error) => return Err(error),
                // Another machine was faster.
                Err(error) => tracing::debug!(%error, "a machine that left was not taken out"),
                Ok(()) => {}
            }
        }
        if left.is_empty() {
            return Ok(());
        }
        self.pull().await
    }

    /// Says that this machine goes, so that another one of the person takes it out of the chat.
    pub async fn say_it_goes(&self) -> Res<()> {
        self.need_ready()?;
        let leave = {
            let core = self.core();
            let leave = Leave {
                person: core.me.clone(),
                genesis: core.own()?.genesis.clone(),
                machine: core.keys.id(),
                at: now_ms(),
            };
            Signed::make(&core.keys, LEAVE_DOMAIN, &leave)?
        };
        self.ask::<Value>(MACHINE_LEAVE, MachineLeave { leave })
            .await
            .map(drop)
    }

    fn removal(core: &Core, chain: &Chain, machine_id: &str, secret: &SealKeys) -> Res<Signed> {
        chain.link(
            &core.keys,
            now_ms(),
            LinkBody::Remove {
                machine_id: machine_id.to_owned(),
                person_key: PersonKey {
                    epoch: chain.key().epoch + 1,
                    public: secret.public(),
                },
            },
        )
    }

    /// A new recovery code; the one before stops working.
    pub async fn renew_recovery(&self) -> Res<String> {
        self.need_ready()?;
        let code = codes::recovery();
        let recovery = codes::recovery_keys(&code)?;
        let (chain, links, boxes) = {
            let core = self.core();
            let mut chain = core.own()?.clone();
            let mut secrets = core.secrets()?;
            let old: Vec<String> = chain
                .actives()
                .filter(|m| m.kind == MachineKind::Recovery)
                .map(|m| m.id.clone())
                .collect();
            let machine = recovery.machine("Recovery code", MachineKind::Recovery);
            let mut links = Vec::new();
            let add = chain.link(
                &core.keys,
                now_ms(),
                LinkBody::Add {
                    machine: machine.clone(),
                },
            )?;
            chain.push(&add)?;
            links.push(add);
            let confirm = chain.link(&recovery, now_ms(), LinkBody::Confirm {})?;
            chain.push(&confirm)?;
            links.push(confirm);
            let mut boxes = Vec::new();
            for id in old {
                let secret = SealKeys::generate();
                let link = Self::removal(&core, &chain, &id, &secret)?;
                chain.push(&link)?;
                links.push(link);
                let epoch = chain.key().epoch;
                for machine in chain.actives() {
                    boxes.push(chain.box_for(epoch, &secret, machine)?);
                }
                secrets.retain(|(e, _)| *e != epoch);
            }
            for (epoch, secret) in &secrets {
                boxes.push(chain.box_for(*epoch, secret, &machine)?);
            }
            (chain, links, boxes)
        };
        drop(chain);
        self.ask::<Value>(PERSON_EXTEND, PersonExtend { links, boxes })
            .await?;
        self.keep_code(&code)?;
        self.sync().await?;
        Ok(code)
    }

    /* keeping up */

    /// Reads everything new from the server, then sends what waits here.
    pub async fn sync(&self) -> Res<()> {
        let _line = self.line.lock().await;
        self.pull().await?;
        self.take_out_who_left().await?;
        self.core().around.synced();
        self.tell_reads().await?;
        self.flush().await
    }

    async fn pull(&self) -> Res<()> {
        let mut lists = false;
        let inside = self.stage() == Stage::Ready;
        // A message may come from a machine added a moment ago: then the state is read once more.
        for round in 0..3 {
            let get = {
                let core = self.core();
                // Let in a moment ago, it may know this version by a look from outside, which had no keys.
                let looked = inside && core.locked.is_some();
                StateGet {
                    known: core.version.filter(|_| round == 0 && !looked),
                    keys_after: core.keys_after,
                }
            };
            let state: StateAnswer = self.ask(STATE, get).await?;
            self.ahead.store(state.now - now_ms(), Ordering::Relaxed);
            if let Some(full) = state.full {
                let mut core = self.core();
                let reads = full.reads.clone();
                let threads = full.threads.clone();
                let muted = full.muted.clone();
                if core.locked != full.locked {
                    self.note(Note::Status);
                }
                core.take_state(state.version, full)?;
                let id = core.keys.id();
                if inside && core.own()?.active(&id).is_none() {
                    return Err(ChatError::new(
                        "MACHINE_NOT_IN_USE",
                        "This machine is not in the chat.",
                    ));
                }
                for id in state.heads.keys() {
                    core.store.add_talk(id)?;
                }
                let readable = state.heads.keys().map(String::as_str).collect();
                let muted = muted.iter().map(String::as_str).collect();
                core.store.set_flags(&readable, &muted)?;
                let mut also = Vec::new();
                for (id, seq) in reads {
                    let threads = marks(&core, &id, |store| store.read_there(&id, seq))?;
                    also.extend(threads.map(|threads| (id, threads)));
                }
                for read in &threads {
                    core.store.thread_read_there(read)?;
                }
                let changed = core.retry_waiting()?;
                drop(core);
                if inside {
                    self.tell_of_machines()?;
                }
                lists = true;
                for (id, threads) in also {
                    self.threads_were_read(id, threads);
                }
                self.tell_touched(changed);
            }
            let mut stranger = false;
            for (id, head) in &state.heads {
                stranger |= !self.pull_entries(id, *head, round == 2).await?;
            }
            if !stranger {
                break;
            }
        }
        if lists {
            self.note(Note::Lists);
        }
        Ok(())
    }

    /// Reads a conversation up to `head`. False when it stopped at a machine not heard of.
    async fn pull_entries(&self, id: &str, head: u64, sure: bool) -> Res<bool> {
        loop {
            let after = {
                let core = self.core();
                core.store.add_talk(id)?;
                core.store.talk(id)?.map_or(0, |t| t.cursor)
            };
            if after >= head {
                return Ok(true);
            }
            let get = EntriesGet {
                conversation: id.to_owned(),
                after,
                limit: None,
            };
            let page: EntriesAnswer = self.ask(ENTRIES, get).await?;
            if page.entries.is_empty() {
                return Ok(true);
            }
            if !self.take(&page.entries, sure)? {
                return Ok(false);
            }
        }
    }

    /// Takes entries in order. False when one is signed by a machine not heard of.
    fn take(&self, entries: &[Stored], sure: bool) -> Res<bool> {
        let core = self.core();
        let mut touched = Vec::new();
        let mut known = true;
        core.store.atomic(|| {
            for stored in entries {
                match core.take_entry(stored, sure)? {
                    Taken::In(changed) => touched.push(changed),
                    Taken::Before => {}
                    Taken::Gap => break,
                    Taken::Stranger => {
                        known = false;
                        break;
                    }
                }
            }
            Ok(())
        })?;
        drop(core);
        self.tell_touched(touched);
        Ok(known)
    }

    pub(crate) fn tell_touched(&self, mut all: Vec<Touched>) {
        self.say_answers_gone(&mut all);
        let mut messages: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let (mut new, mut personal) = (Vec::new(), Vec::new());
        let (mut lists, mut emoji) = (false, false);
        for touched in all {
            lists |= touched.lists;
            emoji |= touched.emoji;
            personal.extend(touched.personal);
            new.extend(touched.messages.first().filter(|_| touched.news).cloned());
            for (conversation, id) in touched.copies {
                messages.entry(conversation).or_default().push(id);
            }
            if !touched.messages.is_empty() {
                let of = messages.entry(touched.conversation).or_default();
                of.extend(touched.messages);
            }
        }
        // Whoever is told of messages reads the lists, too.
        if lists && messages.is_empty() {
            self.note(Note::Lists);
        }
        if emoji {
            self.note(Note::Emoji);
        }
        for (conversation, ids) in messages {
            self.note(Note::Messages { conversation, ids });
        }
        if !personal.is_empty() {
            self.note(Note::Personal { keys: personal });
        }
        if !new.is_empty() {
            self.note(Note::Arrived { ids: new });
        }
    }

    /// What the server just said. False when the rest has to be read from it ([`Session::sync`]).
    pub fn hear(&self, event: Event) -> Res<bool> {
        match event {
            Event::State { version } => Ok(self.core().version == Some(version)),
            Event::Entry { entry } => {
                let next = {
                    let core = self.core();
                    let talk = core.store.talk(&entry.conversation)?;
                    talk.map(|t| t.cursor + 1)
                };
                match next {
                    Some(next) if entry.seq < next => Ok(true),
                    Some(next) if entry.seq == next => self.take(&[entry], false),
                    _ => Ok(false),
                }
            }
            Event::Read {
                conversation,
                thread: None,
                seq,
            } => {
                let threads = marks(&self.core(), &conversation, |store| {
                    store.read_there(&conversation, seq)
                })?;
                if let Some(threads) = threads {
                    self.note(Note::Lists);
                    self.threads_were_read(conversation, threads);
                }
                Ok(true)
            }
            Event::Read {
                conversation,
                thread: Some(thread),
                seq,
            } => {
                let read = ThreadRead {
                    conversation,
                    thread,
                    seq,
                };
                if self.core().store.thread_read_there(&read)? {
                    self.threads_were_read(read.conversation, vec![read.thread]);
                }
                Ok(true)
            }
            Event::Typing {
                conversation,
                thread,
                person,
            } => {
                self.note(Note::Typing {
                    conversation,
                    thread,
                    person,
                });
                Ok(true)
            }
            Event::Presence { .. } | Event::Person { .. } => {
                self.hear_people(event);
                Ok(true)
            }
        }
    }

    async fn tell_reads(&self) -> Res<()> {
        let untold = self.core().store.untold()?;
        for mark in untold {
            match self.ask::<Value>(READ, mark.clone()).await {
                Ok(_) => self.core().store.told(&mark)?,
                Err(error) if passing(&error) => return Err(error),
                Err(error) => {
                    tracing::warn!(%error, "a read mark was refused");
                    self.core().store.told(&mark)?;
                }
            }
        }
        Ok(())
    }

    /* sending */

    /// Sends the outbox in order. What the server refuses stays there with the reason.
    async fn flush(&self) -> Res<()> {
        let waiting = {
            let core = self.core();
            // Who is in the chat is not known before the server said it: nothing can be encrypted yet.
            if core.version.is_none() {
                return Err(offline());
            }
            core.store.outbox()?
        };
        self.send_names().await?;
        for out in waiting {
            // As it is now: a preview may have come for it, or the person may have taken it back.
            let now = self.core().store.outgoing(&out.id)?;
            let Some(out) = now.filter(|out| out.error.is_none()) else {
                continue;
            };
            // What was written after a message that waits a moment does not overtake it.
            if self.held().values().any(|held| *held == out.conversation) {
                continue;
            }
            match self.send_one(&out).await {
                Ok(()) => {}
                Err(error) if passing(&error) => return Err(error),
                Err(error) => {
                    self.core().store.set_error(&out.id, Some(&error.message))?;
                    self.note_of(&out);
                }
            }
        }
        self.personal().flush(now_ms()).await
    }

    async fn send_one(&self, out: &Outgoing) -> Res<()> {
        self.post(out).await?;
        self.core().store.sent(&out.id)?;
        self.note_of(out);
        self.wrote(out).await
    }

    /// Signs an item, sends it and takes it in here. Who calls it has the line.
    pub(crate) async fn post(&self, out: &Outgoing) -> Res<()> {
        for last in [false, false, true] {
            let conversation = self.conversation(&out.conversation)?;
            let key = if conversation.kind.sealed() && matches!(out.item, Item::Content { .. }) {
                Some(self.key_to_write(&conversation).await?)
            } else {
                None
            };
            let entry = {
                let core = self.core();
                core.sign_item(out, &conversation, key.as_ref().map(|(e, k)| (*e, k)))?
            };
            match self.append(entry, Vec::new()).await {
                Ok(()) => return Ok(()),
                // Somebody changed the key, or their machines, in between.
                Err(error) if error.code == "KEY_OLD" && !last => self.pull().await?,
                Err(error) => return Err(error),
            }
        }
        unreachable!("the last round answers")
    }

    /// Appends an entry and takes it in here without waiting to hear of it.
    async fn append(&self, entry: Signed, keys: Vec<Signed>) -> Res<()> {
        let body: iii_chat_protocol::entry::Entry = entry.read()?;
        let request = Append {
            entry: entry.clone(),
            keys,
        };
        let done: Appended = self.ask(APPEND, request).await?;
        let stored = Stored {
            conversation: body.conversation.clone(),
            seq: done.seq,
            at: done.at,
            signed: Some(entry),
            id: None,
        };
        self.take(std::slice::from_ref(&stored), true)?;
        self.pull_entries(&body.conversation, done.seq, false)
            .await
            .map(drop)
    }

    /// Who writes in a conversation has read what is above. Not who answers in a thread, reacts, passes something on from
    /// elsewhere, or lets a program or an agent write.
    async fn wrote(&self, out: &Outgoing) -> Res<()> {
        let Item::Content {
            content:
                Content::Text(Text {
                    thread: None,
                    agent: false,
                    forward: None,
                    app: None,
                    ..
                }),
        } = &out.item
        else {
            return Ok(());
        };
        let cursor = self.core().store.talk(&out.conversation)?.map(|t| t.cursor);
        if self.mark_read(&out.conversation, cursor.unwrap_or(0))? {
            // It was sent; the mark goes with the next sync when it can not go now.
            let _ = self.tell_reads().await;
        }
        Ok(())
    }

    /// The key of a private conversation, after making a new one when its people or their machines changed.
    async fn key_to_write(&self, conversation: &Conversation) -> Res<(u32, DataKey)> {
        for last in [false, false, true] {
            let current = self.core().current_key(conversation)?;
            let next = match current {
                Ok(key) => return Ok(key),
                Err(next) => next,
            };
            let batch = {
                let core = self.core();
                let chains = core.readers(conversation)?;
                let talk = core.store.talk(&conversation.id)?.unwrap_or_default();
                let key = EpochKey {
                    epoch: next,
                    key: &DataKey::generate(),
                    after: talk.cursor,
                };
                KeyBatch::make(
                    &core.keys,
                    &core.me,
                    &conversation.id,
                    key,
                    chains,
                    now_ms(),
                )?
            };
            match self
                .ask::<Value>(KEYS_ADD, KeysAdd { keys: vec![batch] })
                .await
            {
                Ok(_) => {}
                // Another machine was faster: its key is as good.
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "KEY_EXISTS" | "CHANGED_MEANWHILE" | "INVALID"
                    ) && !last => {}
                Err(error) => return Err(error),
            }
            self.pull().await?;
        }
        Err(ChatError::new(
            "CHANGED_MEANWHILE",
            "The people in this conversation changed meanwhile. Try again.",
        ))
    }

    pub fn conversation(&self, id: &str) -> Res<Conversation> {
        self.core()
            .store
            .talk(id)?
            .filter(|t| !t.gone)
            .and_then(|t| t.conversation)
            .ok_or_else(|| {
                ChatError::new(
                    "NOT_FOUND",
                    "There is no such conversation, or you are not in it.",
                )
            })
    }

    /// Queues a message or a change of one and sends it when it can. Answers its id at once.
    pub fn queue(&self, conversation: &str, item: Item) -> Res<String> {
        self.queue_as(new_id(), conversation, item)
    }

    /// The same with an id the caller chose, so that asking twice sends once.
    pub fn queue_as(&self, id: String, conversation: &str, item: Item) -> Res<String> {
        self.need_ready()?;
        check_id(&id)?;
        if self.knows(&id)? {
            return Ok(id);
        }
        let known = self.may_write(conversation)?;
        if let Item::Content { content } = &item {
            content.check()?;
            content.fits(&known)?;
            // One of the first release reads what it keeps of an open channel, and refuses what it does not know.
            if known.kind == Kind::Open && content.is_new() && !self.server_does(UNKNOWN) {
                return Err(ChatError::new(
                    "SERVER_OLD",
                    "The team's chat server is too old for this. Update chat-server.",
                ));
            }
        }
        let out = Outgoing {
            id,
            conversation: conversation.to_owned(),
            item,
            at: now_ms(),
            error: None,
        };
        self.core().store.queue(&out)?;
        self.note_of(&out);
        Ok(out.id)
    }

    /// A conversation this person can write in now.
    pub fn may_write(&self, id: &str) -> Res<Conversation> {
        self.need_ready()?;
        let known = self.conversation(id)?;
        if !known.members.contains(&self.core().me) {
            return Err(ChatError::new(
                "NOT_ALLOWED",
                "Join the channel to write in it.",
            ));
        }
        if known.archived {
            return Err(ChatError::new("NOT_ALLOWED", "This channel is archived."));
        }
        if known.newer {
            return Err(newer_here());
        }
        Ok(known)
    }

    /// A text as a message, with whom it names.
    pub fn content(
        &self,
        words: &str,
        thread: Option<String>,
        files: Vec<FileRef>,
        agent: bool,
    ) -> Text {
        let text = self.with_emoji(words.trim_end());
        Text {
            mentions: view::mentions(&self.core(), &text),
            here: view::names_only_who_is_here(&text),
            text,
            thread,
            files,
            agent,
            ..Text::default()
        }
    }

    /// Whether a message of this person with this id is sent or waits.
    pub fn knows(&self, id: &str) -> Res<bool> {
        let core = self.core();
        let sent = core.store.message(id)?.is_some_and(|m| m.person == core.me);
        Ok(sent || core.store.outbox()?.iter().any(|out| out.id == id))
    }

    /// Takes a message of this person back, with its edits and files.
    pub fn delete(&self, message: &str) -> Res<String> {
        let (conversation, item) = {
            let core = self.core();
            let message = core.store.message(message)?.filter(|m| !m.deleted);
            let message =
                message.ok_or_else(|| ChatError::new("NOT_FOUND", "There is no such message."))?;
            if message.person != core.me {
                return Err(ChatError::new(
                    "NOT_ALLOWED",
                    "Only who wrote a message deletes it.",
                ));
            }
            let item = Item::Delete {
                files: message.all_files().map(|f| f.id.clone()).collect(),
                target: message.id,
                edits: message.edits,
            };
            (message.conversation, item)
        };
        self.queue(&conversation, item)
    }

    /// Sends what waits, if the server can be reached.
    pub async fn send_waiting(&self) -> Res<()> {
        let _line = self.line.lock().await;
        self.flush().await
    }

    pub fn retry(&self, id: &str) -> Res<()> {
        let core = self.core();
        let out = core.store.outbox()?.into_iter().find(|o| o.id == id);
        let out = out
            .ok_or_else(|| ChatError::new("NOT_FOUND", "This message is not waiting any more."))?;
        core.store.set_error(id, None)?;
        drop(core);
        self.note_of(&out);
        Ok(())
    }

    pub fn discard(&self, id: &str) -> Res<()> {
        let core = self.core();
        let out = core.store.outbox()?.into_iter().find(|o| o.id == id);
        let out =
            out.ok_or_else(|| ChatError::new("NOT_FOUND", "This message was sent already."))?;
        // What waits can be on its way at this moment, and what is on its way can not be taken back here.
        let _line = match (&out.error, self.line.try_lock()) {
            (None, Err(_)) => {
                return Err(ChatError::new(
                    "BEING_SENT",
                    "This message is being sent now.",
                ));
            }
            (_, line) => line,
        };
        core.store.sent(id)?;
        drop(core);
        self.note_of(&out);
        Ok(())
    }

    /* conversations */

    async fn change(&self, id: &str, change: Op, keys: Vec<Signed>) -> Res<()> {
        let entry = {
            let core = self.core();
            let before = core.store.talk(id)?.and_then(|t| t.conversation);
            if change != Op::Leave && before.as_ref().is_some_and(|c| c.newer) {
                return Err(newer_here());
            }
            let after = before.filter(|c| c.kind.sealed()).map(|c| c.last);
            core.author(id, &new_id(), now_ms())
                .sign(Body::Op { change, after })?
        };
        self.append(entry, keys).await?;
        self.note(Note::Lists);
        self.sync().await
    }

    fn first_key(&self, id: &str, members: &BTreeSet<String>) -> Res<Vec<Signed>> {
        let core = self.core();
        let chains = core.chains_of(members)?;
        let key = EpochKey {
            epoch: 1,
            key: &DataKey::generate(),
            after: 0,
        };
        KeyBatch::make(&core.keys, &core.me, id, key, chains, now_ms()).map(|batch| vec![batch])
    }

    pub async fn create_channel(
        &self,
        name: &str,
        topic: &str,
        private: bool,
        people: &[String],
    ) -> Res<String> {
        self.need_ready()?;
        let name = channel_name(name)?;
        let topic = topic.trim().to_owned();
        self.free_name(&name, None)?;
        let (wanted, about) = (name.clone(), topic.clone());
        if private {
            let (name, topic) = (Some(name.clone()), Some(topic.clone()));
            Content::Called { name, topic }.check()?;
        }
        let mut members: BTreeSet<String> = people.iter().cloned().collect();
        members.insert(self.core().me.clone());
        let salt = new_id();
        // The server is told the name of an open channel only.
        let (kind, name, topic) = match private {
            true => (Kind::Private, unnamed(&salt), String::new()),
            false => (Kind::Open, name, topic),
        };
        let create = Op::Create {
            kind,
            name,
            topic,
            members: members.iter().cloned().collect(),
            main: false,
            salt,
        };
        let id = channel_id(&self.core().me, &create)?;
        let keys = if private {
            self.first_key(&id, &members)?
        } else {
            Vec::new()
        };
        if private {
            let core = self.core();
            core.store.call_later(&id, Some(&wanted), Some(&about))?;
        }
        match self.change(&id, create, keys).await {
            // It is there; the line went down after that. Made again, it would be there twice.
            Err(error) if passing(&error) && self.conversation(&id).is_ok() => {}
            Err(error) => {
                if !passing(&error) && self.conversation(&id).is_err() {
                    self.core().store.call_nothing(&id)?;
                }
                return Err(error);
            }
            Ok(()) => {}
        }
        Ok(id)
    }

    /// Tells the people of private channels what these are called, where that did not go out yet.
    async fn send_names(&self) -> Res<()> {
        let waiting = self.core().store.to_be_called()?;
        for (id, called) in waiting {
            if self.may_write(&id).is_err() {
                continue;
            }
            match self.post(&call_it(&id, called)).await {
                Err(error) if passing(&error) => return Err(error),
                Err(error) => tracing::warn!(%error, "the name of a private channel was refused"),
                Ok(()) => self.note(Note::Lists),
            }
        }
        Ok(())
    }

    /// Nobody tells which channel is meant when two have one name. The server sees to it for the open ones, and knows
    /// of no private one what it is called.
    fn free_name(&self, name: &str, of: Option<&str>) -> Res<()> {
        let talks = self.core().store.talks()?;
        let mut known = talks.into_iter().filter(|t| !t.gone);
        let taken = known.any(|t| {
            let other = t.conversation.filter(|c| c.kind != Kind::Direct);
            other.is_some_and(|c| c.name == name && Some(c.id.as_str()) != of)
        });
        if taken {
            return Err(ChatError::new(
                "NAME_TAKEN",
                format!("There is a channel named {name} already."),
            ));
        }
        Ok(())
    }

    /// Calls a private channel something else, or says what it is for. Its server sees only that somebody wrote.
    async fn change_called(&self, id: &str, change: Op) -> Res<()> {
        self.may_write(id)?;
        let (name, topic) = match change {
            Op::Rename { name } => {
                self.free_name(&name, Some(id))?;
                (Some(name), None)
            }
            Op::Topic { topic } => (None, Some(topic)),
            _ => unreachable!("only these two are not for the server"),
        };
        let content = Content::Called {
            name: name.clone(),
            topic: topic.clone(),
        };
        content.check()?;
        let _line = self.line.lock().await;
        if self.core().store.named_at(id)? != Some(0) {
            return self.post(&call_it(id, content)).await;
        }
        // Nobody heard yet what it is called: it begins with this.
        let (name, topic) = (name.as_deref(), topic.as_deref());
        self.core().store.call_later(id, name, topic)?;
        self.note(Note::Lists);
        match self.send_names().await {
            Err(error) if !passing(&error) => Err(error),
            _ => Ok(()),
        }
    }

    /// The person opened a conversation. That with themselves is in the list from then on.
    pub fn note_opened(&self, id: &str) -> Res<()> {
        let core = self.core();
        if core.is_hidden(id)? {
            core.store.set(NOTES_OPENED, "1")?;
            drop(core);
            self.note(Note::Lists);
        }
        Ok(())
    }

    /// The direct message with these people, made when there is none yet.
    pub async fn open_direct(&self, people: &[String]) -> Res<String> {
        self.need_ready()?;
        let mut members: BTreeSet<String> = people.iter().cloned().collect();
        members.insert(self.core().me.clone());
        let id = direct_id(members.iter().map(String::as_str));
        if self.conversation(&id).is_ok() {
            return Ok(id);
        }
        let keys = self.first_key(&id, &members)?;
        let create = Op::Create {
            kind: Kind::Direct,
            name: String::new(),
            topic: String::new(),
            members: members.into_iter().collect(),
            main: false,
            salt: String::new(),
        };
        match self.change(&id, create, keys).await {
            // The other person opened it at the same time.
            Err(error) if error.code == "EXISTS" => self.sync().await?,
            other => other?,
        }
        Ok(id)
    }

    /// Everything but adding people, which brings keys ([`Session::add_people`]).
    /// Joins an open channel, once however often it is asked for.
    pub async fn join(&self, id: &str) -> Res<()> {
        let _one = self.joining.lock().await;
        if self.conversation(id)?.members.contains(&self.core().me) {
            return Ok(());
        }
        self.change_conversation(id, Op::Join).await
    }

    pub async fn change_conversation(&self, id: &str, change: Op) -> Res<()> {
        self.need_ready()?;
        if matches!(change, Op::Rename { .. } | Op::Topic { .. })
            && self.conversation(id)?.kind == Kind::Private
        {
            return self.change_called(id, change).await;
        }
        for last in [false, false, true] {
            self.conversation(id)?;
            match self.change(id, change.clone(), Vec::new()).await {
                // Somebody changed it at the same time. What can not be done any more says so the next time.
                Err(error) if error.code == CHANGED_MEANWHILE && !last => self.sync().await?,
                done => return done,
            }
        }
        unreachable!("the last round answers")
    }

    pub async fn add_people(&self, id: &str, people: &[String]) -> Res<()> {
        self.need_ready()?;
        for last in [false, false, true] {
            match self.add_once(id, people).await {
                Err(error) if error.code == CHANGED_MEANWHILE && !last => self.sync().await?,
                done => return done,
            }
        }
        unreachable!("the last round answers")
    }

    async fn add_once(&self, id: &str, people: &[String]) -> Res<()> {
        let conversation = self.conversation(id)?;
        let new: BTreeSet<String> = people
            .iter()
            .filter(|p| !conversation.members.contains(*p))
            .cloned()
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let keys = if conversation.kind.sealed() {
            // Who comes in reads what was said before: every key this machine has, the last one always.
            self.key_to_write(&conversation).await?;
            let core = self.core();
            core.keys_of(id)
                .iter()
                .map(|known| {
                    let chains = core.chains_of(&new)?;
                    let key = EpochKey {
                        epoch: known.epoch,
                        key: &known.key,
                        after: known.after,
                    };
                    KeyBatch::make(&core.keys, &core.me, id, key, chains, now_ms())
                })
                .collect::<Res<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let people = new.into_iter().collect();
        self.change(id, Op::Add { people }, keys).await
    }

    /// The channel everyone is in: joined on arrival, made by whoever arrives first.
    async fn join_main(&self) -> Res<()> {
        let (main, me) = {
            let core = self.core();
            let main = core
                .store
                .talks()?
                .into_iter()
                .filter_map(|t| t.conversation)
                .find(|c| c.main);
            (main, core.me.clone())
        };
        let (id, change) = match main {
            Some(main) if main.members.contains(&me) => return Ok(()),
            Some(main) => (main.id, Op::Join),
            None => {
                let create = Op::Create {
                    kind: Kind::Open,
                    name: "general".into(),
                    topic: "For everyone on the team".into(),
                    members: vec![me.clone()],
                    main: true,
                    salt: new_id(),
                };
                (channel_id(&me, &create)?, create)
            }
        };
        match self.change(&id, change, Vec::new()).await {
            // Two people arrived first.
            Err(error) if matches!(error.code.as_str(), "EXISTS" | "NAME_TAKEN") => {
                Box::pin(async {
                    self.sync().await?;
                    let main = self
                        .core()
                        .store
                        .talks()?
                        .into_iter()
                        .filter_map(|t| t.conversation)
                        .find(|c| c.main);
                    match main {
                        Some(main) => self.change(&main.id, Op::Join, Vec::new()).await,
                        None => Ok(()),
                    }
                })
                .await
            }
            other => other,
        }
    }

    pub async fn mute(&self, id: &str, muted: bool) -> Res<()> {
        self.need_ready()?;
        let mute = MuteSet {
            conversation: id.to_owned(),
            muted,
        };
        self.ask::<Value>(MUTE, mute).await?;
        self.sync().await
    }

    /// Marks everything up to `seq` as read, or as unread again from there on. Works without the server too.
    pub fn mark_read(&self, id: &str, seq: u64) -> Res<bool> {
        let threads = marks(&self.core(), id, |store| store.read_here(id, seq))?;
        let moved = threads.is_some();
        if let Some(threads) = threads {
            self.note(Note::Lists);
            self.threads_were_read(id.to_owned(), threads);
        }
        Ok(moved)
    }

    pub fn mark_thread_read(&self, root: &str) -> Res<bool> {
        let found = {
            let core = self.core();
            let root = core.store.message(root)?;
            let last = root
                .as_ref()
                .map(|m| core.store.thread(&m.id))
                .transpose()?;
            root.zip(last.and_then(|replies| replies.last().map(|m| m.seq)))
        };
        let Some((root, seq)) = found else {
            return Ok(false);
        };
        let core = self.core();
        let moved = core
            .store
            .thread_read_here(&root.conversation, &root.id, seq)?;
        drop(core);
        if moved {
            self.threads_were_read(root.conversation, vec![root.id]);
        }
        Ok(moved)
    }

    /// What each is about says how many of its answers are new.
    fn threads_were_read(&self, conversation: String, ids: Vec<String>) {
        if !ids.is_empty() {
            self.note(Note::Messages { conversation, ids });
        }
    }

    pub async fn tell_read_marks(&self) -> Res<()> {
        // Those of a machine that waits to be let in go out once it is in.
        if self.stage() != Stage::Ready {
            return Ok(());
        }
        self.tell_reads().await
    }

    pub async fn typing(&self, id: &str, thread: Option<String>) -> Res<()> {
        let typing = Typing {
            conversation: id.to_owned(),
            thread,
        };
        self.ask::<Value>(TYPING, typing).await.map(drop)
    }

    /* files */

    /// Sends a file to the server, encrypted when its conversation is private. A message can bring it from then on.
    pub async fn put_file(
        &self,
        conversation: &str,
        name: &str,
        mime: &str,
        size: Option<(u32, u32)>,
        data: &[u8],
        max: u64,
    ) -> Res<FileRef> {
        self.need_ready()?;
        let known = self.conversation(conversation)?;
        if known.newer {
            return Err(newer_here());
        }
        let kind = known.kind;
        if data.is_empty() {
            return Err(ChatError::invalid("This file is empty."));
        }
        if data.len() as u64 > max {
            return Err(ChatError::new(
                "FILE_TOO_LARGE",
                format!("A file has at most {} MB.", max / (1024 * 1024)),
            ));
        }
        let id = new_id();
        let key = kind.sealed().then(DataKey::generate);
        let total = data.len().div_ceil(FILE_CHUNK) as u32;
        for (index, chunk) in (0u32..).zip(data.chunks(FILE_CHUNK)) {
            let bytes = match &key {
                Some(key) => {
                    let (nonce, sealed) = key.encrypt(&file_context(&id, index, total), chunk)?;
                    [nonce.as_slice(), &sealed].concat()
                }
                None => chunk.to_vec(),
            };
            let put = FilePut {
                conversation: conversation.to_owned(),
                id: id.clone(),
                index,
                total,
                data: b64(&bytes),
            };
            self.ask::<Value>(FILE_PUT, put).await?;
        }
        let file = FileRef {
            id: id.clone(),
            name: file_name(name),
            mime: mime.to_owned(),
            size: data.len() as u64,
            sha256: b64(&Sha256::digest(data)),
            key: key.map(|key| b64(key.as_bytes())),
            width: size.map(|(w, _)| w),
            height: size.map(|(_, h)| h),
        };
        let core = self.core();
        std::fs::write(core.store.file_path(&id)?, data).map_err(broken)?;
        core.store.add_upload(conversation, &file, now_ms())?;
        Ok(file)
    }

    /// A file of a message, or a picture of one of its previews. Without a message, that of an emoji of the team.
    pub async fn get_file(&self, message: &str, file: &str) -> Res<(FileRef, Vec<u8>)> {
        if message.is_empty() {
            return self.emoji_file(file).await;
        }
        let (conversation, file) = {
            let core = self.core();
            let message = core.store.message(message)?.ok_or_else(file_gone)?;
            let found = message.all_files().find(|f| f.id == file).cloned();
            (message.conversation, found.ok_or_else(file_gone)?)
        };
        let data = self.fetch(&conversation, &file).await?;
        Ok((file, data))
    }

    /// What is in a file of a conversation, from this machine when it was opened before.
    pub async fn fetch(&self, conversation: &str, file: &FileRef) -> Res<Vec<u8>> {
        let path = self.core().store.file_path(&file.id);
        let path = path.map_err(|_| file_gone())?;
        if let Ok(data) = std::fs::read(&path)
            && b64(&Sha256::digest(&data)) == file.sha256
        {
            return Ok(data);
        }
        let key = file
            .key
            .as_deref()
            .map(|key| DataKey::from_slice(&unb64(key)?))
            .transpose()?;
        let other = || ChatError::untrusted("This file is not the one that was sent.");
        // As many as its author said, and not one more, whatever the server says.
        let total = u32::try_from(file.size.div_ceil(FILE_CHUNK as u64)).map_err(|_| other())?;
        let mut data = Vec::new();
        for index in 0..total {
            let get = FileGet {
                conversation: conversation.to_owned(),
                id: file.id.clone(),
                index,
            };
            let chunk: FileChunk = self.ask(FILE_GET, get).await?;
            if chunk.total != total {
                return Err(other());
            }
            let bytes = unb64(&chunk.data)?;
            match &key {
                Some(key) if bytes.len() > 12 => {
                    let context = file_context(&file.id, index, total);
                    data.extend(key.decrypt(&context, &bytes[..12], &bytes[12..])?);
                }
                Some(_) => return Err(file_gone()),
                None => data.extend(bytes),
            }
            if data.len() as u64 > file.size {
                return Err(other());
            }
        }
        if b64(&Sha256::digest(&data)) != file.sha256 {
            return Err(other());
        }
        std::fs::write(&path, &data).map_err(broken)?;
        Ok(data)
    }

    /// The files of a message about to be sent, from what was put before.
    pub fn uploaded(&self, conversation: &str, ids: &[String]) -> Res<Vec<FileRef>> {
        let core = self.core();
        ids.iter()
            .map(|id| {
                core.store.upload(id, conversation)?.ok_or_else(|| {
                    ChatError::new("NOT_FOUND", "Add the file to this conversation first.")
                })
            })
            .collect()
    }

    /// Takes away a file that was put here and is sent in no message, on this machine and on the server. One that is not
    /// known is as good as gone.
    pub async fn drop_file(&self, id: &str) -> Res<()> {
        self.need_ready()?;
        check_id(id)?;
        let conversation = {
            let core = self.core();
            if core.store.is_sent(id)? {
                return Err(ChatError::new("FILE_IN_USE", "A message has this file."));
            }
            let Some(conversation) = core.store.upload_to(id)? else {
                return Ok(());
            };
            let _ = std::fs::remove_file(core.store.file_path(id)?);
            conversation
        };
        let id = id.to_owned();
        let drop = FileDrop {
            conversation,
            id: id.clone(),
        };
        match self.ask::<Value>(FILE_DROP, drop).await {
            // The server is away: it stays known here, for [`Self::sweep`].
            Err(error) if passing(&error) => Ok(()),
            // Or it does not know how, and keeps it.
            _ => self.core().store.drop_upload(&id),
        }
    }

    /// Takes away the files that were put here long ago and never sent. Only who put them can tell: the server can not
    /// read which files a private message has.
    pub async fn sweep(&self) -> Res<()> {
        let old = self.core().store.uploads_before(now_ms() - UNSENT_FOR)?;
        for id in old {
            match self.drop_file(&id).await {
                Err(error) if error.code == "FILE_IN_USE" => {
                    self.core().store.drop_upload(&id)?;
                }
                other => other?,
            }
        }
        Ok(())
    }

    /// The names of `people` that are not in the chat yet, so that a caller can say it before trying.
    pub fn need_in_chat(&self, people: &[String]) -> Res<()> {
        let core = self.core();
        match people.iter().find(|p| !core.people.contains_key(*p)) {
            Some(missing) => Err(not_in_chat(&core.display_name(missing))),
            None => Ok(()),
        }
    }
}

/// The name of a file as it can be shown and saved. Who sends one may call it anything: no path, nothing invisible,
/// and nothing that writes backwards to look like another kind of file.
pub fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let shown = |c: &char| {
        !c.is_control()
            && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let name: String = last.chars().filter(shown).take(200).collect();
    match name.trim() {
        "" | "." | ".." => "file".into(),
        name => name.into(),
    }
}

/// A message's text as content.
pub fn text(
    text: &str,
    thread: Option<String>,
    files: Vec<FileRef>,
    mentions: Vec<String>,
    agent: bool,
) -> Content {
    Content::Text(Text {
        text: text.trim_end().to_owned(),
        thread,
        files,
        mentions,
        agent,
        ..Text::default()
    })
}
