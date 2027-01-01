//! Runs one [`Machine`] a talk: the person's sound goes to the model that
//! talks and its voice to the app, what the harness and the side chat tell
//! comes through observers, and what the machine decides is done here.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use iii_sdk::errors::Error;
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, ObserverHandle, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::machine::{Effect, How, LinkEnd, Machine, NotSent, Rules, TurnEnd};
use super::mouth::loud;
use super::trouble::{self, Why};
use super::{Bill, Conversation, Speaker, TalkEvent, TalkOver, TalkState, prompt};
use crate::call::Approval;
use crate::call::driver::{
    READ_TIMEOUT_MS, SEND_TIMEOUT_MS, ask, dispose, observe, read_reply, ready, reply, text_of,
    waiting,
};
use crate::call::machine::Message;
use crate::functions::{AppState, schema_of};
use crate::line::Line;
use crate::problem::{Problem, Service};
use crate::router::code_in;
use crate::sent_from::{self, SentFrom};
use crate::session::now_ms;

/// The observers of a talk call it. Only their activations count.
pub const DELIVER_FN: &str = "voice::talk::deliver";

const TICK: Duration = Duration::from_millis(100);
/// How long an ended talk still answers `voice::talk::stop`, and a new one can
/// go on from it.
const REMEMBERED: Duration = Duration::from_secs(600);
/// Longest wait for the service's last word on what a talk cost.
const BILL_WAIT: Duration = Duration::from_secs(3);
/// Longest wait for a link to open.
const LINK_WAIT: Duration = Duration::from_secs(20);
/// A link's last sound and its answer come by two ways: how long one waits for
/// the other.
const ANSWER_WAIT: Duration = Duration::from_secs(20);
const LATE_FRAMES: Duration = Duration::from_secs(2);
/// The longest a talk may take, a minute under the router's own.
const TALK_TIMEOUT_MS: u64 = 3_660_000;
/// How long the words of an ended talk wait for the turn that runs.
const LEFTOVERS_WAIT: Duration = Duration::from_secs(180);
/// The same in a conversation of the person's own, whose turns are work.
const OWN_LEFTOVERS_WAIT: Duration = Duration::from_secs(1_800);
const LEFTOVERS_EVERY: Duration = Duration::from_secs(2);
/// Sound that came together leaves together, up to this.
const MOST_SOUND: usize = 96 * 1024;
/// Entries of the side chat that a talk begins with, and the most of each.
pub const BEFORE: usize = 12;
const BEFORE_CHARS: usize = 1_200;

/// What goes to the model that talks. No more of it: the talk ends.
#[derive(Debug, Clone, PartialEq)]
pub enum ToLink {
    Sound(Vec<u8>),
    Tell {
        id: String,
        how: How,
        of: Option<String>,
        text: String,
    },
    Mute,
    Unmute,
}

/// What comes from it. `Ended` is the last.
#[derive(Debug, Clone, PartialEq)]
pub enum FromLink {
    Sound(Vec<u8>),
    Heard(String),
    Spoken(String),
    Asks(String),
    /// Seconds billed.
    Used(f64),
    Ended(LinkEnd),
}

/// An open link.
#[derive(Debug)]
pub struct Link {
    pub to: mpsc::UnboundedSender<ToLink>,
    pub from: mpsc::UnboundedReceiver<FromLink>,
}

/// What the conversation is about, or did since.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Digest {
    pub text: Option<String>,
    /// Given back to hear only of what came after.
    pub position: Option<Value>,
    /// It waits for the person's answer, on its own screen.
    pub waits: bool,
}

/// Who answers words that were sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Took {
    /// This turn.
    Turn(String),
    /// One of their own, once the work before them has ended.
    Later,
}

/// What a talk needs from outside: a voice, its side chat, and the app.
#[async_trait]
pub trait World: Send + Sync + 'static {
    /// Open a link that knows this, oldest first. Charged from here on.
    async fn link(&self, history: Vec<Value>) -> Result<Link, Box<Problem>>;
    async fn digest(&self, after: Option<&Value>) -> Result<Digest, String>;
    /// What was said in the side chat until now.
    async fn before(&self) -> Vec<(Speaker, String)>;
    /// Send the person's words; answers the turn that takes them.
    async fn send(&self, text: &str, key: &str) -> Result<Took, NotSent>;
    async fn settle(&self, key: &str) -> Result<(), String>;
    async fn take_back(&self, key: &str) -> Result<bool, String>;
    /// Write a line of the talk. `false`: a turn runs.
    async fn said(
        &self,
        id: &str,
        who: Speaker,
        text: &str,
        answers: Option<&str>,
    ) -> Result<bool, String>;
    /// The messages of a turn.
    async fn reply(&self, turn: &str) -> Vec<Message>;
    async fn waiting(&self) -> Result<Vec<Approval>, String>;
    async fn emit(&self, event: TalkEvent);
}

type Opened = Result<(Link, Option<Value>), Box<Problem>>;

