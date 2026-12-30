//! Runs one [`Machine`] a call: the person's audio goes to a dictation
//! session of its own, the harness's events come through observers, and
//! what the machine decides is sent, stopped and read aloud here.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::machine::{Effect, Machine, Message, Sound, idempotency_key};
use super::{Approval, CallEvent, CallState, CallTurn, EndReason, Playing};
use crate::agreed::{self, Agreed, BySide};
use crate::config::{SttBackend, WorkerConfig};
use crate::events::{EventKind, TranscriptEvent, TranscriptKind};
use crate::functions::speak;
use crate::functions::{AppState, schema_of};
use crate::line::Line;
use crate::problem::{Problem, Side};
use crate::sent_from::{self, SentFrom};
use crate::session::{self, Output, Session, Sessions, TakenBack, now_ms};
use crate::speech_text::TextFormat;

/// The observers of a call call it. Only their activations count.
pub const DELIVER_FN: &str = "voice::call::deliver";

const TICK: Duration = Duration::from_millis(250);
/// How long an ended call still answers `voice::call::stop`.
const REMEMBERED: Duration = Duration::from_secs(600);
/// Longest wait for a turn to stop.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// Longest wait for the last words of a call to be written.
const LAST_WORDS_WAIT: Duration = Duration::from_secs(3);
/// Longest wait for the end of a call: what is left of it goes on by itself.
const END_WAIT: Duration = Duration::from_secs(12);
const OBSERVE_WAIT: Duration = Duration::from_secs(5);
pub(crate) const READ_TIMEOUT_MS: u64 = 5_000;
pub(crate) const SEND_TIMEOUT_MS: u64 = 30_000;
/// Messages read back when a turn ends.
const TAIL: usize = 30;
/// The agent's own bookkeeping: no work the person waits for. A question comes
/// as what waits for them.
const NOT_WORK: [&str; 3] = ["harness::ask", "harness::set-description", "harness::todo"];

/// Why a send did not arrive.
#[derive(Debug, Clone, PartialEq)]
pub struct SendError {
    pub message: String,
    /// The side chat does not exist any more.
    pub gone: bool,
    /// Something in it waits for the person's tap.
    pub waits: bool,
}

/// What a call needs from outside: its side chat, a voice, and the app.
#[async_trait]
pub trait World: Send + Sync + 'static {
    /// Send the person's words; answers the turn that takes them.
    async fn send(&self, text: &str, key: &str, heard: Option<&str>) -> Result<String, SendError>;
    /// Stop a turn, or whatever runs, and wait until it has stopped. `false`:
    /// it still ran when the wait was over.
    async fn stop(&self, turn_id: Option<&str>) -> bool;
    /// The turn that runs.
    async fn running(&self) -> Result<Option<String>, String>;
    /// What waits for the person.
    async fn waiting(&self) -> Result<Vec<Approval>, String>;
    /// The messages of a turn.
    async fn reply(&self, turn_id: &str) -> Vec<Message>;
    async fn speak(&self, text: &str) -> Result<Sound, String>;
    async fn emit(&self, event: CallEvent);
    /// Hear no more, and write what was said until now. The last of its words
    /// closes the channel they come through.
    async fn hear_out(&self);
}

/// What happened, for the task that runs a call.
#[derive(Debug)]
enum Note {
    Audio {
        audible: bool,
        playing: Option<Playing>,
        answer: oneshot::Sender<CallState>,
    },
    Cut {
        playing: Option<Playing>,
        answer: oneshot::Sender<Cut>,
    },
    End(EndReason),
    Sent {
        number: u64,
        result: Result<String, SendError>,
    },
    /// Words the harness did not take: something waits for the person.
    Held {
        number: u64,
        waits: Option<Vec<Approval>>,
    },
    /// Words the harness gave back: something began to wait for the person
    /// before the agent read this message.
    Returned(String),
    Undelivered {
        entry_id: String,
        waits: Option<Vec<Approval>>,
    },
    /// What a cut stops has stopped, or nobody waits for it any more.
    CutDone {
        heard: Option<String>,
        stopped: bool,
        answer: oneshot::Sender<Cut>,
    },
    Sound {
        index: u64,
        result: Result<Sound, String>,
    },
    Messages(Vec<Message>),
    ToolDone(String),
    /// The side chat was deleted.
    Gone,
    TurnStarted(String),
    TurnEnded {
        turn_id: String,
        error: Option<String>,
    },
    /// Something may wait for the person, or not any more.
    Look,
    Looked {
        asked: f64,
        running: Option<Option<String>>,
        waiting: Option<Vec<Approval>>,
    },
}

/// How a cut went, for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub state: CallState,
    /// How far what was being said was heard.
    pub heard: Option<String>,
    /// Nothing of the agent goes on in the side chat.
    pub stopped: bool,
}

/// The stops of one cut.
#[derive(Default)]
struct Stops {
    /// The cut was answered without them: a message that came to the side chat
    /// since then may have joined the turn, and must not be stopped with it.
    given_up: AtomicBool,
    /// A turn went on all the same.
    failed: AtomicBool,
}

/// A send or a stop: one at a time, in order.
enum Job {
    Stop(String, Arc<Stops>),
    /// Stop the turn that took send number so.
    StopSend(u64, Arc<Stops>),
    /// Stop what the last cut left running.
    StopLeft(Arc<Stops>),
    /// Say when everything before it is done.
    Tell(oneshot::Sender<()>),
    Send {
        number: u64,
        text: String,
        heard: Option<String>,
    },
}

/// Where the sends of a call pass, until it ends.
#[derive(Default)]
struct Door {
    closed: bool,
    /// The last send that left.
    last: u64,
}

impl Door {
    /// Whether send `number` leaves.
    fn pass(door: &std::sync::Mutex<Self>, number: u64) -> bool {
        let mut door = door.lock().expect("no panics under this lock");
        if !door.closed {
            door.last = number;
        }
        !door.closed
    }

    /// No other send leaves. Answers the last that did.
    fn close(door: &std::sync::Mutex<Self>) -> u64 {
        let mut door = door.lock().expect("no panics under this lock");
        door.closed = true;
        door.last
    }
}

/// What a call had at its end.
struct Left {
    /// A turn, as far as the call knows.
    working: bool,
    /// Something that waited for the person.
    waits: bool,
    chat_gone: bool,
}

/// What hears the person. Its reader closes once nothing writes any more.
struct Ear {
    session: Arc<Mutex<Session>>,
}

/// What a call was, once it is over.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub reason: EndReason,
    pub duration_secs: f64,
    pub turns: Vec<CallTurn>,
    /// `turns` has every message that was sent.
    pub complete: bool,
}

pub struct Call {
    pub id: String,
    /// What its app proves to be its app with: `voice::on-call` tells
    /// everybody the id.
    pub token: String,
    pub session_id: String,
    /// The dictation session that hears the person, until the call ends.
    ear: Mutex<Option<Ear>>,
    /// Of all the sessions that hear them in it.
    taken_back: TakenBack,
    /// Listening was turned off in the middle of it.
    off: AtomicBool,
    line: Line,
    notes: mpsc::UnboundedSender<Note>,
    observers: Vec<ObserverHandle>,
    /// Set as soon as it ends.
    over: watch::Receiver<Option<Summary>>,
    /// Set once its last turn has stopped too.
    done: watch::Receiver<bool>,
}

/// What a push answers.
pub struct Pushed {
    pub queued_ms: u32,
    pub state: CallState,
}

/// Why a call cannot be used.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    NotFound,
    /// The token is not the call's.
    Stranger,
    Ended(EndReason, f64),
    Other(String),
}

impl Call {
    fn ended(&self) -> Option<Refused> {
        self.over
            .borrow()
            .as_ref()
            .map(|summary| Refused::Ended(summary.reason, summary.duration_secs))
    }

    async fn answer<T>(&self, answer: oneshot::Receiver<T>) -> Result<T, Refused> {
        if let Ok(answer) = answer.await {
            return Ok(answer);
        }
        // Its task is gone, or about to be: then it is saying why.
        let _ = self.over.clone().wait_for(Option::is_some).await;
        Err(self.gone())
    }

    fn gone(&self) -> Refused {
        self.ended()
            .unwrap_or(Refused::Ended(EndReason::Failed, 0.0))
    }

    /// Feed a chunk of audio. `done` closes the sentence of the person now,
    /// and so does an empty chunk: a muted microphone never falls silent.
    pub async fn push(
        &self,
        state: &AppState,
        seq: u64,
        pcm16_base64: &str,
        playing: Option<Playing>,
        done: bool,
    ) -> Result<Pushed, Refused> {
        if let Some(ended) = self.ended() {
            return Err(ended);
        }
        let samples = session::decode(pcm16_base64).map_err(Refused::Other)?;
        if self.turned_off(&state.sessions).await {
            return Err(Refused::Other(Problem::off(Side::Listening).into()));
        }
        let turn = self.line.turn(seq).await.map_err(Refused::Other)?;
        let mut hears = self.ear.lock().await;
        let Some(ear) = hears.as_mut() else {
            drop((hears, turn));
            // Its last words are being written: then it is saying why it ended.
            let _ = self.over.clone().wait_for(Option::is_some).await;
            return Err(self.gone());
        };
        let muted = samples.is_empty();
        let heard = state
            .sessions
            .feed(&ear.session, seq, samples)
            .await
            .map_err(Refused::Other)?;
        let closes = done || (muted && heard.unwritten);
        if closes {
            let next = state
                .sessions
                .open_next(&ear.session)
                .await
                .map_err(Refused::Other)?;
            let said = std::mem::replace(&mut ear.session, next);
            let sessions = state.sessions.clone();
            // Its last event tells the call that nothing more comes.
            tokio::spawn(async move { sessions.close(&said, false, "done").await });
        }
        drop(hears);
        let (answer, answered) = oneshot::channel();
        let note = Note::Audio {
            audible: heard.speaking && !closes,
            playing,
            answer,
        };
        let _ = self.notes.send(note);
        // The next chunk is told after this one.
        drop(turn);
        Ok(Pushed {
            queued_ms: heard.queued_ms,
            state: self.answer(answered).await?,
        })
    }

    /// Stop what is being said, and wait until the agent's turn has stopped, or
    /// for as long as somebody would: a message sent before that would join
    /// the turn and stop with it.
    pub async fn cut(&self, playing: Option<Playing>) -> Result<Cut, Refused> {
        let (answer, answered) = oneshot::channel();
        let _ = self.notes.send(Note::Cut { playing, answer });
        self.answer(answered).await
    }