/// What happened, for the task that runs a talk.
#[derive(Debug)]
enum Note {
    Push {
        pcm: Vec<u8>,
        more: bool,
    },
    Hush(oneshot::Sender<u64>),
    End(TalkOver),
    Linked(Opened),
    Sent {
        number: u64,
        result: Result<Took, NotSent>,
    },
    TookBack {
        number: u64,
        taken: bool,
    },
    Wrote {
        id: String,
        written: bool,
    },
    /// The harness gave this message back.
    Returned(String),
    Messages(Vec<Message>),
    TurnBegan {
        turn: String,
        /// The message it runs, where its harness says it.
        entry: Option<String>,
    },
    TurnEnded {
        turn: String,
        end: TurnEnd,
    },
    Fetched {
        turn: String,
        messages: Vec<Message>,
    },
    /// Something may wait for the person, or not any more.
    Look,
    Looked(Vec<Approval>),
    News(Option<Digest>),
    /// The side chat was deleted.
    Gone,
}

/// The end of a talk, as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Over {
    pub reason: TalkOver,
    pub bill: Bill,
    /// The link is closed: the bill says no more.
    closed: bool,
}

pub struct Talk {
    pub id: String,
    /// What its app proves to be its app with.
    pub token: String,
    pub session_id: String,
    line: Line,
    notes: mpsc::UnboundedSender<Note>,
    observers: Vec<ObserverHandle>,
    state: watch::Receiver<TalkState>,
    over: watch::Receiver<Option<Over>>,
}

/// Why a talk cannot be used.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    NotFound,
    /// The token is not the talk's.
    Stranger,
    Ended(Over),
    Other(String),
}

impl Talk {
    fn ended(&self) -> Option<Over> {
        *self.over.borrow()
    }

    fn open(&self) -> Result<(), Refused> {
        self.ended()
            .map_or(Ok(()), |over| Err(Refused::Ended(over)))
    }

    /// Feed a chunk of the microphone; an empty one says that it is muted.
    pub async fn push(&self, seq: u64, pcm: Vec<u8>, more: bool) -> Result<TalkState, Refused> {
        self.open()?;
        let turn = self.line.turn(seq).await.map_err(Refused::Other)?;
        let _ = self.notes.send(Note::Push { pcm, more });
        drop(turn);
        self.open()?;
        Ok(*self.state.borrow())
    }

    /// "Stop talking". Answers the last event whose sound is still of what
    /// was cut.
    pub async fn hush(&self) -> Result<u64, Refused> {
        self.open()?;
        let (answer, answered) = oneshot::channel();
        let _ = self.notes.send(Note::Hush(answer));
        match answered.await {
            Ok(seq) => Ok(seq),
            Err(_) => Err(self.ended().map_or(Refused::NotFound, Refused::Ended)),
        }
    }

    /// End it, if it has not ended, and wait a little for its last bill.
    pub async fn end(&self, reason: TalkOver) -> Over {
        let _ = self.notes.send(Note::End(reason));
        let mut over = self.over.clone();
        let closed = over.wait_for(|over| over.is_some_and(|over| over.closed));
        let _ = tokio::time::timeout(BILL_WAIT, closed).await;
        self.ended().unwrap_or(Over {
            reason,
            bill: Bill::default(),
            closed: false,
        })
    }

    fn observed_by(&self, observer_id: &str) -> bool {
        self.observers.iter().any(|it| it.id() == observer_id)
    }
}

/// A talk ready to begin: everything was checked, and the person said yes.
pub struct Start {
    pub session_id: String,
    pub output_function_id: String,
    pub language: Option<String>,
    pub sample_rate: u32,
    /// Who talks.
    pub service: Service,
    pub model: String,
    pub voice: String,
    pub usd_per_minute: Option<f64>,
    /// The provider of the consulting model, when it has a yes.
    pub consult: Option<String>,
    /// The conversation's harness, by name.
    pub harness: String,
    pub idle_secs: f64,
    pub limit_secs: f64,
    /// The talk that it goes on from.
    pub continues: Option<String>,
    /// The talk is in this conversation, and not in a side chat of another.
    pub own: Option<Conversation>,
    /// What the person speaks on.
    pub from: Option<SentFrom>,
}

/// The talks of this worker: the open ones, and those that ended lately.
#[derive(Default)]
pub struct Talks {
    talks: std::sync::Mutex<HashMap<String, Arc<Talk>>>,
    /// Held while a talk takes a side chat over from another.
    starting: Mutex<()>,
}

impl Talks {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Talk>>> {
        self.talks.lock().expect("no panics under this lock")
    }

    /// The talk `id`, for its own app alone.
    pub fn get(&self, id: &str, token: &str) -> Result<Arc<Talk>, Refused> {
        let talk = self.lock().get(id).cloned().ok_or(Refused::NotFound)?;
        if talk.token != token {
            return Err(Refused::Stranger);
        }
        Ok(talk)
    }

    fn open_talks(&self) -> Vec<Arc<Talk>> {
        let talks = self.lock();
        let open = talks.values().filter(|talk| talk.ended().is_none());
        open.cloned().collect()
    }

    /// Start a talk, and answer once it is heard. An open one ends first, in
    /// whatever side chat and app it is: each is charged by the minute.
    pub async fn start(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        start: Start,
    ) -> Result<Arc<Talk>, String> {
        let _starting = self.starting.lock().await;
        for talk in self.open_talks() {
            talk.end(TalkOver::Replaced).await;
        }
        let continues = start.continues.as_ref().and_then(|id| {
            let talk = self.lock().get(id).cloned()?;
            (talk.session_id == start.session_id).then(|| talk.ended())?
        });
        let id = format!("k_{}", uuid::Uuid::new_v4().simple());
        let (notes, inbox) = mpsc::unbounded_channel();
        let (state_tx, state_rx) = watch::channel(TalkState::Connecting);
        let (over_tx, over) = watch::channel(None);
        let talk = Arc::new(Talk {
            id: id.clone(),
            token: uuid::Uuid::new_v4().simple().to_string(),
            session_id: start.session_id.clone(),
            line: Line::default(),
            notes: notes.clone(),
            observers: observe(&state.iii, &start.session_id, DELIVER_FN),
            state: state_rx,
            over,
        });
        // Known before its observers are active: they deliver to it by id.
        self.lock().insert(id.clone(), talk.clone());
        let forget = async || {
            self.lock().remove(&id);
            dispose(&talk.observers).await;
        };
        if let Err(error) = ready(&talk.observers).await {
            forget().await;
            return Err(format!("the conversation cannot be followed: {error}"));
        }
        let rules = Rules {
            sample_rate: start.sample_rate,
            idle_secs: start.idle_secs,
            limit_secs: start.limit_secs,
            usd_per_minute: start.usd_per_minute,
            before_secs: continues.map_or(0.0, |over| over.bill.seconds),
            own: start.own.is_some(),
        };
        let world: Arc<dyn World> = Arc::new(Chat {
            state: Arc::downgrade(state),
            iii: state.iii.clone(),
            // Whoever opened a side chat made it.
            exists: AtomicBool::new(start.own.is_none()),
            start,
        });
        let before = world.before().await;
        let opened = match open(&world, &before, Vec::new()).await {
            Ok(opened) => opened,
            Err(problem) => {
                forget().await;
                return Err((*problem).into());
            }
        };
        tracing::info!(talk_id = %id, "talk started");
        let machine = Machine::new(id.clone(), talk.session_id.clone(), rules);
        let (run_talk, talks) = (talk.clone(), Arc::downgrade(self));
        let run = Run::new(world, machine, notes, before, state_tx, over_tx);
        tokio::spawn(async move {
            run.run(opened, inbox).await;
            dispose(&run_talk.observers).await;
            tokio::time::sleep(REMEMBERED).await;
            if let Some(talks) = Weak::upgrade(&talks) {
                talks.lock().remove(&run_talk.id);
            }
        });
        Ok(talk)
    }

    /// End every talk: the worker is stopping.
    pub async fn stop_all(&self) {
        let mut ends = JoinSet::new();
        for talk in self.open_talks() {
            ends.spawn(async move { talk.end(TalkOver::Shutdown).await });
        }
        while ends.join_next().await.is_some() {}
    }

    /// One delivery of an observer of a talk.
    fn deliver(&self, observer_id: &str, function_id: &str, event: &Value) -> bool {
        let talks = self.lock();
        let Some(talk) = talks.values().find(|talk| talk.observed_by(observer_id)) else {
            return false;
        };
        if let Some(note) = read_event(function_id, event) {
            let _ = talk.notes.send(note);
        }
        true
    }
}

// -- the loop of one talk --------------------------------------------------

/// Open a link that knows the conversation, and what was said: before this
/// talk, and in it.
async fn open(
    world: &Arc<dyn World>,
    before: &[(Speaker, String)],
    said: Vec<(Speaker, String)>,
) -> Opened {
    let digest = world.digest(None).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "a talk begins without what its conversation is about");
        Digest::default()
    });
    let mut history = Vec::new();
    if let Some(text) = &digest.text {
        history.push(json!({ "role": "developer", "text": text }));
    }
    let said: Vec<_> = before.iter().cloned().chain(said).collect();
    let mut left = prompt::TAIL_CHARS;
    let from = said.iter().rposition(|(_, text)| {
        let chars = text.chars().count();
        let over = chars > left;
        left = left.saturating_sub(chars);
        over
    });
    for (who, text) in &said[from.map_or(0, |over| over + 1)..] {
        let role = match who {
            Speaker::Person => "user",
            Speaker::Voice => "assistant",
        };
        history.push(json!({ "role": role, "text": text }));
    }
    let link = world.link(history).await?;
    Ok((link, digest.position))
}

struct Run {
    world: Arc<dyn World>,
    machine: Machine,
    notes: mpsc::UnboundedSender<Note>,
    before: Vec<(Speaker, String)>,
    link: Option<Link>,
    muted: bool,
    started: Instant,
    /// How far the model knows the conversation.
    position: Option<Value>,
    waits: bool,
    asks_news: bool,
    look: Arc<Notify>,
    jobs: mpsc::UnboundedSender<Effect>,
    state: watch::Sender<TalkState>,
    over: watch::Sender<Option<Over>>,
}

impl Run {
    fn new(
        world: Arc<dyn World>,
        machine: Machine,
        notes: mpsc::UnboundedSender<Note>,
        before: Vec<(Speaker, String)>,
        state: watch::Sender<TalkState>,
        over: watch::Sender<Option<Over>>,
    ) -> Self {
        let (jobs, todo) = mpsc::unbounded_channel();
        tokio::spawn(harness(
            world.clone(),
            machine.talk_id().to_string(),
            todo,
            notes.clone(),
        ));
        let look = Arc::new(Notify::new());
        tokio::spawn(looks(world.clone(), Arc::downgrade(&look), notes.clone()));
        Self {
            world,
            machine,
            notes,
            before,
            link: None,
            muted: false,
            started: Instant::now(),
            position: None,
            waits: false,
            asks_news: false,
            look,
            jobs,
            state,
            over,
        }
    }