    /// End the call, if it has not ended, and wait until its turn has too, or
    /// for as long as somebody would wait for the answer. What it answers when
    /// the call has not told its end by then is not complete.
    pub async fn end(&self, reason: EndReason) -> Summary {
        let _ = tokio::time::timeout(END_WAIT, self.finish(reason)).await;
        self.over.borrow().clone().unwrap_or(Summary {
            reason,
            duration_secs: 0.0,
            turns: Vec::new(),
            complete: false,
        })
    }

    /// What the person says and nobody wrote yet goes to nobody, and is not in
    /// the account of the call. For one that ends, or that has ended.
    pub fn take_back(&self) {
        self.taken_back.say();
    }

    /// Nobody is to listen any more, by the settings: they were turned off, or
    /// the service was taken out. Then what is held goes to nobody either. It
    /// stays so for this call when another is chosen: what it said is dropped,
    /// and it must not seem to hear.
    async fn turned_off(&self, sessions: &Sessions) -> bool {
        if sessions.config().await.stt.backend == SttBackend::Off {
            self.off.store(true, Ordering::SeqCst);
            self.take_back();
        }
        self.off.load(Ordering::SeqCst)
    }

    /// Whether `agreed` has no yes to who hears the person now.
    async fn heard_without(&self, iii: &IIIClient, agreed: &Agreed) -> bool {
        let had = match &*self.ear.lock().await {
            Some(ear) => ear.session.lock().await.had.clone(),
            None => return false,
        };
        agreed::held(iii, had, Side::Listening, agreed)
            .await
            .is_err()
    }

    /// End the call and wait until nothing of it runs.
    async fn finish(&self, reason: EndReason) {
        let _ = self.notes.send(Note::End(reason));
        let _ = self.done.clone().wait_for(|done| *done).await;
    }

    /// Let go of the recogniser: the call is remembered for minutes, and
    /// what hears it is not small.
    async fn deafen(&self, sessions: &Sessions) {
        if let Some(ear) = self.ear.lock().await.take() {
            sessions.close(&ear.session, true, "call ended").await;
        }
    }

    /// Let go of it once it has written what was said until now.
    async fn hear_out(&self, sessions: &Sessions) {
        // The last chunks may still be on their way in.
        self.line.quiet().await;
        self.turned_off(sessions).await;
        if let Some(ear) = self.ear.lock().await.take() {
            // With nothing said, a model may write words of the silence.
            let discard = !ear.session.lock().await.owes_words();
            sessions.close(&ear.session, discard, "call ended").await;
        }
    }

    fn observed_by(&self, observer_id: &str) -> bool {
        self.observers
            .iter()
            .any(|observer| observer.id() == observer_id)
    }
}

/// The calls of this worker: the open ones, and those that ended lately.
#[derive(Default)]
pub struct Calls {
    calls: std::sync::Mutex<HashMap<String, Arc<Call>>>,
    /// Held while a call takes a side chat over from another.
    starting: Mutex<()>,
}

/// A call ready to run: everything was checked.
pub struct Start {
    pub session_id: String,
    pub output_function_id: String,
    pub language: Option<String>,
    pub voice: Option<String>,
    /// The settings it begins with.
    pub cfg: Arc<WorkerConfig>,
    /// Who the person said yes to.
    pub agreed: BySide,
    /// Said aloud when something begins to wait for a tap.
    pub tap: Option<&'static str>,
    /// The sessions a worker holds at a time.
    pub most: usize,
    /// What the person speaks on.
    pub from: Option<SentFrom>,
}