    async fn run(
        mut self,
        opened: (Link, Option<Value>),
        mut inbox: mpsc::UnboundedReceiver<Note>,
    ) {
        self.linked(Ok(opened));
        self.settle().await;
        let mut ticks = tokio::time::interval(TICK);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ended: Option<Instant> = None;
        let mut wrote = Instant::now();
        loop {
            let from = async {
                match &mut self.link {
                    Some(link) => link.from.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                Some(note) = inbox.recv() => {
                    self.clock();
                    self.take(note);
                }
                said = from => {
                    self.clock();
                    self.hear(said);
                }
                _ = ticks.tick() => {
                    self.clock();
                    self.machine.tick();
                }
            }
            self.settle().await;
            if self.machine.over().is_none() {
                continue;
            }
            let since = *ended.get_or_insert_with(Instant::now);
            let most = match self.machine.is_own() {
                true => OWN_LEFTOVERS_WAIT,
                false => LEFTOVERS_WAIT,
            };
            if self.link.is_none() && !self.machine.owes() || since.elapsed() > most {
                break;
            }
            // A turn may still run, and nothing is written between its steps.
            if wrote.elapsed() > LEFTOVERS_EVERY {
                wrote = Instant::now();
                self.machine.write_rest();
                self.settle().await;
            }
        }
        let bill = self.machine.bill();
        tracing::info!(talk_id = self.machine.talk_id(), reason = ?self.machine.over(),
            secs = bill.seconds, "talk ended");
    }

    fn clock(&mut self) {
        self.machine.at(self.started.elapsed().as_secs_f64());
    }

    fn take(&mut self, note: Note) {
        let machine = &mut self.machine;
        match note {
            Note::Push { pcm, more } => {
                machine.pushed(loud(&pcm), more);
                let muted = pcm.is_empty();
                if std::mem::replace(&mut self.muted, muted) != muted {
                    self.tell(if muted { ToLink::Mute } else { ToLink::Unmute });
                }
                if !muted {
                    self.tell(ToLink::Sound(pcm));
                }
            }
            Note::Hush(answer) => {
                let _ = answer.send(machine.hush());
            }
            Note::End(reason) => machine.end(reason),
            Note::Linked(opened) => self.linked(opened),
            Note::Sent { number, result } => match result {
                Ok(Took::Turn(turn)) => machine.sent(number, Ok(turn)),
                Ok(Took::Later) => machine.queued(number),
                Err(error) => machine.sent(number, Err(error)),
            },
            Note::TookBack { number, taken } => machine.took_back(number, taken),
            Note::Wrote { id, written } => machine.wrote(&id, written),
            Note::Returned(entry) => machine.returned(&entry),
            Note::Messages(messages) => machine.messages(messages),
            Note::TurnBegan { turn, entry } => machine.turn_began(&turn, entry.as_deref()),
            Note::TurnEnded { turn, end } => machine.turn_ended(&turn, end),
            Note::Fetched { turn, messages } => machine.fetched(&turn, messages),
            Note::Look => self.look.notify_one(),
            Note::Looked(waiting) => machine.waiting(waiting),
            Note::News(digest) => {
                self.asks_news = false;
                let Some(digest) = digest else { return };
                self.position = digest.position.or(self.position.take());
                if let Some(text) = &digest.text {
                    machine.news(text);
                }
                if std::mem::replace(&mut self.waits, digest.waits) != digest.waits {
                    machine.news(match digest.waits {
                        true => prompt::IT_WAITS,
                        false => prompt::IT_GOES_ON,
                    });
                }
            }
            Note::Gone => machine.end(TalkOver::ChatGone),
        }
    }

    fn tell(&self, what: ToLink) {
        if let Some(link) = &self.link {
            let _ = link.to.send(what);
        }
    }

    fn linked(&mut self, opened: Opened) {
        match opened {
            // It came too late: nobody holds it, and it closes.
            Ok(_) if self.machine.over().is_some() => {}
            Ok((link, position)) => {
                self.link = Some(link);
                self.position = position;
                self.machine.linked();
                if self.muted {
                    self.tell(ToLink::Mute);
                }
            }
            Err(problem) => self.machine.link_ended(LinkEnd {
                seconds: None,
                settled: true,
                refused: false,
                problem: Some(problem),
            }),
        }
    }

    fn hear(&mut self, said: Option<FromLink>) {
        let machine = &mut self.machine;
        match said {
            Some(FromLink::Sound(mut sound)) => {
                // What came together leaves together.
                while sound.len() < MOST_SOUND
                    && let Some(link) = &mut self.link
                    && let Ok(next) = link.from.try_recv()
                {
                    match next {
                        FromLink::Sound(more) => sound.extend(more),
                        next => {
                            machine.sound(sound);
                            return self.hear(Some(next));
                        }
                    }
                }
                machine.sound(sound);
            }
            Some(FromLink::Heard(text)) => machine.heard(&text),
            Some(FromLink::Spoken(text)) => machine.spoken(&text),
            Some(FromLink::Asks(id)) => machine.asks(id),
            Some(FromLink::Used(seconds)) => machine.used(seconds),
            Some(FromLink::Ended(end)) => {
                self.link = None;
                machine.link_ended(end);
            }
            // It broke, and did not even say so.
            None => {
                self.link = None;
                machine.link_ended(LinkEnd {
                    seconds: None,
                    settled: false,
                    refused: false,
                    problem: None,
                });
            }
        }
    }

    /// Tell the app what followed, and do what is to be done.
    async fn settle(&mut self) {
        let (events, effects) = self.machine.take();
        let _ = self.state.send_replace(self.machine.state());
        if let Some(reason) = self.machine.over() {
            let over = Over {
                reason,
                bill: self.machine.bill(),
                closed: self.link.is_none(),
            };
            self.over
                .send_if_modified(|told| told.replace(over) != Some(over));
        }
        for mut event in events {
            event.timestamp_ms = now_ms();
            self.world.emit(event).await;
        }
        for effect in effects {
            self.carry_out(effect);
        }
    }

    fn carry_out(&mut self, effect: Effect) {
        let (world, notes) = (self.world.clone(), self.notes.clone());
        match effect {
            Effect::Tell { id, how, of, text } => self.tell(ToLink::Tell { id, how, of, text }),
            Effect::Send { .. }
            | Effect::Settle(_)
            | Effect::TakeBack(_)
            | Effect::Write { .. } => {
                let _ = self.jobs.send(effect);
            }
            Effect::Fetch(turn) => {
                tokio::spawn(async move {
                    let messages = world.reply(&turn).await;
                    let _ = notes.send(Note::Fetched { turn, messages });
                });
            }
            Effect::Look => self.look.notify_one(),
            Effect::News => {
                if std::mem::replace(&mut self.asks_news, true) {
                    return;
                }
                let after = self.position.clone();
                tokio::spawn(async move {
                    let news = world.digest(after.as_ref()).await;
                    let _ = notes.send(Note::News(news.ok()));
                });
            }
            Effect::Link => {
                let (before, said) = (self.before.clone(), self.machine.tail());
                tokio::spawn(async move {
                    let opened = open(&world, &before, said).await;
                    let _ = notes.send(Note::Linked(opened));
                });
            }
            Effect::CloseLink => {
                if let Some(link) = &mut self.link {
                    // Nothing goes in any more, and the last bill comes out.
                    link.to = mpsc::unbounded_channel().0;
                }
            }
        }
    }
}

/// What the harness does for a talk, one after the other: a send, what makes
/// it whole or takes it back, and the lines around it.
async fn harness(
    world: Arc<dyn World>,
    talk_id: String,
    mut todo: mpsc::UnboundedReceiver<Effect>,
    notes: mpsc::UnboundedSender<Note>,
) {
    let key = |number: u64| format!("{talk_id}-{number}");
    let mut never_sent = HashSet::new();
    while let Some(job) = todo.recv().await {
        let note = match job {
            Effect::Send { number, text } => {
                let result = world.send(&text, &key(number)).await;
                if result.is_err() {
                    never_sent.insert(number);
                }
                Note::Sent { number, result }
            }
            Effect::Settle(number) => {
                if let Err(error) = world.settle(&key(number)).await {
                    // It waits, then says that it could not.
                    tracing::warn!(%error, "the words of a talk were not settled");
                }
                continue;
            }
            Effect::TakeBack(number) => {
                let taken = match world.take_back(&key(number)).await {
                    _ if never_sent.contains(&number) => true,
                    Ok(taken) => taken,
                    Err(error) => {
                        tracing::warn!(%error, "the words of a talk were not taken back");
                        false
                    }
                };
                Note::TookBack { number, taken }
            }
            Effect::Write {
                id,
                who,
                text,
                answers,
            } => {
                let wrote = world.said(&id, who, &text, answers.as_deref()).await;
                let written = wrote.unwrap_or_else(|error| {
                    tracing::warn!(%error, "a line of a talk was not written");
                    false
                });
                Note::Wrote { id, written }
            }
            _ => continue,
        };
        let _ = notes.send(note);
    }
}

/// Look at what waits for the person, one look at a time.
async fn looks(world: Arc<dyn World>, look: Weak<Notify>, notes: mpsc::UnboundedSender<Note>) {
    while let Some(asked) = look.upgrade() {
        let _ = tokio::time::timeout(Duration::from_secs(5), asked.notified()).await;
        // Also without being told: an event of it may be lost, and what is said
        // over a card must reach nobody.
        if let Ok(waiting) = world.waiting().await {
            let _ = notes.send(Note::Looked(waiting));
        }
    }
}

// -- iii -------------------------------------------------------------------

/// The real world of a talk.
struct Chat {
    state: Weak<AppState>,
    iii: Arc<IIIClient>,
    start: Start,
    /// The conversation is there. From then on nothing of the talk makes it:
    /// one that the person deletes stays deleted.
    exists: AtomicBool,
}

impl Chat {
    async fn ask(&self, function_id: &str, mut payload: Value) -> Result<Value, String> {
        payload["session_id"] = json!(self.start.session_id);
        ask(&self.iii, function_id, payload, READ_TIMEOUT_MS).await
    }

    /// Make a conversation of the person's own that has no message yet, as its
    /// first one would: what is said before that is in it too.
    async fn made(&self) -> Result<(), String> {
        let Some(own) = &self.start.own else {
            return Ok(());
        };
        if self.exists.load(Ordering::Relaxed) {
            return Ok(());
        }
        let payload = json!({
            "harness": own.send["harness"],
            "title": own.send["session"]["title"],
            "metadata": own.send["session"]["metadata"],
        });
        self.ask("session::ensure", payload).await?;
        self.exists.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn message(&self) -> Value {
        let Some(own) = &self.start.own else {
            let mut options = json!({
                // A talk never brings a deleted side chat back.
                "require_existing_session": true,
                // Words said must not go past what waits for a tap, and nothing
                // that acts runs for half a phrase.
                "voice": { "returnable": true, "settles": true },
            });
            if let Some(provider) = &self.start.consult {
                options["consult"] = json!({ "agreed": provider });
            }
            sent_from::put(self.start.from.as_ref(), &mut options);
            return json!({ "session_id": self.start.session_id, "options": options });
        };
        let mut message = json!(own.send);
        if !message["options"].is_object() {
            message["options"] = json!({});
        }
        message["options"]["voice"] = json!({ "returnable": true });
        sent_from::put(self.start.from.as_ref(), &mut message["options"]);
        if self.exists.load(Ordering::Relaxed) {
            message["options"]["require_existing_session"] = json!(true);
        }
        message
    }

    fn problem(&self, why: Why) -> Box<Problem> {
        Box::new(trouble::problem(self.start.service.clone(), why))
    }

    fn failed(&self, error: &str) -> Box<Problem> {
        let why = trouble::why(error);
        tracing::warn!(?why, "a link of a talk failed");
        self.problem(why)
    }
}

fn is_started(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|it| it["type"] == json!("started"))
}

/// One message of the voice's stream.
fn read_said(text: &str) -> Option<FromLink> {
    let message: Value = serde_json::from_str(text).ok()?;
    let words = || text_of(&message, "text");
    match message["type"].as_str()? {
        "heard" => Some(FromLink::Heard(words()?)),
        "spoken" => Some(FromLink::Spoken(words()?)),
        "asks" => Some(FromLink::Asks(text_of(&message, "id")?)),
        "usage" => Some(FromLink::Used(message["seconds"].as_f64()?)),
        "note" => {
            let code = message["code"].as_str().unwrap_or_default();
            tracing::warn!(code, "the model that talks had a problem");
            None
        }
        _ => None,
    }
}

#[async_trait]
impl World for Chat {
    async fn link(&self, history: Vec<Value>) -> Result<Link, Box<Problem>> {
        let start = &self.start;
        let pipes = tokio::try_join!(self.iii.pipe(), self.iii.pipe());
        let (say, voice) = pipes.map_err(|error| self.failed(&error.to_string()))?;
        let language = start.language.as_deref();
        let instructions = match &start.own {
            Some(own) => prompt::own_instructions(&own.name, &own.harness_name, language),
            None => prompt::instructions(&start.harness, language),
        };
        let payload = json!({
            "provider": start.service.id,
            "model": start.model,
            "voice": start.voice,
            "instructions": instructions,
            "history": history,
            "sample_rate": start.sample_rate,
            "input": say.input,
            "output": voice.output,
        });
        let iii = self.iii.clone();
        let mut talk = tokio::spawn(async move {
            iii.call(CallRequest {
                function_id: "router::talk".into(),
                payload,
                action: None,
                timeout_ms: Some(TALK_TIMEOUT_MS),
            })
            .await
            .map_err(|error| error.to_string())
        });
        let mut frames = voice.input.frames();
        let started = async {
            while let Some(Ok(frame)) = frames.next().await {
                if matches!(&frame, ChannelItem::Text(text) if is_started(text)) {
                    return;
                }
            }
            // It ended: the call says why.
            std::future::pending().await
        };
        let opened = tokio::select! {
            opened = tokio::time::timeout(LINK_WAIT, started) => {
                opened.map_err(|_| "provider/upstream_transient: late".to_string())
            }
            ended = &mut talk => Err(match ended {
                Ok(Err(error)) => error,
                _ => "it ended before it began".to_string(),
            }),
        };
        if let Err(error) = opened {
            let _ = say.output.close().await;
            voice.input.cancel().await;
            return Err(self.failed(&error));
        }

        let (to, mut told) = mpsc::unbounded_channel();
        let (heard, from) = mpsc::unbounded_channel();
        let mouth = say.output;
        tokio::spawn(async move {
            while let Some(what) = told.recv().await {
                let sent = match what {
                    ToLink::Sound(pcm) => mouth.write(&pcm).await,
                    ToLink::Mute => mouth.send(&json!({ "type": "mute" })).await,
                    ToLink::Unmute => mouth.send(&json!({ "type": "unmute" })).await,
                    ToLink::Tell { id, how, of, text } => {
                        let message = json!({ "type": "tell", "id": id, "how": how.name(),
                            "for": of, "text": text });
                        mouth.send(&message).await
                    }
                };
                if sent.is_err() {
                    break;
                }
            }
            let _ = mouth.close().await;
        });
        let service = start.service.clone();
        tokio::spawn(async move {
            let ear = voice.input;
            let mut end = None;
            loop {
                let frame = tokio::select! {
                    frame = frames.next() => frame,
                    ended = &mut talk, if end.is_none() => {
                        end = Some(ended);
                        continue;
                    }
                    // Whoever wrote it may be gone without closing it.
                    () = tokio::time::sleep(LATE_FRAMES), if end.is_some() => break,
                };
                let said = match frame {
                    Some(Ok(ChannelItem::Binary(pcm))) => Some(FromLink::Sound(pcm)),
                    Some(Ok(ChannelItem::Text(text))) => read_said(&text),
                    _ => break,
                };
                if said.is_some_and(|said| heard.send(said).is_err()) {
                    // A voice that nobody hears any more is not to be paid for.
                    ear.cancel().await;
                    return;
                }
            }
            if end.is_none() {
                end = tokio::time::timeout(ANSWER_WAIT, talk).await.ok();
            }
            let end = match end {
                Some(Ok(end)) => end,
                _ => Err("provider/upstream_transient: it did not say how it ended".into()),
            };
            let _ = heard.send(FromLink::Ended(link_end(end, service)));
        });
        Ok(Link { to, from })
    }