impl Calls {
    /// The call `id`, for its own app alone.
    pub fn get(&self, id: &str, token: &str) -> Result<Arc<Call>, Refused> {
        let call = self.lock().get(id).cloned().ok_or(Refused::NotFound)?;
        if call.token != token {
            return Err(Refused::Stranger);
        }
        Ok(call)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Call>>> {
        self.calls.lock().expect("no panics under this lock")
    }

    fn open_calls(&self) -> Vec<Arc<Call>> {
        self.lock()
            .values()
            .filter(|call| call.over.borrow().is_none())
            .cloned()
            .collect()
    }

    /// Start a call. An open one of the same side chat ends first.
    pub async fn start(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        start: Start,
    ) -> Result<(Arc<Call>, Arc<Mutex<Session>>), String> {
        // What costs nothing first: opening one may load the model.
        self.room(&start)?;
        let (words, heard) = mpsc::unbounded_channel();
        let session = state
            .sessions
            .open_with(
                start.cfg.clone(),
                Output::Reader(words),
                start.language.clone(),
                start.agreed.listening.clone(),
                None,
            )
            .await?;
        let _starting = self.starting.lock().await;
        for call in self.open_calls() {
            if call.session_id == start.session_id {
                // The last word of the person on who hears them: what they were
                // saying in the other one goes by it too.
                if call
                    .heard_without(&state.iii, &start.agreed.listening)
                    .await
                {
                    call.take_back();
                }
                // To the last: its end must not stop a turn of the new one.
                call.finish(EndReason::Replaced).await;
            }
        }
        self.room(&start)?;
        let id = format!("c_{}", uuid::Uuid::new_v4().simple());
        let (notes, inbox) = mpsc::unbounded_channel();
        let (over_tx, over) = watch::channel(None);
        let (done_tx, done) = watch::channel(false);
        let call = Arc::new(Call {
            id: id.clone(),
            token: uuid::Uuid::new_v4().simple().to_string(),
            session_id: start.session_id.clone(),
            ear: Mutex::new(Some(Ear {
                session: session.clone(),
            })),
            taken_back: session.lock().await.taken_back.clone(),
            off: AtomicBool::new(false),
            line: Line::default(),
            notes: notes.clone(),
            observers: observe(&state.iii, &start.session_id, DELIVER_FN),
            over,
            done,
        });
        // Known before its observers are active: they deliver to it by id.
        self.lock().insert(id.clone(), call.clone());
        if let Err(error) = ready(&call.observers).await {
            self.lock().remove(&id);
            dispose(&call.observers).await;
            return Err(format!("the side chat cannot be followed: {error}"));
        }
        let world = Arc::new(Chat {
            state: Arc::downgrade(state),
            iii: state.iii.clone(),
            call: call.clone(),
            session_id: start.session_id.clone(),
            output_function_id: start.output_function_id,
            language: start.language,
            voice: start.voice,
            reads: Mutex::new(start.cfg),
            agreed: start.agreed.reading,
            from: start.from,
        });
        tracing::info!(call_id = %id, "call started");
        let calls = Arc::downgrade(self);
        let (run_call, state) = (call.clone(), state.clone());
        tokio::spawn(async move {
            let machine =
                Machine::new(id.clone(), start.session_id).saying(start.tap.map(str::to_string));
            run(world, machine, notes, inbox, heard, over_tx).await;
            run_call.deafen(&state.sessions).await;
            dispose(&run_call.observers).await;
            let _ = done_tx.send(true);
            tokio::time::sleep(REMEMBERED).await;
            if let Some(calls) = Weak::upgrade(&calls) {
                calls.lock().remove(&id);
            }
        });
        Ok((call, session))
    }

    /// Whether one more call fits, besides the one it would replace.
    fn room(&self, start: &Start) -> Result<(), String> {
        let open = self.open_calls();
        let others = open.iter().filter(|c| c.session_id != start.session_id);
        if others.count() < start.most {
            return Ok(());
        }
        Err(json!({
            "code": "too_many_calls",
            "message": format!(
                "{} calls are already open (max_sessions); stop one first",
                start.most
            ),
            "most": start.most,
        })
        .to_string())
    }

    /// End every call: the worker is stopping.
    pub async fn stop_all(&self) {
        let mut ends = JoinSet::new();
        for call in self.open_calls() {
            ends.spawn(async move { call.end(EndReason::Shutdown).await });
        }
        while ends.join_next().await.is_some() {}
    }

    /// One delivery of an observer of a call.
    fn deliver(&self, observer_id: &str, function_id: &str, event: Value) -> bool {
        let Some(call) = self
            .lock()
            .values()
            .find(|call| call.observed_by(observer_id))
            .cloned()
        else {
            return false;
        };
        if let Some(note) = read_event(function_id, &event) {
            let _ = call.notes.send(note);
        }
        true
    }
}

// -- the loop of one call --------------------------------------------------

/// Run a call to its end, its last turn stopped. `over` is told as soon as
/// its last words are written.
async fn run(
    world: Arc<dyn World>,
    mut machine: Machine,
    notes: mpsc::UnboundedSender<Note>,
    mut inbox: mpsc::UnboundedReceiver<Note>,
    words: mpsc::UnboundedReceiver<TranscriptEvent>,
    over: watch::Sender<Option<Summary>>,
) {
    let call_id = machine.call_id().to_string();
    let door = Arc::<std::sync::Mutex<Door>>::default();
    let (jobs, todo) = mpsc::unbounded_channel();
    let chat = tokio::spawn(chat(
        world.clone(),
        todo,
        notes.clone(),
        door.clone(),
        call_id.clone(),
    ));
    let (hang_up, hung_up) = oneshot::channel();
    let talk = async {
        // Owned here, and gone with it: also when something breaks.
        let (hang_up, jobs) = (hang_up, jobs);
        let started = Instant::now();
        let mut heard = Heard { words, started };
        let chat_gone = follow(
            &world,
            &mut machine,
            &notes,
            &mut inbox,
            &mut heard,
            &jobs,
            &over,
        )
        .await;
        // No words are sent any more, and the turn of those that were ends.
        machine.sent_until(Door::close(&door));
        drop(jobs);
        let _ = hang_up.send(Left {
            working: machine.working(),
            waits: machine.waits(),
            chat_gone,
        });
        last_words(&world, &mut machine, inbox, &mut heard, &over).await;
    };
    let agent = async {
        match hung_up.await {
            Ok(left) => {
                stop_agent(&world, chat, left).await;
                None
            }
            // It broke before.
            Err(_) => Some(chat),
        }
    };
    let (talked, chat) = tokio::join!(AssertUnwindSafe(talk).catch_unwind(), agent);
    // Whatever broke, the talk so far is the person's, and the agent stops.
    if talked.is_err() {
        tracing::error!(%call_id, "a call broke");
        let turns = catch_unwind(AssertUnwindSafe(|| machine.turns()));
        let ending = async {
            machine.broke();
            machine.close();
            tell(&world, &mut machine, &over).await;
        };
        if AssertUnwindSafe(ending).catch_unwind().await.is_err() {
            tracing::error!(%call_id, "the end of a call broke too");
        }
        // Whoever waits for the end gets one, whatever broke on the way.
        over.send_if_modified(|told| {
            let missing = told.is_none();
            told.get_or_insert_with(|| Summary {
                reason: EndReason::Failed,
                duration_secs: machine.secs(),
                turns: turns.unwrap_or_default(),
                complete: false,
            });
            missing
        });
    }
    let secs = machine.secs();
    tracing::info!(%call_id, reason = ?machine.ended(), secs, "call ended");
    if let Some(chat) = chat {
        Door::close(&door);
        // What broke does not know what it left running.
        let left = Left {
            working: true,
            waits: machine.waits(),
            chat_gone: false,
        };
        stop_agent(&world, chat, left).await;
    }
}

/// Tell what followed from the last note, the end to whoever waits for it
/// first. Answers what is to be done.
async fn tell(
    world: &Arc<dyn World>,
    machine: &mut Machine,
    over: &watch::Sender<Option<Summary>>,
) -> Vec<Effect> {
    let (events, effects) = machine.settle();
    if let Some(reason) = machine.ended() {
        let _ = over.send(Some(Summary {
            reason,
            duration_secs: machine.secs(),
            turns: machine.turns(),
            complete: machine.complete(),
        }));
    }
    for mut event in events {
        event.timestamp_ms = now_ms();
        world.emit(event).await;
    }
    effects
}

/// What the person says, as it is written, and when the call began.
struct Heard {
    words: mpsc::UnboundedReceiver<TranscriptEvent>,
    started: Instant,
}

impl Heard {
    /// When the words of `event` began, in seconds into the call.
    fn began(&self, event: &TranscriptEvent) -> Option<f64> {
        let at = Instant::from_std(event.began?);
        Some(at.saturating_duration_since(self.started).as_secs_f64())
    }
}

/// Give back what the person was saying when the call ended, once it is
/// written, hear what became of the last send that left, both for as long as
/// somebody would wait, and say that the call ended.
async fn last_words(
    world: &Arc<dyn World>,
    machine: &mut Machine,
    mut inbox: mpsc::UnboundedReceiver<Note>,
    heard: &mut Heard,
    over: &watch::Sender<Option<Summary>>,
) {
    let mut writes = std::pin::pin!(world.hear_out());
    let mut wait = std::pin::pin!(tokio::time::sleep(LAST_WORDS_WAIT));
    let mut heard_out = false;
    let mut writing = true;
    // One event each: the state of its last one is `ended`.
    tell(world, machine, over).await;
    while writing || machine.unanswered() {
        tokio::select! {
            biased;
            Some(note) = inbox.recv() => match note {
                Note::Sent { number, result: Ok(turn_id) } => machine.sent(number, turn_id),
                Note::Sent { number, result: Err(error) } => {
                    tracing::warn!(call_id = %machine.call_id(), "the last send of a call failed");
                    machine.send_failed(number, error.message);
                }
                Note::Held { number, waits } => machine.held(number, waits),
                Note::Returned(entry_id) | Note::Undelivered { entry_id, .. } => {
                    machine.returned(&entry_id, None);
                }
                // Who sent sound or cut since then is told why the call ended.
                _ => {}
            },
            event = heard.words.recv(), if writing => match event {
                None => writing = false,
                Some(event) => match event.kind {
                    TranscriptKind::Final => machine.said(&event.text, heard.began(&event)),
                    TranscriptKind::Error => {
                        let error = event.reason.unwrap_or_default();
                        tracing::warn!(call_id = %machine.call_id(), %error, "the last words of a call were not written");
                    }
                    TranscriptKind::Partial | TranscriptKind::Closed => {}
                },
            },
            () = &mut writes, if !heard_out => heard_out = true,
            () = &mut wait => {
                tracing::warn!(
                    call_id = %machine.call_id(),
                    writing,
                    unanswered = machine.unanswered(),
                    "a call did not wait longer for its last words"
                );
                break;
            }
        }
        tell(world, machine, over).await;
    }
    drop(inbox);
    machine.close();
    tell(world, machine, over).await;
}

/// Stop what the call left running in its side chat, once its last sends and
/// stops are through.
async fn stop_agent(world: &Arc<dyn World>, chat: tokio::task::JoinHandle<bool>, left: Left) {
    let running = chat.await.unwrap_or(true);
    if !(left.working || running) || left.chat_gone {
        return;
    }
    // What waits for the person stays answerable: such a turn spends nothing.
    let waits = match world.waiting().await {
        Ok(items) => !items.is_empty(),
        Err(_) => left.waits,
    };
    if !waits {
        world.stop(None).await;
    }
}

/// Follow a call until it ends. Answers whether its side chat is gone. A
/// panic in what works for the call is the call's: nobody else would tell it.
async fn follow(
    world: &Arc<dyn World>,
    machine: &mut Machine,
    notes: &mpsc::UnboundedSender<Note>,
    inbox: &mut mpsc::UnboundedReceiver<Note>,
    heard: &mut Heard,
    jobs: &mpsc::UnboundedSender<Job>,
    over: &watch::Sender<Option<Summary>>,
) -> bool {
    let started = heard.started;
    let clock = move || started.elapsed().as_secs_f64();
    let look = Arc::new(Notify::new());
    let mut tasks = JoinSet::new();
    tasks.spawn(looks(world.clone(), look.clone(), notes.clone(), clock));

    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut chat_gone = false;
    let mut back = Vec::new();
    loop {
        // An answer is sent once what followed from its note is known.
        let mut pushed = None;
        let mut cut = None;
        tokio::select! {
            // The volume of a chunk comes before the words made of it.
            biased;
            Some(note) = inbox.recv() => {
                machine.at(clock());
                match note {
                    Note::Audio { audible, playing, answer } => {
                        machine.audio(audible, playing);
                        pushed = Some(answer);
                    }
                    Note::Cut { playing, answer } => {
                        cut = Some((answer, machine.cut(playing)));
                    }
                    Note::End(reason) => machine.end(reason),
                    Note::Sent { number, result: Ok(turn_id) } => machine.sent(number, turn_id),
                    Note::Held { number, waits } => machine.held(number, waits),
                    Note::Returned(entry_id) => {
                        back.push(entry_id.clone());
                        let (world, notes) = (world.clone(), notes.clone());
                        tasks.spawn(async move {
                            let waits = world.waiting().await.ok();
                            let _ = notes.send(Note::Undelivered { entry_id, waits });
                        });
                    }
                    Note::Undelivered { entry_id, waits } => machine.returned(&entry_id, waits),
                    Note::CutDone { heard, stopped, answer } => {
                        let _ = answer.send(Cut {
                            state: machine.state(),
                            heard,
                            // What waits for the person stays answerable.
                            stopped: stopped && !machine.waits(),
                        });
                    }
                    Note::Sent { number, result: Err(error) } => {
                        machine.send_failed(number, error.message);
                        if error.gone {
                            chat_gone = true;
                            machine.end(EndReason::ChatGone);
                        }
                    }
                    Note::Sound { index, result: Ok(sound) } => machine.spoken(index, sound),
                    Note::Sound { index, result: Err(error) } => machine.speak_failed(index, error),
                    Note::Messages(messages) => {
                        for message in messages {
                            machine.message(message);
                        }
                    }
                    Note::ToolDone(id) => machine.tool_done(&id),
                    Note::Gone => {
                        chat_gone = true;
                        machine.end(EndReason::ChatGone);
                    }
                    Note::TurnStarted(turn_id) => machine.turn_started(turn_id),
                    Note::TurnEnded { turn_id, error } => machine.turn_ended(&turn_id, error),
                    Note::Look => look.notify_one(),
                    Note::Looked { asked, running, waiting } => {
                        if let Some(waiting) = waiting {
                            machine.waiting(waiting);
                        }
                        if let Some(running) = running {
                            machine.running(running, asked);
                        }
                    }
                }
            }
            Some(event) = heard.words.recv() => {
                machine.at(clock());
                match event.kind {
                    TranscriptKind::Partial => match event.problem {
                        Some(problem) => machine.notice(problem.into()),
                        None => machine.words(event.text),
                    },
                    TranscriptKind::Final => machine.said(&event.text, heard.began(&event)),
                    TranscriptKind::Error => {
                        let problem = event.problem.map(String::from);
                        machine.unheard(problem.or(event.reason).unwrap_or_default());
                    }
                    TranscriptKind::Closed => machine.flushed(),
                }
            }
            _ = tick.tick() => { machine.at(clock()); }
        }

        let effects = tell(world, machine, over).await;
        let ended = machine.ending();
        let stops = Arc::<Stops>::default();
        if cut.is_some() {
            let _ = jobs.send(Job::StopLeft(stops.clone()));
        }
        for effect in effects {
            match effect {
                Effect::Send {
                    number,
                    text,
                    heard,
                } => {
                    let _ = jobs.send(Job::Send {
                        number,
                        text,
                        heard,
                    });
                }
                Effect::StopTurn(turn_id) => {
                    let _ = jobs.send(Job::Stop(turn_id, stops.clone()));
                }
                Effect::StopSend(number) => {
                    let _ = jobs.send(Job::StopSend(number, stops.clone()));
                }
                Effect::Speak { index, text } => {
                    let (world, notes) = (world.clone(), notes.clone());
                    tasks.spawn(async move {
                        let result = world.speak(&text).await;
                        let _ = notes.send(Note::Sound { index, result });
                    });
                }
                Effect::Fetch(turn_id) => {
                    let (world, notes) = (world.clone(), notes.clone());
                    tasks.spawn(async move {
                        let messages = world.reply(&turn_id).await;
                        let _ = notes.send(Note::Messages(messages));
                    });
                }
                Effect::Check => look.notify_one(),
            }
        }
        if let Some(answer) = pushed
            && !ended
        {
            let _ = answer.send(machine.state());
        }
        if let Some((answer, heard)) = cut {
            let (tell, told) = oneshot::channel();
            let _ = jobs.send(Job::Tell(tell));
            let notes = notes.clone();
            tasks.spawn(async move {
                let told = tokio::time::timeout(END_WAIT, told).await;
                let in_time = told.is_ok_and(|told| told.is_ok());
                stops.given_up.store(!in_time, Ordering::SeqCst);
                let stopped = in_time && !stops.failed.load(Ordering::SeqCst);
                let _ = notes.send(Note::CutDone {
                    heard,
                    stopped,
                    answer,
                });
            });
        }
        if ended {
            // Also those whose look at what waits has not come back.
            for entry in back {
                machine.returned(&entry, None);
            }
            return chat_gone;
        }
        while let Some(done) = tasks.try_join_next() {
            if let Err(error) = done
                && error.is_panic()
            {
                resume_unwind(error.into_panic());
            }
        }
        // Only a panic ends `chat` before the call.
        if jobs.is_closed() {
            resume_unwind(Box::new("the sends of a call broke"));
        }
    }
}

/// The sends and stops of a call, in order. Once the `door` is closed nothing
/// more is sent, and what was to stop still does. Answers whether a cut left
/// something running.
async fn chat(
    world: Arc<dyn World>,
    mut todo: mpsc::UnboundedReceiver<Job>,
    notes: mpsc::UnboundedSender<Note>,
    door: Arc<std::sync::Mutex<Door>>,
    call_id: String,
) -> bool {
    let mut last: Option<(u64, Result<String, SendError>)> = None;
    // What a cut left running: a turn, or whatever runs.
    let mut left: Option<Option<String>> = None;
    while let Some(job) = todo.recv().await {
        let (stop, stops) = match job {
            Job::Stop(turn_id, stops) => (Some(Some(turn_id)), stops),
            Job::StopSend(number, stops) => {
                let stop = match last.take_if(|(sent, _)| *sent == number) {
                    Some((_, Ok(turn_id))) => Some(Some(turn_id)),
                    // It may have arrived all the same.
                    Some((_, Err(SendError { gone: false, .. }))) => Some(None),
                    _ => None,
                };
                (stop, stops)
            }
            Job::StopLeft(stops) => (left.take(), stops),
            Job::Tell(done) => {
                let _ = done.send(());
                continue;
            }
            Job::Send { number, .. } if !Door::pass(&door, number) => continue,
            Job::Send {
                number,
                text,
                heard,
            } => {
                let key = idempotency_key(&call_id, number);
                let result = world.send(&text, &key, heard.as_deref()).await;
                if matches!(result, Err(SendError { waits: true, .. })) {
                    let waits = world.waiting().await.ok();
                    let _ = notes.send(Note::Held { number, waits });
                    continue;
                }
                // It goes on with that turn, or after it.
                left.take_if(|_| result.is_ok());
                last = Some((number, result.clone()));
                let _ = notes.send(Note::Sent { number, result });
                continue;
            }
        };
        let Some(turn_id) = stop else { continue };
        let given_up = stops.given_up.load(Ordering::SeqCst);
        if given_up || !world.stop(turn_id.as_deref()).await {
            stops.failed.store(true, Ordering::SeqCst);
            left = Some(turn_id);
        }
    }
    left.is_some()
}

/// Look at what runs and what waits, each time somebody asks.
async fn looks(
    world: Arc<dyn World>,
    look: Arc<Notify>,
    notes: mpsc::UnboundedSender<Note>,
    clock: impl Fn() -> f64 + Send,
) {
    loop {
        look.notified().await;
        let asked = clock();
        let (running, waiting) = tokio::join!(world.running(), world.waiting());
        let _ = notes.send(Note::Looked {
            asked,
            running: running.ok(),
            waiting: waiting.ok(),
        });
    }
}

// -- iii -------------------------------------------------------------------

/// The real world of a call.
struct Chat {
    state: Weak<AppState>,
    iii: Arc<IIIClient>,
    call: Arc<Call>,
    session_id: String,
    output_function_id: String,
    language: Option<String>,
    voice: Option<String>,
    /// The settings that read the sentence before.
    reads: Mutex<Arc<WorkerConfig>>,
    agreed: Agreed,
    from: Option<SentFrom>,
}

impl Chat {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        ask(&self.iii, function_id, payload, READ_TIMEOUT_MS).await
    }
}