    async fn digest(&self, after: Option<&Value>) -> Result<Digest, String> {
        if let Some(own) = &self.start.own {
            return Ok(Digest {
                text: after.is_none().then(|| own.brief.clone()),
                ..Digest::default()
            });
        }
        let payload = json!({ "after": after });
        let told = self.ask("harness::side-chat::digest", payload).await?;
        Ok(Digest {
            text: text_of(&told, "text"),
            position: Some(told["position"].clone()).filter(|position| !position.is_null()),
            waits: told["waits_for_person"] == json!(true),
        })
    }

    async fn before(&self) -> Vec<(Speaker, String)> {
        let payload = json!({ "limit": BEFORE });
        let page = self.ask("session::messages-tail", payload).await;
        if page.is_ok() {
            self.exists.store(true, Ordering::Relaxed);
        }
        let page = page.unwrap_or_default();
        let items = page["messages"].as_array().into_iter().flatten();
        items.filter_map(read_before).collect()
    }

    async fn send(&self, text: &str, key: &str) -> Result<Took, NotSent> {
        let mut payload = self.message();
        payload["message"] = json!(text);
        payload["idempotency_key"] = json!(key);
        let failed = |error: &str| match &self.start.own {
            Some(own) => not_taken(&own.harness_name, error),
            None => look_up_failed(error),
        };
        let answer = ask(&self.iii, "harness::send", payload, SEND_TIMEOUT_MS).await;
        let answer = answer.map_err(|error| {
            let has = |sign: &str| error.contains(sign);
            if has("waits_for_person") {
                NotSent::Waits
            } else if has("session/not_found") || has("needs an existing session_id") {
                NotSent::Gone
            } else {
                NotSent::Failed(Box::new(failed(&error)))
            }
        })?;
        self.exists.store(true, Ordering::Relaxed);
        read_took(&answer).ok_or_else(|| NotSent::Failed(Box::new(failed("no turn"))))
    }

    async fn settle(&self, key: &str) -> Result<(), String> {
        let payload = json!({ "key": key });
        self.ask("harness::side-chat::settle", payload)
            .await
            .map(drop)
    }

    async fn take_back(&self, key: &str) -> Result<bool, String> {
        let payload = json!({ "session_id": self.start.session_id, "key": key });
        // It waits for the turn to stop.
        let function_id = "harness::side-chat::take-back";
        let answer = ask(&self.iii, function_id, payload, SEND_TIMEOUT_MS).await?;
        Ok(answer["taken"] == json!(true))
    }

    async fn said(
        &self,
        id: &str,
        who: Speaker,
        text: &str,
        answers: Option<&str>,
    ) -> Result<bool, String> {
        self.made().await?;
        let mut payload = json!({ "id": id, "text": text, "by": match who {
            Speaker::Person => "person",
            Speaker::Voice => "voice",
        } });
        if self.start.own.is_some() {
            payload["own"] = json!(true);
        }
        if who == Speaker::Voice {
            payload["model"] = json!(self.start.model);
            payload["provider"] = json!(self.start.service.id);
            payload["answers"] = json!(answers);
        }
        let answer = self.ask("harness::side-chat::said", payload).await?;
        Ok(answer["written"] == json!(true))
    }

    async fn reply(&self, turn: &str) -> Vec<Message> {
        reply(&self.iii, &self.start.session_id, turn).await
    }

    async fn waiting(&self) -> Result<Vec<Approval>, String> {
        waiting(&self.iii, &self.start.session_id).await
    }