pub async fn ask(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    iii.call(iii_sdk::CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
    .map_err(|error| error.to_string())
}

#[async_trait]
impl World for Chat {
    async fn send(&self, text: &str, key: &str, heard: Option<&str>) -> Result<String, SendError> {
        // Words said must not go past what waits for a tap, also when it began
        // to wait after they were sent.
        let mut voice = json!({ "returnable": true });
        if let Some(heard) = heard {
            voice["heard"] = json!(heard);
        }
        // A call never brings a deleted side chat back.
        let mut options = json!({ "require_existing_session": true, "voice": voice });
        sent_from::put(self.from.as_ref(), &mut options);
        let payload = json!({
            "session_id": self.session_id,
            "message": text,
            "idempotency_key": key,
            "options": options,
        });
        let answer = ask(&self.iii, "harness::send", payload, SEND_TIMEOUT_MS)
            .await
            .map_err(|message| SendError {
                gone: ["session/not_found", "needs an existing session_id"]
                    .iter()
                    .any(|sign| message.contains(sign)),
                waits: message.contains("waits_for_person"),
                message,
            })?;
        text_of(&answer, "turn_id").ok_or_else(|| SendError {
            message: "the harness did not say which turn takes them".into(),
            gone: false,
            waits: false,
        })
    }

    async fn stop(&self, turn_id: Option<&str>) -> bool {
        let mut payload = json!({ "session_id": self.session_id });
        if let Some(turn_id) = turn_id {
            payload["turn_id"] = json!(turn_id);
        }
        match self.ask("harness::stop", payload).await {
            Ok(answer) if answer["stopping"] == json!(false) => return true,
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the turn of a call was not stopped"),
        }
        let until = Instant::now() + STOP_WAIT;
        while Instant::now() < until {
            match self.running().await {
                Ok(None) => return true,
                Ok(Some(running)) if turn_id.is_some_and(|turn| turn != running) => return true,
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
        false
    }

    async fn running(&self) -> Result<Option<String>, String> {
        let answer = self
            .ask("harness::status", json!({ "session_id": self.session_id }))
            .await?;
        let runs = matches!(
            answer["status"].as_str(),
            Some("running" | "awaiting_functions")
        );
        Ok(text_of(&answer, "turn_id").filter(|_| runs))
    }

    async fn waiting(&self) -> Result<Vec<Approval>, String> {
        waiting(&self.iii, &self.session_id).await
    }

    async fn reply(&self, turn_id: &str) -> Vec<Message> {
        reply(&self.iii, &self.session_id, turn_id).await
    }

    async fn speak(&self, text: &str) -> Result<Sound, String> {
        let state = self.state.upgrade().ok_or("the worker is stopping")?;
        let now = state.cfg.read().await.clone();
        let cfg = {
            let mut reads = self.reads.lock().await;
            *reads = agreed::held_or(&self.iii, now, Side::Reading, &self.agreed, &reads).await;
            reads.clone()
        };
        let spoken = speak::read(
            &state,
            &cfg,
            speak::Request {
                text: text.to_string(),
                // Prose already.
                text_format: TextFormat::Plain,
                voice: self.voice.clone(),
                language: self.language.clone(),
                ..speak::Request::default()
            },
        )
        .await?;
        Ok(Sound {
            mime: spoken.mime,
            audio_base64: spoken.audio_base64,
            duration_secs: spoken.duration_secs,
        })
    }

    async fn hear_out(&self) {
        if let Some(state) = self.state.upgrade() {
            self.call.hear_out(&state.sessions).await;
        }
    }

    async fn emit(&self, event: CallEvent) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        state
            .emitter
            .deliver_direct(&self.output_function_id, &event)
            .await;
        state
            .emitter
            .emit(EventKind::Call, &event.without_sound())
            .await;
    }
}

/// The messages of a turn that is over.
pub(crate) async fn reply(iii: &IIIClient, session_id: &str, turn_id: &str) -> Vec<Message> {
    let payload = json!({ "session_id": session_id, "limit": TAIL });
    let Ok(page) = ask(iii, "session::messages-tail", payload, READ_TIMEOUT_MS).await else {
        return Vec::new();
    };
    let prefix = format!("e_{turn_id}_");
    page["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["origin"]["turn_id"].as_str() == Some(turn_id)
                || item["entry_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&prefix))
        })
        .filter_map(|item| read_reply(item, true))
        .map(|message| Message {
            // The turn is over, whatever its last write said.
            complete: true,
            ..message
        })
        .collect()
}

/// What waits for the person in the tree of a side chat.
pub async fn waiting(iii: &IIIClient, session_id: &str) -> Result<Vec<Approval>, String> {
    let list = ask(
        iii,
        "harness::needs-you::list",
        json!({ "root_session_id": session_id }),
        READ_TIMEOUT_MS,
    )
    .await?;
    let items = list["items"]
        .as_array()
        .ok_or("harness::needs-you::list answered no items")?;
    Ok(items.iter().filter_map(read_approval).collect())
}

fn read_approval(item: &Value) -> Option<Approval> {
    Some(Approval {
        item_id: text_of(item, "id")?,
        kind: text_of(item, "kind").unwrap_or_default(),
        summary: text_of(item, "summary").unwrap_or_default(),
        title: text_of(item, "title"),
        risk: text_of(item, "risk").unwrap_or_default(),
        session_id: text_of(item, "session_id").unwrap_or_default(),
        question_id: text_of(&item["ref"], "question_id"),
        function_call_id: text_of(&item["ref"], "function_call_id"),
    })
}

pub(crate) fn text_of(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

const FOLLOWED: [(&str, &str); 7] = [
    ("session::on-message-added", "input.session_id"),
    ("session::on-message-updated", "input.session_id"),
    ("session::on-deleted", "input.session_id"),
    ("harness::on-turn-started", "input.session_id"),
    ("harness::on-turn-completed", "input.session_id"),
    ("harness::on-needs-you", "input.root_session_id"),
    ("harness::on-message-returned", "input.session_id"),
];

/// Follow a side chat: each event of it calls `deliver`.
pub(crate) fn observe(iii: &IIIClient, session_id: &str, deliver: &str) -> Vec<ObserverHandle> {
    FOLLOWED
        .iter()
        .map(|(function_id, field)| {
            iii.observe(
                Source::function(*function_id)
                    .filters(json!({ *field: { "$eq": session_id } }))
                    .capture([Capture::Output]),
                deliver,
            )
        })
        .collect()
}

pub(crate) async fn ready(observers: &[ObserverHandle]) -> Result<(), String> {
    for observer in observers {
        tokio::time::timeout(OBSERVE_WAIT, observer.ready())
            .await
            .map_err(|_| "an observer did not start in time".to_string())?
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(crate) async fn dispose(observers: &[ObserverHandle]) {
    for observer in observers {
        let _ = tokio::time::timeout(OBSERVE_WAIT, observer.dispose()).await;
    }
}

/// What an event of the harness or of the session tells a call.
fn read_event(function_id: &str, event: &Value) -> Option<Note> {
    match function_id {
        "session::on-message-added" => read_message(event, true),
        "session::on-message-updated" => {
            // An edit of an old message is not something the agent says now.
            read_message(event, event["message"]["streaming"] == json!(true))
        }
        "harness::on-turn-started" => Some(Note::TurnStarted(text_of(event, "turn_id")?)),
        "harness::on-turn-completed" => Some(Note::TurnEnded {
            turn_id: text_of(event, "turn_id")?,
            error: (event["status"] == json!("failed")).then(|| {
                text_of(event, "result_error")
                    .or_else(|| text_of(event, "reason"))
                    .unwrap_or_else(|| "The agent could not answer.".into())
            }),
        }),
        "harness::on-needs-you" => Some(Note::Look),
        "harness::on-message-returned" => Some(Note::Returned(text_of(event, "entry_id")?)),
        "session::on-deleted" => Some(Note::Gone),
        _ => None,
    }
}

/// An entry of the side chat: what the agent writes, or a function it called
/// that answered.
fn read_message(item: &Value, fresh: bool) -> Option<Note> {
    let message = &item["message"];
    match message["role"].as_str()? {
        "assistant" => Some(Note::Messages(vec![read_reply(item, fresh)?])),
        "function_result" => Some(Note::ToolDone(text_of(message, "function_call_id")?)),
        _ => None,
    }
}

/// An entry of the side chat that the agent writes.
pub(crate) fn read_reply(item: &Value, fresh: bool) -> Option<Message> {
    let message = &item["message"];
    let blocks = || message["content"].as_array().into_iter().flatten();
    (message["role"] == json!("assistant")).then_some(())?;
    Some(Message {
        entry_id: text_of(item, "entry_id")?,
        turn_id: text_of(&item["origin"], "turn_id"),
        text: blocks()
            .filter(|block| block["type"] == json!("text"))
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n"),
        complete: message["streaming"] != json!(true),
        calls: blocks()
            .filter(|block| block["type"] == json!("function_call"))
            .filter_map(|block| {
                let name = text_of(block, "function_id")?;
                // The wrapper every function is called through.
                let target = text_of(&block["arguments"], "function")
                    .filter(|_| !name.contains("::"))
                    .unwrap_or(name);
                (!NOT_WORK.contains(&target.as_str())).then_some((text_of(block, "id")?, target))
            })
            .collect(),
        fresh,
    })
}

/// What an observer of a call delivers.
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
    /// Whether a call took it.
    ok: bool,
}

/// Register the function the observers of the calls call. It trusts the
/// activation, which only iii stamps, never the payload: anybody may call a
/// function, nobody else may put words in the agent's mouth.
pub fn register(iii: &IIIClient, calls: Arc<Calls>) {
    iii.register_function(
        DELIVER_FN,
        RegisterFunction::new_async(move |event: Value| {
            let calls = calls.clone();
            async move {
                let observer_id = iii_sdk::current_invocation()
                    .and_then(|ctx| ctx.activation)
                    .map(|activation| activation.observer_id);
                let ok = observer_id.is_some_and(|observer_id| {
                    let function_id = event["function_id"].as_str().unwrap_or_default();
                    calls.deliver(&observer_id, function_id, event["output"].clone())
                });
                Ok::<Delivered, Error>(Delivered { ok })
            }
        })
        .description(
            "Internal: the events of a side chat, delivered to the call that follows it. \
             Answers only the activations of the call's own observers.",
        )
        .request_format(json!(schema_of::<Delivery>()))
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;
    use crate::call::{NotSent, Who, Words};

    /// A side chat whose agent is the test.
    #[derive(Default)]
    struct Fake {
        did: std::sync::Mutex<Vec<String>>,
        events: std::sync::Mutex<Vec<CallEvent>>,
        waits: std::sync::Mutex<Vec<Approval>>,
        /// A send takes this long.
        send_takes: Duration,
        /// So does a look at what waits.
        look_takes: Duration,
        /// So many stops change nothing.
        deaf: AtomicU32,
        gone: bool,
        /// What hears the person, until it was heard out.
        ear: std::sync::Mutex<Option<mpsc::UnboundedSender<TranscriptEvent>>>,
        /// The sentence still open at the end, and how long it takes to write.
        open: Option<(Duration, &'static str)>,
        /// What panics: "send", "speak", telling of a "sentence", of "words" that
        /// were not sent or of the "end".
        breaks: &'static [&'static str],
    }

    impl Fake {
        fn did(&self, what: String) {
            self.did.lock().unwrap().push(what);
        }

        fn all(&self) -> Vec<String> {
            self.did.lock().unwrap().clone()
        }

        /// A sentence of the person, or what became of it.
        fn writes(&self, kind: TranscriptKind, text: &str, began: Option<std::time::Instant>) {
            self.tells(TranscriptEvent {
                session_id: "d_1".into(),
                seq: 1,
                kind,
                text: text.into(),
                segment: 0,
                timestamp_ms: 0,
                reason: None,
                problem: None,
                began,
            });
        }

        fn tells(&self, event: TranscriptEvent) {
            let ear = self.ear.lock().unwrap();
            let _ = ear.as_ref().expect("nobody hears").send(event);
        }

        fn may_break(&self, at: &str) {
            assert!(!self.breaks.contains(&at), "it breaks");
        }
    }

    #[async_trait]
    impl World for Fake {
        async fn send(
            &self,
            text: &str,
            key: &str,
            heard: Option<&str>,
        ) -> Result<String, SendError> {
            tokio::time::sleep(self.send_takes).await;
            self.may_break("send");
            if !self.waits.lock().unwrap().is_empty() {
                return Err(SendError {
                    message: "waits_for_person".into(),
                    gone: false,
                    waits: true,
                });
            }
            self.did(format!("send {key} {text} {heard:?}"));
            if self.gone {
                return Err(SendError {
                    message: "session/not_found".into(),
                    gone: true,
                    waits: false,
                });
            }
            Ok(format!("t_{}", key.rsplit('-').next().unwrap()))
        }
        async fn stop(&self, turn_id: Option<&str>) -> bool {
            tokio::time::sleep(Duration::from_millis(50)).await;
            self.did(format!("stop {turn_id:?}"));
            let deaf = |left: u32| left.checked_sub(1);
            let order = Ordering::SeqCst;
            self.deaf.fetch_update(order, order, deaf).is_err()
        }
        async fn running(&self) -> Result<Option<String>, String> {
            Err("not asked in these tests".into())
        }
        async fn waiting(&self) -> Result<Vec<Approval>, String> {
            tokio::time::sleep(self.look_takes).await;
            Ok(self.waits.lock().unwrap().clone())
        }
        async fn reply(&self, _turn_id: &str) -> Vec<Message> {
            Vec::new()
        }
        async fn speak(&self, text: &str) -> Result<Sound, String> {
            self.did(format!("speak {text}"));
            self.may_break("speak");
            Ok(Sound {
                mime: Some("audio/wav".into()),
                audio_base64: Some("UklG".into()),
                duration_secs: Some(2.0),
            })
        }
        async fn emit(&self, event: CallEvent) {
            if event.sentence.is_some() {
                self.may_break("sentence");
            }
            if event.words.as_ref().is_some_and(|w| w.not_sent.is_some()) {
                self.may_break("words");
            }
            if event.state == CallState::Ended {
                self.may_break("end");
            }
            self.events.lock().unwrap().push(event);
        }
        async fn hear_out(&self) {
            if let Some((takes, text)) = self.open {
                tokio::time::sleep(takes).await;
                self.writes(TranscriptKind::Final, text, None);
            }
            *self.ear.lock().unwrap() = None;
        }
    }

    struct Running {
        world: Arc<Fake>,
        notes: mpsc::UnboundedSender<Note>,
        over: watch::Receiver<Option<Summary>>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Running {
        fn new(world: Fake) -> Self {
            Self::with(world, machine())
        }

        fn with(world: Fake, machine: Machine) -> Self {
            let (notes, inbox) = mpsc::unbounded_channel();
            let (words, heard) = mpsc::unbounded_channel();
            *world.ear.lock().unwrap() = Some(words);
            let world = Arc::new(world);
            let (over_tx, over) = watch::channel(None);
            let task = tokio::spawn(run(
                world.clone(),
                machine,
                notes.clone(),
                inbox,
                heard,
                over_tx,
            ));
            Self {
                world,
                notes,
                over,
                task,
            }
        }

        async fn says(&self, text: &str) {
            self.world.writes(TranscriptKind::Final, text, None);
            self.settle().await;
        }

        async fn writes(&self, turn: &str, text: &str, complete: bool) {
            let _ = self.notes.send(Note::Messages(vec![Message {
                entry_id: format!("e_{turn}_0"),
                turn_id: Some(turn.into()),
                text: text.into(),
                complete,
                fresh: true,
                ..Message::default()
            }]));
            self.settle().await;
        }

        async fn settle(&self) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        /// The app goes on sending sound for so many seconds.
        async fn listens(&self, secs: u64) {
            for _ in 0..secs {
                let (answer, _) = oneshot::channel();
                let _ = self.notes.send(Note::Audio {
                    audible: false,
                    playing: None,
                    answer,
                });
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }

        async fn cut(&self) -> Cut {
            let (answer, answered) = oneshot::channel();
            let playing = None;
            let _ = self.notes.send(Note::Cut { playing, answer });
            answered.await.unwrap()
        }

        async fn end(self, reason: EndReason) -> (Arc<Fake>, Summary) {
            let _ = self.notes.send(Note::End(reason));
            self.task.await.unwrap();
            let summary = self.over.borrow().clone().unwrap();
            (self.world, summary)
        }
    }

    fn waits() -> Vec<Approval> {
        vec![Approval {
            item_id: "ny_1".into(),
            ..Approval::default()
        }]
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_sends_reads_aloud_and_stops_its_last_turn() {
        let call = Running::new(Fake::default());
        call.settle().await;
        call.says("Why five tries?").await;
        call.writes("t_1", "The wait doubles. So", false).await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(
            world.all(),
            [
                "send c_1-1 Why five tries? None",
                "speak The wait doubles.",
                "stop None",
            ]
        );
        assert_eq!(summary.reason, EndReason::Stopped);
        assert_eq!(summary.turns.len(), 1, "it was cut before a word was heard");
        let events = world.events.lock().unwrap();
        let states: Vec<_> = events.iter().map(|event| event.state).collect();
        assert_eq!(
            states,
            [
                CallState::Listening,
                CallState::Thinking,
                CallState::Speaking,
                CallState::Speaking,
                CallState::Ended,
            ]
        );
        assert!(events.iter().map(|event| event.seq).eq(1..=5));
        assert!(events[3].sentence.as_ref().unwrap().audio_base64.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn the_cut_turn_stops_before_the_next_words_are_sent() {
        let call = Running::new(Fake::default());
        call.says("Why five tries?").await;
        call.writes("t_1", "The wait doubles. So", false).await;
        call.says("And the last one?").await;
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(
            world.all()[2..],
            [
                "stop Some(\"t_1\")",
                "send c_1-2 And the last one? Some(\"\")",
                "stop None",
            ]
        );
    }

    /// What was said of the person's words, once they were written.
    fn finals(world: &Fake) -> Vec<Words> {
        let events = world.events.lock().unwrap();
        let words = events.iter().filter_map(|event| event.words.clone());
        words.filter(|words| words.is_final).collect()
    }

    /// Words the call ended before.
    fn ended_before(text: &str) -> Words {
        Words {
            text: text.into(),
            is_final: true,
            not_sent: Some(NotSent::CallEnded),
            ..Words::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_sentence_the_call_ends_in_comes_back_before_its_end() {
        let writing = Duration::from_secs(1);
        let call = Running::new(Fake {
            open: Some((writing, "And the last one?")),
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let asked = Instant::now();
        // The agent does not go on meanwhile, and who sends sound is not kept
        // waiting for an answer.
        let (answer, answered) = oneshot::channel();
        let playing = None;
        let _ = call.notes.send(Note::End(EndReason::Stopped));
        let _ = call.notes.send(Note::Cut { playing, answer });
        assert!(answered.await.is_err());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(call.world.all().last().unwrap(), "stop None");
        assert!(call.over.borrow().is_none());
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(asked.elapsed(), writing);
        let last = finals(&world).pop();
        assert_eq!(last, Some(ended_before("And the last one?")));
        assert_eq!(world.all().len(), 2, "it was sent: {:?}", world.all());
        let events = world.events.lock().unwrap();
        let ended: Vec<_> = events.iter().map(|e| e.state == CallState::Ended).collect();
        assert!(ended.iter().position(|ended| *ended) == Some(ended.len() - 1));
        assert_eq!(events.last().unwrap().turns.as_ref(), Some(&summary.turns));
        assert!(summary.complete);
        let last = summary.turns.last().unwrap();
        assert_eq!(last.text, "And the last one?");
        assert_eq!(last.not_sent, Some(NotSent::CallEnded));
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_does_not_wait_long_for_its_last_words() {
        let call = Running::new(Fake {
            open: Some((Duration::from_secs(20), "And the last one?")),
            ..Fake::default()
        });
        call.settle().await;
        let asked = Instant::now();
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(
            asked.elapsed(),
            Duration::from_secs(3),
            "as the contract says"
        );
        assert_eq!((finals(&world), summary.turns), (vec![], vec![]));
        assert!(summary.complete, "nothing of it was sent");

        // Nor at all when nothing was being said.
        let call = Running::new(Fake::default());
        call.settle().await;
        let asked = Instant::now();
        call.end(EndReason::Stopped).await;
        assert_eq!(asked.elapsed(), Duration::ZERO);
    }

    /// A call that ends while its first send is on its way, and how long it
    /// took to tell its end.
    async fn ends_before_its_send_is_answered(world: Fake) -> (Arc<Fake>, Summary, Duration) {
        let call = Running::new(world);
        call.world
            .writes(TranscriptKind::Final, "Why five tries?", None);
        tokio::time::sleep(Duration::from_millis(10)).await;
        let asked = Instant::now();
        let mut over = call.over.clone();
        let told = tokio::spawn(async move {
            let _ = over.wait_for(Option::is_some).await;
            asked.elapsed()
        });
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert!(summary.complete, "the message is there");
        let events = world.events.lock().unwrap().clone();
        let (last, before) = events.split_last().unwrap();
        assert_eq!(last.turns.as_ref(), Some(&summary.turns));
        assert!(before.iter().all(|event| event.state != CallState::Ended));
        assert!(events.iter().all(|event| event.error.is_none()));
        (world, summary, told.await.unwrap())
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_ends_hears_what_became_of_its_last_send() {
        let send_takes = Duration::from_secs(1);
        let rest = send_takes - Duration::from_millis(10);
        let entry = "e_idem_c_1-1".to_string();

        // It was taken.
        let taken = Fake {
            send_takes,
            ..Fake::default()
        };
        let (world, summary, told) = ends_before_its_send_is_answered(taken).await;
        let turn = &summary.turns[0];
        assert_eq!(
            (turn.entry_id.as_ref(), turn.not_sent),
            (Some(&entry), None)
        );
        assert_eq!((finals(&world).len(), told), (1, rest));

        // Something waits for a tap: it was refused, and the words come back.
        let refused = Fake {
            send_takes,
            waits: std::sync::Mutex::new(waits()),
            ..Fake::default()
        };
        let (world, summary, told) = ends_before_its_send_is_answered(refused).await;
        let turn = &summary.turns[0];
        assert_eq!(
            (turn.entry_id.as_ref(), turn.not_sent),
            (None, Some(NotSent::WaitedForTap))
        );
        let back = Words {
            text: "Why five tries?".into(),
            is_final: true,
            not_sent: Some(NotSent::WaitedForTap),
            takes_back: Some(entry),
            ..Words::default()
        };
        assert_eq!(finals(&world).pop(), Some(back));
        assert_eq!(told, rest);

        // It failed: nobody can tell whether it arrived.
        let failed = Fake {
            send_takes,
            gone: true,
            ..Fake::default()
        };
        let (_, summary, told) = ends_before_its_send_is_answered(failed).await;
        let turn = &summary.turns[0];
        assert_eq!((turn.entry_id.as_ref(), turn.not_sent), (None, None));
        assert_eq!(told, rest);
    }

    #[tokio::test(start_paused = true)]
    async fn a_send_not_answered_in_time_is_neither_sent_nor_unsent() {
        let (world, summary, told) = ends_before_its_send_is_answered(Fake {
            send_takes: Duration::from_secs(20),
            ..Fake::default()
        })
        .await;
        assert_eq!(told, Duration::from_secs(3), "as the contract says");
        let turn = &summary.turns[0];
        assert_eq!(turn.text, "Why five tries?");
        assert_eq!((turn.entry_id.as_ref(), turn.not_sent), (None, None));
        // It arrived after all, and its turn is stopped.
        assert_eq!(
            world.all(),
            ["send c_1-1 Why five tries? None", "stop None"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn words_given_back_just_before_the_end_come_back_too() {
        let call = Running::new(Fake {
            look_takes: Duration::from_secs(1),
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let entry = "e_idem_c_1-1".to_string();
        let _ = call.notes.send(Note::Returned(entry.clone()));
        // It ends while the call looks at what waits.
        tokio::time::sleep(Duration::from_millis(10)).await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        let turn = &summary.turns[0];
        assert_eq!(
            (turn.entry_id.as_ref(), turn.not_sent),
            (None, Some(NotSent::WaitedForTap))
        );
        assert_eq!(finals(&world).pop().unwrap().takes_back, Some(entry));
    }

    #[tokio::test(start_paused = true)]
    async fn words_given_back_during_the_last_words_come_back_too() {
        let call = Running::new(Fake {
            open: Some((Duration::from_secs(1), "And the last one?")),
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let entry = "e_idem_c_1-1".to_string();
        let _ = call.notes.send(Note::End(EndReason::Stopped));
        let _ = call.notes.send(Note::Returned(entry.clone()));
        let (world, summary) = call.end(EndReason::Stopped).await;
        let turns: Vec<_> = summary
            .turns
            .iter()
            .map(|turn| (turn.entry_id.as_ref(), turn.not_sent))
            .collect();
        assert_eq!(
            turns,
            [
                (None, Some(NotSent::WaitedForTap)),
                (None, Some(NotSent::CallEnded))
            ]
        );
        assert!(
            finals(&world)
                .iter()
                .any(|w| w.takes_back == Some(entry.clone()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn words_that_had_not_left_when_the_call_ended_are_taken_back() {
        let call = Running::new(Fake::default());
        call.says("Why five tries?").await;
        call.writes("t_1", "The wait doubles. So", false).await;
        // They wait for the turn they cut to stop.
        call.world
            .writes(TranscriptKind::Final, "No, run it.", None);
        tokio::time::sleep(Duration::from_millis(10)).await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert!(!world.all().iter().any(|did| did.contains("run it")));
        let entry = "e_idem_c_1-2".to_string();
        let words = finals(&world);
        assert_eq!(words.len(), 3);
        assert_eq!(words[1].entry_id.as_ref(), Some(&entry));
        let back = Words {
            takes_back: Some(entry),
            ..ended_before("No, run it.")
        };
        assert_eq!(words[2], back);
        let sent = summary.turns.iter().filter(|turn| turn.entry_id.is_some());
        assert_eq!(sent.count(), 1);
        assert_eq!(summary.turns.last().unwrap().not_sent, back.not_sent);
    }

    #[tokio::test(start_paused = true)]
    async fn an_approval_survives_the_end_of_the_call() {
        let world = Fake::default();
        *world.waits.lock().unwrap() = waits();
        let call = Running::new(world);
        call.settle().await;
        let (world, summary) = call.end(EndReason::Silence).await;
        assert!(world.all().is_empty());
        assert_eq!(summary.reason, EndReason::Silence);

        // Also when it came with the turn that runs, unseen until the end.
        let call = Running::new(Fake::default());
        call.says("Run it.").await;
        *call.world.waits.lock().unwrap() = waits();
        let (world, _) = call.end(EndReason::AppGone).await;
        assert_eq!(world.all(), ["send c_1-1 Run it. None"]);
    }

    #[tokio::test(start_paused = true)]
    async fn words_on_their_way_when_the_call_ends_do_not_leave_a_turn_running() {
        let call = Running::new(Fake {
            send_takes: Duration::from_secs(1),
            ..Fake::default()
        });
        call.says("Run it.").await;
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(world.all(), ["send c_1-1 Run it. None", "stop None"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_while_the_words_are_on_their_way_stops_the_turn_they_start() {
        let call = Running::new(Fake {
            send_takes: Duration::from_secs(1),
            ..Fake::default()
        });
        call.says("Run the sync.").await;
        let (answer, answered) = oneshot::channel();
        let playing = None;
        let _ = call.notes.send(Note::Cut { playing, answer });
        // The turn is told before the send answers, and it was fast.
        let _ = call.notes.send(Note::TurnStarted("t_1".into()));
        call.writes("t_1", "I will run it now. And", false).await;
        let cut = answered.await.unwrap();
        assert_eq!((cut.state, cut.stopped), (CallState::Listening, true));
        // What is typed from here on starts a turn of its own.
        assert_eq!(call.world.all().last().unwrap(), "stop Some(\"t_1\")");
        tokio::time::sleep(Duration::from_secs(2)).await;
        call.writes("t_1", "I will run it now. And then I. So", false)
            .await;
        // What is said next is answered as ever.
        call.says("What did I say?").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        call.writes("t_2", "To run the sync. It", false).await;
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(
            world.all(),
            [
                "send c_1-1 Run the sync. None",
                "stop Some(\"t_1\")",
                "send c_1-2 What did I say? Some(\"\")",
                "speak To run the sync.",
                "stop None",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_cut_answered_without_its_stop_stops_nothing_later() {
        let call = Running::new(Fake {
            send_takes: Duration::from_secs(20),
            ..Fake::default()
        });
        call.says("Run the sync.").await;
        let asked = Instant::now();
        let cut = call.cut().await;
        assert_eq!(asked.elapsed(), END_WAIT);
        assert_eq!((cut.state, cut.stopped), (CallState::Listening, false));
        // Typed now: it joins the turn those words get, which goes on.
        call.listens(12).await;
        assert_eq!(call.world.all(), ["send c_1-1 Run the sync. None"]);
        // Cut again, it does stop, and hanging up finds nothing.
        assert!(call.cut().await.stopped);
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(world.all()[1..], ["stop Some(\"t_1\")"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_that_does_not_stop_is_said_and_stopped_with_the_call() {
        let call = Running::new(Fake {
            deaf: AtomicU32::new(2),
            ..Fake::default()
        });
        call.says("Run the sync.").await;
        assert!(!call.cut().await.stopped);
        assert!(!call.cut().await.stopped);
        let (world, _) = call.end(EndReason::Stopped).await;
        let stop = "stop Some(\"t_1\")";
        assert_eq!(world.all()[1..], [stop, stop, "stop None"]);
    }

    #[tokio::test(start_paused = true)]
    async fn new_words_take_over_what_a_cut_left_running() {
        let call = Running::new(Fake {
            deaf: AtomicU32::new(1),
            ..Fake::default()
        });
        call.says("Run the sync.").await;
        assert!(!call.cut().await.stopped);
        call.says("And the last one?").await;
        let _ = call.notes.send(Note::TurnEnded {
            turn_id: "t_2".into(),
            error: None,
        });
        call.settle().await;
        // Whatever runs now is not the call's: the person typed it.
        assert!(call.cut().await.stopped);
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(
            world.all(),
            [
                "send c_1-1 Run the sync. None",
                "stop Some(\"t_1\")",
                "send c_1-2 And the last one? None",
            ]
        );
    }

    /// A call in which so much breaks, until it is over.
    async fn broken(breaks: &'static [&'static str], machine: Machine) -> (Arc<Fake>, Summary) {
        let fake = Fake {
            breaks,
            ..Fake::default()
        };
        let mut call = Running::with(fake, machine);
        call.says("Why five tries?").await;
        call.writes("t_1", "The wait doubles. So", false).await;
        // By itself: nobody hangs up.
        let over = tokio::time::timeout(Duration::from_secs(5), &mut call.task);
        over.await.expect("the call hangs").unwrap();
        let summary = call.over.borrow().clone().unwrap();
        assert_eq!(summary.reason, EndReason::Failed);
        assert!(!summary.complete, "it cannot tell");
        assert_eq!(summary.turns[0].text, "Why five tries?");
        assert_eq!(call.world.all().last().unwrap(), "stop None");
        (call.world, summary)
    }

    fn machine() -> Machine {
        Machine::new("c_1".into(), "s_side".into())
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_breaks_in_its_clean_up_too_keeps_the_talk() {
        broken(&["sentence", "end"], machine()).await;
        broken(&["send"], machine().with_a_lost_tool()).await;
        // Halfway through learning which turn takes the words.
        broken(&[], machine().with_a_lost_tool()).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_breaks_says_so_and_keeps_the_talk() {
        for breaks in [&["sentence"], &["speak"], &["send"]] {
            let (world, summary) = broken(breaks, machine()).await;
            says_it_failed(&world, &summary);
        }
    }

    fn says_it_failed(world: &Fake, summary: &Summary) {
        let events = world.events.lock().unwrap();
        let last = events.last().unwrap();
        assert_eq!(last.state, CallState::Ended);
        assert_eq!(last.reason, Some(EndReason::Failed));
        assert_eq!(last.turns.as_ref().unwrap(), &summary.turns);
        assert_eq!(last.complete, Some(false));
    }

    #[tokio::test(start_paused = true)]
    async fn every_end_says_whether_its_turns_are_all() {
        for reason in [
            EndReason::Stopped,
            EndReason::Silence,
            EndReason::AppGone,
            EndReason::TimeLimit,
            EndReason::Replaced,
            EndReason::ChatGone,
            EndReason::Shutdown,
        ] {
            let call = Running::new(Fake::default());
            call.says("Why five tries?").await;
            let (world, summary) = call.end(reason).await;
            assert_eq!((summary.reason, summary.complete), (reason, true));
            let events = world.events.lock().unwrap();
            let told: Vec<_> = events.iter().map(|event| event.complete).collect();
            let (last, before) = told.split_last().unwrap();
            assert_eq!(*last, Some(true), "{reason:?}");
            assert!(before.iter().all(Option::is_none), "only the end knows");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_breaks_after_it_was_ended_says_what_it_knows() {
        let open = Some((Duration::from_secs(1), "And the last one?"));
        // On its last words: it had not told its end.
        let call = Running::new(Fake {
            open,
            breaks: &["words"],
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(
            (summary.reason, summary.complete),
            (EndReason::Stopped, false)
        );
        assert_eq!(
            world.events.lock().unwrap().last().unwrap().complete,
            Some(false)
        );

        // The same with a send on its way: nobody can tell of that one.
        let call = Running::new(Fake {
            open: Some((Duration::from_millis(100), "And the last one?")),
            send_takes: Duration::from_secs(1),
            breaks: &["words"],
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let (_, summary) = call.end(EndReason::Stopped).await;
        let turn = &summary.turns[0];
        assert_eq!((turn.entry_id.as_ref(), turn.not_sent), (None, None));
        assert!(!summary.complete);

        // On telling its end: by then it had all of them.
        let call = Running::new(Fake {
            open,
            breaks: &["end"],
            ..Fake::default()
        });
        call.says("Why five tries?").await;
        let (_, summary) = call.end(EndReason::Stopped).await;
        assert_eq!((summary.turns.len(), summary.complete), (2, true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cut_says_that_what_waits_for_a_tap_goes_on() {
        let call = Running::new(Fake::default());
        assert!(call.cut().await.stopped);
        call.says("Run it.").await;
        let _ = call.notes.send(Note::Looked {
            asked: 0.0,
            running: None,
            waiting: Some(waits()),
        });
        let cut = call.cut().await;
        assert_eq!((cut.state, cut.stopped), (CallState::NeedsApproval, false));
    }

    #[tokio::test(start_paused = true)]
    async fn words_said_before_a_tap_and_written_after_it_are_not_sent() {
        let call = Running::new(Fake::default());
        let look = |waiting| {
            *call.world.waits.lock().unwrap() = waiting;
            let _ = call.notes.send(Note::Look);
        };
        look(waits());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let began = Some(Instant::now().into_std());
        tokio::time::sleep(Duration::from_secs(1)).await;
        look(Vec::new());
        call.settle().await;
        let written = |text, began| call.world.writes(TranscriptKind::Final, text, began);
        written("Yes, go ahead.", began);
        call.settle().await;
        let began = Some(Instant::now().into_std());
        written("Thank you.", began);
        call.settle().await;
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(world.all()[0], "send c_1-1 Thank you. None");
        let events = world.events.lock().unwrap();
        let said: Vec<_> = events.iter().filter_map(|e| e.words.clone()).collect();
        assert_eq!(said[0].text, "Yes, go ahead.");
        assert_eq!(said[0].not_sent, Some(NotSent::WaitedForTap));
        assert_eq!((said[1].entry_id.is_some(), said[1].not_sent), (true, None));
    }

    #[tokio::test(start_paused = true)]
    async fn live_words_that_stop_are_told_in_a_call_too() {
        let call = Running::new(Fake::default());
        let service = crate::problem::Service::of("elevenlabs");
        let problem = crate::problem::Problem::live_words_stopped(service);
        call.world.tells(TranscriptEvent {
            session_id: "d_1".into(),
            seq: 1,
            kind: TranscriptKind::Partial,
            text: String::new(),
            segment: 0,
            timestamp_ms: 0,
            reason: None,
            problem: Some(problem.clone()),
            began: None,
        });
        call.settle().await;
        let (world, _) = call.end(EndReason::Stopped).await;
        let events = world.events.lock().unwrap();
        let told: Vec<_> = events.iter().filter_map(|e| e.problem.clone()).collect();
        assert_eq!(told, [problem]);
    }

    #[tokio::test(start_paused = true)]
    async fn hanging_up_right_after_a_cut_still_stops_the_turn() {
        let call = Running::new(Fake::default());
        call.says("Why five tries?").await;
        call.writes("t_1", "The wait doubles. So", false).await;
        let (answer, _) = oneshot::channel();
        let playing = None;
        let _ = call.notes.send(Note::Cut { playing, answer });
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(world.all().last().unwrap(), "stop Some(\"t_1\")");

        // The same with the words still on their way.
        let call = Running::new(Fake {
            send_takes: Duration::from_secs(1),
            ..Fake::default()
        });
        call.says("Run it.").await;
        let (answer, _) = oneshot::channel();
        let _ = call.notes.send(Note::Cut { playing, answer });
        let (world, _) = call.end(EndReason::Stopped).await;
        assert_eq!(
            world.all(),
            ["send c_1-1 Run it. None", "stop Some(\"t_1\")"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn words_do_not_go_past_an_approval_the_call_has_not_heard_of() {
        let call = Running::new(Fake::default());
        call.settle().await;
        *call.world.waits.lock().unwrap() = waits();
        call.says("Yes, go ahead.").await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert!(world.all().is_empty(), "{:?}", world.all());
        assert_eq!(summary.turns[0].entry_id, None);
        let events = world.events.lock().unwrap();
        let back = events.iter().rfind(|event| event.words.is_some()).unwrap();
        assert_eq!(back.state, CallState::NeedsApproval);
        let words = back.words.clone().unwrap();
        assert_eq!(words.text, "Yes, go ahead.");
        assert!(words.is_final && words.entry_id.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn words_the_agent_had_not_read_come_back_when_something_waits() {
        // Before the send answered, and after.
        for send_takes in [Duration::from_secs(1), Duration::ZERO] {
            let call = Running::new(Fake {
                send_takes,
                ..Fake::default()
            });
            call.settle().await;
            call.says("Yes, go ahead.").await;
            let entry_id = "e_idem_c_1-1".to_string();
            let _ = call.notes.send(Note::Returned(entry_id.clone()));
            tokio::time::sleep(Duration::from_secs(2)).await;
            // Told twice, shown once.
            let _ = call.notes.send(Note::Returned(entry_id));
            let (world, summary) = call.end(EndReason::Stopped).await;
            assert_eq!(summary.turns[0].entry_id, None);
            let events = world.events.lock().unwrap();
            let words: Vec<_> = events.iter().filter_map(|e| e.words.clone()).collect();
            assert_eq!(words.len(), 2, "{words:?}");
            assert_eq!(words[1].text, "Yes, go ahead.");
            assert!(words[1].is_final && words[1].entry_id.is_none());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_cut_answers_in_time_whatever_does_not_stop() {
        let call = Running::new(Fake {
            send_takes: Duration::from_secs(30),
            ..Fake::default()
        });
        call.says("Run it.").await;
        let started = Instant::now();
        assert!(!call.cut().await.stopped);
        assert_eq!(started.elapsed(), END_WAIT);
    }

    /// A call as the worker keeps it, with nothing running behind it.
    struct Kept {
        call: Arc<Call>,
        over: watch::Sender<Option<Summary>>,
        done: watch::Sender<bool>,
        _inbox: mpsc::UnboundedReceiver<Note>,
    }

    fn kept(id: &str, ear: Option<Arc<Mutex<Session>>>) -> Kept {
        let taken_back = match &ear {
            Some(ear) => ear.try_lock().unwrap().taken_back.clone(),
            None => TakenBack::default(),
        };
        let (notes, _inbox) = mpsc::unbounded_channel();
        let (over_tx, over) = watch::channel(None);
        let (done_tx, done) = watch::channel(false);
        let call = Arc::new(Call {
            id: id.into(),
            token: format!("token of {id}"),
            session_id: format!("side chat of {id}"),
            ear: Mutex::new(ear.map(|session| Ear { session })),
            taken_back,
            off: AtomicBool::new(false),
            line: Line::default(),
            notes,
            observers: Vec::new(),
            over,
            done,
        });
        Kept {
            call,
            over: over_tx,
            done: done_tx,
            _inbox,
        }
    }

    #[test]
    fn only_the_app_of_a_call_uses_it() {
        let calls = Calls::default();
        let mine = kept("c_1", None);
        calls.lock().insert("c_1".into(), mine.call.clone());
        let refused = |id, token| calls.get(id, token).err();
        assert_eq!(refused("c_1", "token of c_1"), None);
        assert_eq!(refused("c_1", ""), Some(Refused::Stranger));
        assert_eq!(refused("c_1", "c_1"), Some(Refused::Stranger));
        assert_eq!(refused("c_2", "token of c_1"), Some(Refused::NotFound));
    }

    #[test]
    fn one_call_too_many_is_refused_with_a_code() {
        let calls = Calls::default();
        let start = |session_id: &str| Start {
            session_id: session_id.into(),
            output_function_id: "app::call".into(),
            language: None,
            voice: None,
            cfg: Arc::default(),
            agreed: BySide::default(),
            tap: None,
            most: 2,
            from: None,
        };
        let open: Vec<_> = ["c_1", "c_2"].map(|id| kept(id, None)).into();
        for kept in &open {
            calls.lock().insert(kept.call.id.clone(), kept.call.clone());
        }
        let refusal = calls.room(&start("another")).unwrap_err();
        let refusal: Value = serde_json::from_str(&refusal).unwrap();
        assert_eq!(refusal["code"], "too_many_calls");
        assert_eq!(refusal["most"], 2);
        // It would take the place of an open one, or one has ended.
        assert_eq!(calls.room(&start("side chat of c_1")), Ok(()));
        let _ = open[1].over.send(Some(Summary {
            reason: EndReason::Stopped,
            duration_secs: 1.0,
            turns: Vec::new(),
            complete: true,
        }));
        assert_eq!(calls.room(&start("another")), Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_answers_in_time_whatever_still_runs() {
        let kept = kept("c_1", None);
        let started = Instant::now();
        let gave_up = kept.call.end(EndReason::Stopped).await;
        assert_eq!(started.elapsed(), END_WAIT);
        assert!(END_WAIT < Duration::from_secs(15), "the contract says so");
        assert!(gave_up.turns.is_empty() && !gave_up.complete);

        // It told its end meanwhile: asked again, that is the answer, also while
        // its turn has yet to stop.
        let whole = Summary {
            reason: EndReason::Silence,
            duration_secs: 7.0,
            turns: vec![CallTurn {
                who: Who::You,
                at_secs: 1.0,
                duration_secs: 1.0,
                text: "Why five tries?".into(),
                entry_id: Some("e_idem_c_1-1".into()),
                not_sent: None,
                function_call_id: None,
                cut: false,
            }],
            complete: true,
        };
        let _ = kept.over.send(Some(whole.clone()));
        assert_eq!(kept.call.end(EndReason::Stopped).await, whole);
        let _ = kept.done.send(true);
        let started = Instant::now();
        assert_eq!(kept.call.end(EndReason::Stopped).await, whole);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_ended_call_lets_its_recogniser_go() {
        let dir = tempfile::tempdir().unwrap();
        let (sessions, _) = crate::session::tests::portuguese(dir.path(), "model.bin");
        let (words, _heard) = mpsc::unbounded_channel();
        let ear = sessions
            .open(Output::Reader(words), Some("pt-BR".into()))
            .await
            .unwrap();
        let held = Arc::downgrade(&ear);
        let kept = kept("c_1", Some(ear));
        assert!(held.upgrade().is_some());
        kept.call.deafen(&sessions).await;
        assert!(
            held.upgrade().is_none(),
            "the call is remembered without it"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_ended_call_writes_the_sentence_it_was_hearing() {
        use crate::session::tests::{portuguese, spoken};
        let dir = tempfile::tempdir().unwrap();
        let (sessions, _) = portuguese(dir.path(), "model.bin");
        let open = || async {
            let (words, heard) = mpsc::unbounded_channel();
            let output = Output::Reader(words);
            let session = sessions.open(output, Some("pt-BR".into())).await.unwrap();
            (Ear { session }, heard)
        };
        let ended = |ear: Ear, mut heard: mpsc::UnboundedReceiver<TranscriptEvent>| {
            let (kept, sessions) = (kept("c_1", None), &sessions);
            async move {
                *kept.call.ear.lock().await = Some(ear);
                kept.call.hear_out(sessions).await;
                let mut written = Vec::new();
                // It ends: nothing that writes is left.
                while let Some(event) = heard.recv().await {
                    written.push((event.kind, event.text));
                }
                written
            }
        };
        // Still open, and closed by its silence but not written yet.
        for silence in [0.0, 1.2] {
            let (ear, heard) = open().await;
            let audio = spoken(1.0, silence);
            sessions.feed(&ear.session, 1, audio).await.unwrap();
            assert!(ear.session.lock().await.owes_words());
            let written = ended(ear, heard).await;
            assert_eq!(written[0], (TranscriptKind::Final, "Bom dia.".into()));
            assert_eq!(written.len(), 2, "{written:?}");
        }
        // Written already: nobody asks a model about the silence after it.
        let (ear, mut heard) = open().await;
        let audio = spoken(1.0, 1.2);
        sessions.feed(&ear.session, 1, audio).await.unwrap();
        assert_eq!(heard.recv().await.unwrap().kind, TranscriptKind::Final);
        let nothing = (TranscriptKind::Closed, String::new());
        assert_eq!(ended(ear, heard).await, [nothing]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_deleted_side_chat_ends_the_call() {
        let call = Running::new(Fake {
            gone: true,
            ..Fake::default()
        });
        call.says("Hello?").await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(summary.reason, EndReason::ChatGone);
        assert_eq!(world.all(), ["send c_1-1 Hello? None"]);

        // Before anything is said, its event tells.
        let call = Running::new(Fake::default());
        let event = json!({ "session_id": "s_side" });
        let gone = read_event("session::on-deleted", &event).unwrap();
        let _ = call.notes.send(gone);
        call.settle().await;
        let (world, summary) = call.end(EndReason::Stopped).await;
        assert_eq!(summary.reason, EndReason::ChatGone);
        assert!(world.all().is_empty());
    }

    #[test]
    fn the_events_of_the_side_chat_are_read() {
        let added = json!({
            "session_id": "s_side", "entry_id": "e_t_1_0", "origin": { "turn_id": "t_1" },
            "message": { "role": "assistant", "content": [
                { "type": "thinking", "text": "hm" },
                { "type": "text", "text": "Let me look." },
                { "type": "function_call", "id": "fc_1", "function_id": "agent_call",
                  "arguments": { "function": "ide::read", "payload": {} } },
                { "type": "function_call", "id": "fc_2", "function_id": "ide::search",
                  "arguments": { "function": "main" } },
                { "type": "function_call", "id": "fc_3", "function_id": "harness::ask",
                  "arguments": { "questions": [] } },
            ] },
        });
        let Some(Note::Messages(messages)) = read_event("session::on-message-added", &added) else {
            panic!("not read");
        };
        assert_eq!(messages[0].text, "Let me look.");
        assert_eq!(messages[0].turn_id.as_deref(), Some("t_1"));
        assert!(messages[0].complete && messages[0].fresh);
        assert_eq!(
            messages[0].calls,
            [
                ("fc_1".to_string(), "ide::read".to_string()),
                ("fc_2".to_string(), "ide::search".to_string())
            ]
        );

        // An edit of an old message is not fresh; one being written is.
        for (streaming, fresh) in [(json!(true), true), (Value::Null, false)] {
            let mut updated = added.clone();
            updated["message"]["streaming"] = streaming;
            let Some(Note::Messages(messages)) =
                read_event("session::on-message-updated", &updated)
            else {
                panic!("not read");
            };
            assert_eq!(messages[0].fresh, fresh);
            assert_eq!(messages[0].complete, !fresh);
        }

        let result = json!({ "entry_id": "e_1", "message": {
            "role": "function_result", "function_call_id": "fc_1", "content": [] } });
        assert!(matches!(
            read_event("session::on-message-added", &result),
            Some(Note::ToolDone(id)) if id == "fc_1"
        ));
        let person = json!({ "entry_id": "e_2", "message": { "role": "user", "content": [] } });
        assert!(read_event("session::on-message-added", &person).is_none());

        for (status, says) in [
            ("completed", None),
            ("cancelled", None),
            ("failed", Some("no credit")),
        ] {
            let ended = json!({ "turn_id": "t_1", "status": status, "result_error": "no credit" });
            let Some(Note::TurnEnded { turn_id, error }) =
                read_event("harness::on-turn-completed", &ended)
            else {
                panic!("not read");
            };
            assert_eq!(turn_id, "t_1");
            assert_eq!(error.as_deref(), says);
        }
    }

    #[test]
    fn what_waits_is_read_from_the_harness() {
        let item = json!({
            "id": "ny_a_1", "kind": "approval", "session_id": "s_child", "root_session_id": "s_side",
            "ref": { "function_call_id": "fc_2" }, "summary": "Run inventory::sync",
            "risk": "normal", "revision": 4,
        });
        let approval = read_approval(&item).unwrap();
        assert_eq!(approval.item_id, "ny_a_1");
        assert_eq!(approval.session_id, "s_child");
        assert_eq!(approval.function_call_id.as_deref(), Some("fc_2"));
        assert_eq!(approval.question_id, None);
        assert!(read_approval(&json!({ "kind": "approval" })).is_none());
    }

    #[test]
    fn only_the_observers_of_a_call_tell_it_something() {
        assert!(!Calls::default().deliver(
            "obs_forged",
            "session::on-message-added",
            json!({ "entry_id": "e_1" })
        ));
    }
}