    async fn emit(&self, event: TalkEvent) {
        if let Some(state) = self.state.upgrade() {
            let app = &self.start.output_function_id;
            state.emitter.deliver_direct(app, &event).await;
        }
    }
}

/// Which turn a send went to. One that waits in the queue joins the turn that
/// runs where the harness says that it was merged.
fn read_took(answer: &Value) -> Option<Took> {
    if answer["queued"] == json!(true) && answer["merged"] != json!(true) {
        return Some(Took::Later);
    }
    text_of(answer, "turn_id").map(Took::Turn)
}

/// Why the agent of a conversation of the person's own did not take one.
fn not_taken(harness: &str, error: &str) -> Problem {
    let code = "not_taken";
    tracing::warn!(code, %error, "a request of a talk was not taken");
    let message = format!("{harness} could not take this. Ask again, or type it in the chat.");
    Problem::new(code, message, &[])
}

/// Why the side chat's agent did not take a request.
fn look_up_failed(error: &str) -> Problem {
    use crate::problem::WayOut;
    let (code, message, ways_out): (_, _, &[WayOut]) = if error.contains("side_chat_no_model") {
        (
            "side_chat_no_model",
            "The model that looks things up is not available. Choose another in the side chat.",
            &[WayOut::Choose],
        )
    } else {
        (
            "look_up_failed",
            "The side chat could not look this up. Ask again, or type it.",
            &[],
        )
    };
    tracing::warn!(code, "a request of a talk was not taken");
    Problem::new(code, message, ways_out)
}

/// How `router::talk` ended.
fn link_end(end: Result<Value, String>, service: Service) -> LinkEnd {
    let told = match end {
        Ok(told) => told,
        Err(error) => {
            // Its code alone: the words may repeat what was said.
            let code = code_in(&error).unwrap_or("none");
            tracing::warn!(code, "the link of a talk ended with an error");
            let why = match trouble::why(&error) {
                _ if code == "provider/invalid_input" => Why::Broke,
                Why::Offline | Why::Failed => Why::Lost,
                why => why,
            };
            return LinkEnd {
                seconds: None,
                settled: false,
                refused: false,
                problem: Some(Box::new(trouble::problem(service, why))),
            };
        }
    };
    let refused = told["reason"] == json!("content");
    let why = if refused { Why::Refused } else { Why::Lost };
    LinkEnd {
        seconds: told["seconds"].as_f64(),
        settled: told["confirmed"] == json!(true),
        refused,
        problem: Some(Box::new(trouble::problem(service, why))),
    }
}

/// An entry of the side chat that a talk begins with.
fn read_before(item: &Value) -> Option<(Speaker, String)> {
    let message = &item["message"];
    let (who, text) = match message["role"].as_str()? {
        "assistant" => (Speaker::Voice, read_reply(item, false)?.text),
        "user" => {
            let blocks = message["content"].as_array().into_iter().flatten();
            let texts = blocks
                .filter(|block| block["type"] == json!("text"))
                .filter_map(|block| block["text"].as_str());
            (Speaker::Person, texts.collect::<Vec<_>>().join("\n"))
        }
        _ => return None,
    };
    let text: String = text.trim().chars().take(BEFORE_CHARS).collect();
    (!text.is_empty()).then_some((who, text))
}

/// What an event of the harness or of the session tells a talk.
fn read_event(function_id: &str, event: &Value) -> Option<Note> {
    match function_id {
        "session::on-message-added" => Some(Note::Messages(vec![read_reply(event, true)?])),
        "session::on-message-updated" => {
            // An edit of an old message is not something the agent says now.
            let now = event["message"]["streaming"] == json!(true);
            Some(Note::Messages(vec![read_reply(event, now)?]))
        }
        "harness::on-turn-started" => Some(Note::TurnBegan {
            turn: text_of(event, "turn_id")?,
            entry: text_of(event, "entry_id"),
        }),
        "harness::on-turn-completed" => Some(Note::TurnEnded {
            turn: text_of(event, "turn_id")?,
            end: turn_end(event),
        }),
        "harness::on-needs-you" => Some(Note::Look),
        "harness::on-message-returned" => Some(Note::Returned(text_of(event, "entry_id")?)),
        "session::on-deleted" => Some(Note::Gone),
        _ => None,
    }
}

/// How a turn of `harness::on-turn-completed` ended. Claude Code's ends as its
/// card opens, and iii's when its agent asks something: the tap begins another.
/// One that waits for the person in the middle, as iii at a call that needs
/// their yes and Codex always, has not ended.
fn turn_end(event: &Value) -> TurnEnd {
    match event["status"].as_str() {
        Some("failed") => TurnEnd::Failed,
        Some("completed") if event["open_asks"].as_u64() > Some(0) => TurnEnd::Asks,
        _ if event["terminal"] == json!(false) => TurnEnd::GoesOn,
        _ => TurnEnd::Whole,
    }
}

/// What an observer of a talk delivers.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct Delivery {
    /// The function that was observed.
    function_id: String,
    /// What it answered: the event.
    output: Value,
}

#[derive(Serialize, JsonSchema)]
struct Delivered {
    /// Whether a talk took it.
    ok: bool,
}

/// Register the function the observers of the talks call. It trusts the
/// activation, which only iii stamps, never the payload: nobody else may put
/// words in the agent's mouth.
pub fn register(iii: &IIIClient, talks: Arc<Talks>) {
    iii.register_function(
        DELIVER_FN,
        RegisterFunction::new_async(move |event: Value| {
            let talks = talks.clone();
            async move {
                let observer_id = iii_sdk::current_invocation()
                    .and_then(|ctx| ctx.activation)
                    .map(|activation| activation.observer_id);
                let ok = observer_id.is_some_and(|observer_id| {
                    let function_id = event["function_id"].as_str().unwrap_or_default();
                    talks.deliver(&observer_id, function_id, &event["output"])
                });
                Ok::<Delivered, Error>(Delivered { ok })
            }
        })
        .description(
            "Internal: the events of a side chat, delivered to the talk that follows it. \
             Answers only the activations of the talk's own observers.",
        )
        .request_format(json!(schema_of::<Delivery>()))
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

#[cfg(test)]
mod tests;
