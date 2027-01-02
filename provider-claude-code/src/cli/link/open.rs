//! The Claude Code a conversation talks to over the stream, as `pane.rs` is its
//! terminal when it runs as a background session: what was sent to it, for
//! which turn of the Chat's, and what became of it.

use super::connection::{Failed, Link};
use super::message::{When, user};
use super::own_skills::{Named, named};
use super::process::Running;
use super::turns::{End, Id, Step, Turns};
use serde_json::{Map, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long Claude Code has to end by itself, and again after a signal.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long it has to take a Stop: a little less than the turn waits for it, so
/// the next message finds this one ending.
const STOP: Duration = Duration::from_millis(crate::cli::turns::CANCEL_GRACE_MS / 16 * 15);

/// How many messages wait at most for their line in the transcript.
const MOST_SAID: usize = 256;

/// The attempt from which on the Chat hears that Claude Code asks the provider
/// again: the first ones are over in seconds.
const TOLD_FROM: u64 = 3;

/// How long after its time a wake-up may come at the latest.
const LATE: Duration = Duration::from_secs(5 * 60);

/// The messages sent for a turn of the Chat's whose line in the transcript was
/// not read yet, by the id both have (seen on 2.1.358). They outlive their
/// connection: a line may be read once that ended, and another turn began.
#[derive(Debug, Default, Clone)]
pub struct Said(Arc<Mutex<VecDeque<(String, String)>>>);

impl Said {
    fn lock(&self) -> MutexGuard<'_, VecDeque<(String, String)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note(&self, uuid: &str, turn: &str) {
        let mut said = self.lock();
        said.push_back((uuid.into(), turn.into()));
        let over = said.len().saturating_sub(MOST_SAID);
        said.drain(..over);
    }

    /// The ids sent for `turn` whose line was not read yet.
    pub fn waiting(&self, turn: &str) -> Vec<String> {
        let said = self.lock();
        let own = said.iter().filter(|(_, of)| of == turn);
        own.map(|(uuid, _)| uuid.clone()).collect()
    }

    /// The turn the message `uuid` was sent for, once.
    pub fn take(&self, uuid: &str) -> Option<String> {
        let mut said = self.lock();
        let at = said.iter().position(|(own, _)| own == uuid)?;
        said.remove(at).map(|(_, turn)| turn)
    }
}

/// The open connections, by conversation.
#[derive(Debug, Default)]
pub struct Links {
    open: Mutex<HashMap<String, Arc<Open>>>,
    pub said: Said,
    closed: AtomicBool,
}

impl Links {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Open>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Open>> {
        self.lock().get(id).cloned()
    }

    pub fn all(&self) -> Vec<(String, Arc<Open>)> {
        let links = self.lock();
        links
            .iter()
            .map(|(id, open)| (id.clone(), open.clone()))
            .collect()
    }

    /// False once the worker stops: `open` is not kept then.
    pub fn set(&self, id: &str, open: Arc<Open>) -> bool {
        let mut links = self.lock();
        // Under the lock, or it would come in after the others were ended.
        if self.closed() {
            return false;
        }
        links.insert(id.into(), open);
        true
    }

    /// Takes `open` out, unless a later one is in its place.
    pub fn drop_ended(&self, id: &str, open: &Arc<Open>) {
        let mut links = self.lock();
        if links.get(id).is_some_and(|now| Arc::ptr_eq(now, open)) {
            links.remove(id);
        }
    }

    /// The worker stops: none is added from here on.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Ends them all: the worker stops. What they say from here on is for the
    /// next worker, which reads it in their transcripts.
    pub async fn end_all(&self) {
        self.close();
        let all: Vec<_> = self.lock().drain().map(|(_, open)| open).collect();
        futures::future::join_all(all.iter().map(|open| open.end_at_work())).await;
    }

    /// Kills those that are left.
    pub fn kill(&self) {
        self.closed.store(true, Ordering::SeqCst);
        for (_, open) in self.lock().drain() {
            if let Ok(mut running) = open.running.try_lock() {
                running.take();
            }
        }
    }

    /// Whether the worker stops.
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

/// A call of Claude's that has no result yet.
#[derive(Debug, Clone)]
pub struct Call {
    pub id: String,
    pub tool: String,
    /// The assistant message, shared by all the calls of one reply.
    reply: String,
    gate: Gate,
    /// It was started in the background.
    pub aside: bool,
    /// The schedule a CronDelete asks to remove.
    schedule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Gate {
    Waiting,
    /// A later call of this reply passed the gate, even if it has ended since.
    Ahead,
    /// It may still need permission.
    Passed,
}

/// What Claude Code wants to wake up for by itself. No list has it, only the
/// calls that asked for it.
#[derive(Debug, Default)]
struct Wakes {
    at: Option<Instant>,
    /// One per successful creation. Some results give no schedule id.
    standing: Vec<Option<String>>,
}

impl Wakes {
    fn called(&mut self, tool: &str, input: &Value) {
        match tool {
            "ScheduleWakeup" if input["stop"] == true => self.at = None,
            "ScheduleWakeup" => {
                let wait = input["delaySeconds"].as_f64().unwrap_or(0.0);
                let wait = Duration::try_from_secs_f64(wait).unwrap_or_default();
                self.at = Instant::now().checked_add(wait + LATE);
            }
            _ => {}
        }
    }

    fn succeeded(&mut self, call: Call, result: &Value) {
        let named = || text(&result["id"]).or_else(|| text(&result["jobId"]));
        match call.tool.as_str() {
            "CronCreate" => {
                let id = named();
                if id.is_none() || !self.standing.contains(&id) {
                    self.standing.push(id);
                }
            }
            "CronDelete" => {
                let id = call.schedule.or_else(named);
                if id.is_none() {
                    // With no way to tell which one went, only the count is known.
                    self.standing.pop();
                    self.standing.fill(None);
                } else if let Some(at) = self
                    .standing
                    .iter()
                    .position(|own| *own == id)
                    .or_else(|| self.standing.iter().position(Option::is_none))
                {
                    self.standing.swap_remove(at);
                }
            }
            _ => {}
        }
    }

    fn any(&self) -> bool {
        !self.standing.is_empty() || self.at.is_some_and(|at| at > Instant::now())
    }
}

/// A message on its way, or being answered.
#[derive(Debug)]
struct Sent {
    /// The Chat's turn it was sent for; none for one sent into a turn.
    turn: Option<String>,
    /// A text, or blocks.
    content: Value,
    /// The one reply a person's message may interrupt, and when it may.
    stop: Option<(String, Instant)>,
    /// It went out a second time already.
    again: bool,
    /// The person stopped the turn it was sent for, or into.
    stopped: bool,
}

#[derive(Debug, Default)]
struct Course {
    turns: Turns,
    sent: HashMap<String, Sent>,
    /// The Chat's turn whose message Claude read into the answer it was giving
    /// already: that answer is this turn's now.
    joined: Option<String>,
    /// The permission mode Claude Code runs in, once it said so.
    mode: Option<String>,
    said: Said,
    /// The Chat is being told what [`Open::read`] found.
    telling: bool,
    /// When Claude Code said something last.
    heard: Option<Instant>,
    /// Between message_start and message_stop, even after the first call.
    writing: Option<String>,
    calls: Vec<Call>,
    wakes: Wakes,
    /// The Chat heard that the provider refuses, in this turn.
    told_again: bool,
}

impl Course {
    /// Notes the calls `message` makes or brings the results of. A sub-agent's
    /// are its own.
    fn note_calls(&mut self, message: &Value) {
        if !message["parent_tool_use_id"].is_null() || !message["agent_id"].is_null() {
            return;
        }
        if message["type"] == "stream_event" {
            let event = &message["event"];
            match event["type"].as_str() {
                Some("message_start") => {
                    self.writing = Some(text(&event["message"]["id"]).unwrap_or_default())
                }
                Some("message_stop") => self.writing = None,
                _ => {}
            }
            return;
        }
        let blocks = message["message"]["content"].as_array();
        for block in blocks.into_iter().flatten() {
            let word = |field: &str| block[field].as_str().unwrap_or_default().to_string();
            match block["type"].as_str() {
                Some("tool_use") => {
                    let (id, tool) = (word("id"), word("name"));
                    self.wakes.called(&tool, &block["input"]);
                    if !self.calls.iter().any(|call| call.id == id) {
                        let aside = block["input"]["run_in_background"] == true;
                        let schedule = (tool == "CronDelete")
                            .then(|| text(&block["input"]["id"]))
                            .flatten();
                        self.calls.push(Call {
                            id,
                            tool,
                            reply: text(&message["message"]["id"]).unwrap_or_default(),
                            gate: Gate::Waiting,
                            aside,
                            schedule,
                        });
                    }
                }
                Some("tool_result") => {
                    let of = word("tool_use_id");
                    if let Some(at) = self.calls.iter().position(|call| call.id == of) {
                        let call = self.calls.remove(at);
                        if block["is_error"] != true {
                            self.wakes.succeeded(call, &message["tool_use_result"]);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Reading a steer removes its deadline with it (Step::Read).
    fn deadline(&self, reply: &str) -> Option<Instant> {
        if self.writing.is_some() || self.turns.stopping() {
            return None;
        }
        self.sent
            .values()
            .filter_map(|sent| {
                let (of, at) = sent.stop.as_ref()?;
                (of == reply).then_some(*at)
            })
            .min()
    }

    /// Notes the message, for the line that carries it.
    fn send(&mut self, sent: Sent) -> Value {
        // Claude Code passes over an id its session already has.
        let uuid = uuid::Uuid::new_v4().to_string();
        let when = match &sent.turn {
            Some(turn) => {
                self.said.note(&uuid, turn);
                self.turns.sent(&uuid);
                When::Later
            }
            None => {
                self.turns.steered(&uuid);
                When::Next
            }
        };
        let line = user(sent.content.clone(), &uuid, when);
        self.sent.insert(uuid, sent);
        line
    }

    /// What the steps mean for the Chat, and the lines that go out for them.
    fn follow(&mut self, steps: Vec<Step>) -> (Vec<News>, Vec<Value>) {
        let (mut news, mut lines) = (Vec::new(), Vec::new());
        for step in steps {
            match step {
                Step::Ended(id, end) => {
                    let turn = match &id {
                        Id::Message(uuid) => self.sent.remove(uuid).and_then(|sent| sent.turn),
                        Id::Own(_) => None,
                    };
                    self.calls.clear();
                    self.writing = None;
                    self.told_again = false;
                    news.push(News::Ended(self.joined.take().or(turn), end));
                }
                Step::Read(uuid) => {
                    let turn = self.sent.remove(&uuid).and_then(|sent| sent.turn);
                    self.joined = turn.or(self.joined.take());
                }
                Step::Unread(uuid) => match self.sent.remove(&uuid) {
                    Some(Sent {
                        stopped: true,
                        turn: None,
                        ..
                    }) => news.push(News::NotRead),
                    Some(sent) if sent.stopped => {
                        news.push(News::Ended(sent.turn, End::Stopped { by_person: true }));
                    }
                    Some(sent) if !sent.again => {
                        lines.push(self.send(Sent {
                            stop: None,
                            again: true,
                            ..sent
                        }));
                    }
                    Some(sent) => news.push(News::Lost(sent.turn)),
                    None => {}
                },
                Step::Again {
                    attempt,
                    of,
                    wait_ms,
                } => {
                    tracing::info!(attempt, of, wait_ms, "Claude Code asks the provider again");
                    if attempt >= TOLD_FROM && !std::mem::replace(&mut self.told_again, true) {
                        news.push(News::Again { attempt, of });
                    }
                }
                Step::Began(_) | Step::Said(_) => {}
            }
        }
        (news, lines)
    }
}

/// What the Chat has to know.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// A turn of Claude Code's ended: the Chat's turn it answered, or none for
    /// one Claude Code began by itself.
    Ended(Option<String>, End),
    /// Claude Code runs in this permission mode from here on.
    Mode(String),
    /// The provider refused more than once, and Claude Code goes on trying.
    Again { attempt: u64, of: u64 },
    /// Claude Code never read a message, sent twice: the one of this turn, or
    /// one sent into a turn.
    Lost(Option<String>),
    /// The person stopped the turn before Claude read a message sent into it:
    /// it does not run.
    NotRead,
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

#[derive(Debug)]
pub struct Open {
    pub link: Link,
    course: Mutex<Course>,
    running: tokio::sync::Mutex<Option<Running>>,
    ending: AtomicBool,
    /// Somebody sees to it that a message is not held back (`watch.rs`).
    pub making_room: AtomicBool,
    /// The person's skills Claude Code has itself.
    pub skills: Vec<Named>,
}

impl Open {
    pub fn new(running: Running, said: Said) -> Self {
        Self {
            link: running.link.clone(),
            course: Mutex::new(Course {
                mode: text(&running.about["current_permission_mode"]),
                said,
                heard: Some(Instant::now()),
                ..Course::default()
            }),
            skills: named(&running.about),
            running: tokio::sync::Mutex::new(Some(running)),
            ending: AtomicBool::new(false),
            making_room: AtomicBool::new(false),
        }
    }

    fn course(&self) -> MutexGuard<'_, Course> {
        self.course.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends the message of the Chat's turn `turn`, or, with none, one into the
    /// running turn. False when it is no longer `wanted`: asked under the lock,
    /// which [`Open::stop`] takes too, so a Stop finds the message or keeps it
    /// back.
    pub fn say(
        &self,
        turn: Option<&str>,
        content: impl Into<Value>,
        wanted: impl FnOnce() -> bool,
    ) -> Result<bool, Failed> {
        self.say_from(turn, content, false, wanted)
    }

    pub(crate) fn say_from(
        &self,
        turn: Option<&str>,
        content: impl Into<Value>,
        person: bool,
        wanted: impl FnOnce() -> bool,
    ) -> Result<bool, Failed> {
        let mut course = self.course();
        if !wanted() {
            return Ok(false);
        }
        let reply = course
            .writing
            .as_ref()
            .or_else(|| course.calls.last().map(|c| &c.reply));
        let stop = reply
            .filter(|id| person && turn.is_none() && !id.is_empty() && !course.turns.stopping())
            .map(|id| (id.clone(), Instant::now() + super::watch::GRACE));
        self.queue(&mut course, turn, content.into(), stop)
    }

    /// Keep the queue, its UUID and the message together for a shutdown
    /// snapshot. Stop takes the course lock before we look at the turn.
    pub(crate) fn say_turn(
        &self,
        worker: &crate::cli::worker::Worker,
        id: &str,
        turn: &str,
        entry: Option<&str>,
        message: (&Value, crate::cli::attachments::MessageText),
        content: Value,
    ) -> Result<bool, Failed> {
        let mut course = self.course();
        worker
            .with(id, |s| {
                if !s.turn.as_ref().is_some_and(|t| t.id == turn && !t.stopping) {
                    return Ok(false);
                }
                if worker.links.closed() {
                    return Err(Failed::Gone);
                }
                self.queue(&mut course, Some(turn), content, None)?;
                let (message, said) = message;
                super::again::note(s, turn, entry, message, false);
                if let Some(began) = &mut s.began
                    && !said.files.is_empty()
                {
                    began.prepared = Some(said);
                }
                Ok(true)
            })
            .unwrap_or(Ok(false))
    }

    fn queue(
        &self,
        course: &mut Course,
        turn: Option<&str>,
        content: Value,
        stop: Option<(String, Instant)>,
    ) -> Result<bool, Failed> {
        if self.ending() {
            return Err(Failed::Gone);
        }
        let line = course.send(Sent {
            turn: turn.map(str::to_string),
            content,
            stop,
            again: false,
            stopped: false,
        });
        self.link.write(line).map(|()| true)
    }

    /// Whether the message of the Chat's turn `turn` still waits for its answer.
    #[cfg(test)]
    pub fn waits(&self, turn: &str) -> bool {
        let course = self.course();
        let sent = course.sent.values().map(|sent| &sent.turn);
        sent.chain([&course.joined])
            .any(|own| own.as_deref() == Some(turn))
    }

    /// Stops what runs, for the person, with the messages sent into it that
    /// Claude did not read: none of them runs after it.
    /// What is sent from here on is not stopped, however late this is awaited.
    pub fn stop(&self) -> impl Future<Output = Result<Value, Failed>> + use<> {
        let mut course = self.course();
        course.turns.stop();
        for sent in course.sent.values_mut() {
            sent.stopped = true;
        }
        let fields = Map::from_iter([("cancel_queued".to_string(), Value::Bool(true))]);
        self.link.ask("interrupt", fields, STOP)
    }

    /// Whether what [`Open::stop`] was called for still runs, or waits.
    pub fn stopping(&self) -> bool {
        let course = self.course();
        let turns = |sent: &Sent| sent.stopped && sent.turn.is_some();
        course.turns.stopping() || course.sent.values().any(turns)
    }

    /// The answer to a card ends the turn that asked, with no [`Open::stop`].
    pub fn cut_short(&self) {
        self.course().turns.cut_short();
    }

    /// The permission mode Claude Code runs in, as it said last.
    pub fn mode(&self) -> Option<String> {
        self.course().mode.clone()
    }

    /// Whether Claude Code answers a message, or has one to answer.
    pub fn at_work(&self) -> bool {
        self.course().turns.running()
    }

    /// Whether a message sent into the running turn was not read yet.
    pub fn unread(&self) -> bool {
        self.course().turns.unread()
    }

    /// Claude's calls that have no result yet, a sub-agent's not among them.
    pub fn calls(&self) -> Vec<Call> {
        self.course().calls.clone()
    }

    /// A call already through the gate, or ahead of one that is, stays.
    pub(super) fn skip(&self, id: &str, tool: &str, arrived: Instant, decided: bool) -> bool {
        let mut course = self.course();
        let Some(at) = course
            .calls
            .iter()
            .position(|c| c.id == id && c.tool == tool)
        else {
            return false;
        };
        let call = &course.calls[at];
        if !decided
            && call.gate == Gate::Waiting
            && course.deadline(&call.reply).is_some_and(|at| arrived >= at)
        {
            return true;
        }
        let (before, rest) = course.calls.split_at_mut(at);
        let call = &mut rest[0];
        call.gate = Gate::Passed;
        for earlier in before {
            if earlier.reply == call.reply && earlier.gate == Gate::Waiting {
                earlier.gate = Gate::Ahead;
            }
        }
        false
    }

    /// A single command can move for any message. With several calls,
    /// wait for the person's deadline and a call seen at the gate.
    pub(super) fn blocker(&self) -> Option<(String, bool)> {
        let course = self.course();
        if !course.turns.unread() {
            return None;
        }
        let lone = course.calls.len() == 1;
        for call in &course.calls {
            if call.aside || !super::watch::MOVABLE.contains(&call.tool.as_str()) {
                continue;
            }
            let deadline = course.deadline(&call.reply);
            if call.gate == Gate::Passed && deadline.is_some_and(|at| Instant::now() >= at) {
                return Some((call.id.clone(), true));
            }
            // Without a gate or a known author, keep the single-command timer.
            if lone
                && (deadline.is_some()
                    || course
                        .sent
                        .values()
                        .any(|s| s.turn.is_none() && s.stop.is_none()))
            {
                return Some((call.id.clone(), false));
            }
        }
        None
    }

    /// How long Claude Code has said nothing.
    pub fn silent_for(&self) -> Duration {
        self.course()
            .heard
            .map_or(Duration::ZERO, |at| at.elapsed())
    }

    /// As if Claude Code had said its last word this much earlier.
    #[cfg(test)]
    pub fn silent_since(&self, before: Duration) {
        self.course().heard = Instant::now().checked_sub(before);
    }

    /// Whether Claude Code would go on by itself later.
    pub fn wakes_up(&self) -> bool {
        self.course().wakes.any()
    }

    /// Whether Claude Code is through with everything, and the Chat knows
    /// ([`Open::told`]): the next message is not taken for one before it.
    pub fn free(&self) -> bool {
        let course = self.course();
        !course.telling && !course.turns.running()
    }

    /// The Chat knows what [`Open::read`] found.
    pub fn told(&self) {
        self.course().telling = false;
    }

    /// Takes in what Claude Code said. A message it dropped unread goes out
    /// again.
    pub fn read(&self, message: &Value) -> Vec<News> {
        let mut course = self.course();
        course.heard = Some(Instant::now());
        course.note_calls(message);
        let steps = course.turns.read(message);
        let (mut news, lines) = course.follow(steps);
        let mode = text(&message["permissionMode"]);
        if mode.is_some() && mode != course.mode {
            course.mode.clone_from(&mode);
            news.extend(mode.map(News::Mode));
        }
        for line in lines {
            let _ = self.link.write(line);
        }
        course.telling = !news.is_empty();
        news
    }

    /// Claude Code is gone: nothing goes out again.
    pub fn gone(&self) -> Vec<News> {
        let mut course = self.course();
        let steps = course.turns.gone();
        for sent in course.sent.values_mut() {
            sent.again = true;
        }
        course.follow(steps).0
    }

    /// Ends Claude Code and waits until it is gone, also when somebody else
    /// began that.
    pub async fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        let mut running = self.running.lock().await;
        if let Some(running) = running.take() {
            running.end(PATIENCE).await;
        }
    }

    async fn end_at_work(&self) {
        self.ending.store(true, Ordering::SeqCst);
        if let Some(running) = self.running.lock().await.take() {
            running.end_at_work(PATIENCE).await;
        }
    }

    /// The process, unless it ended.
    pub fn pid(&self) -> Option<u32> {
        self.running.try_lock().ok()?.as_ref()?.pid()
    }

    /// Once the output ends or we start closing, nothing new goes here.
    pub fn ending(&self) -> bool {
        self.ending.load(Ordering::SeqCst) || self.link.ended()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::link::connection::{Event, connect};
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf};
    use tokio::sync::mpsc::UnboundedReceiver;

    struct Claude {
        open: Open,
        said: Lines<BufReader<ReadHalf<DuplexStream>>>,
        _says: WriteHalf<DuplexStream>,
        _events: UnboundedReceiver<Event>,
    }

    impl Claude {
        fn new() -> Self {
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let (reader, writer) = tokio::io::split(ours);
            let (said, says) = tokio::io::split(theirs);
            let (link, events) = connect(reader, writer);
            let open = Open {
                link,
                course: Mutex::default(),
                running: tokio::sync::Mutex::new(None),
                ending: AtomicBool::new(false),
                making_room: AtomicBool::new(false),
                skills: Vec::new(),
            };
            Self {
                open,
                said: BufReader::new(said).lines(),
                _says: says,
                _events: events,
            }
        }

        /// The id, the text and the priority of the next message sent.
        async fn heard(&mut self) -> (String, String, Option<String>) {
            let line = self.said.next_line().await.unwrap().unwrap();
            let line: Value = serde_json::from_str(&line).unwrap();
            let text = |value: &Value| value.as_str().map(str::to_string);
            (
                text(&line["uuid"]).unwrap(),
                text(&line["message"]["content"]).unwrap(),
                text(&line["priority"]),
            )
        }

        fn state(&self, uuid: &str, state: &str) -> Vec<News> {
            let kind = "command_lifecycle";
            let news = json!({ "type": kind, "command_uuid": uuid, "state": state });
            self.open.read(&news)
        }

        fn result(&self, uuid: &str) -> Vec<News> {
            self.open.read(&json!({
                "type": "result", "subtype": "success", "is_error": false, "result": "ok",
                "num_turns": 1, "user_message_uuids": [uuid],
            }))
        }
    }

    #[tokio::test]
    async fn only_successful_schedule_calls_change_what_wakes_claude() {
        let claude = Claude::new();
        let open = &claude.open;
        let ask = |id: &str, tool: &str, schedule: &str| {
            open.read(&json!({ "type": "assistant", "message": { "content": [{
                "type": "tool_use", "id": id, "name": tool, "input": { "id": schedule }
            }] }}));
        };
        let answer = |id: &str, error: bool, result: Value| {
            open.read(
                &json!({ "type": "user", "tool_use_result": result, "message": { "content": [{
                    "type": "tool_result", "tool_use_id": id, "is_error": error
                }] }}),
            );
        };
        ask("a", "CronCreate", "");
        assert!(!open.wakes_up());
        answer("a", true, json!({}));
        assert!(!open.wakes_up());
        ask("b", "CronCreate", "");
        answer("b", false, json!({"id":"bread"}));
        assert!(open.wakes_up());
        ask("c", "CronDelete", "bread");
        assert!(open.wakes_up());
        answer("c", true, json!({}));
        assert!(open.wakes_up());
        ask("d", "CronDelete", "another");
        answer("d", false, json!({}));
        assert!(open.wakes_up());
        ask("e", "CronDelete", "bread");
        answer("e", false, json!({}));
        assert!(!open.wakes_up());

        ask("f", "CronCreate", "");
        answer("f", false, Value::Null);
        answer("f", false, Value::Null);
        assert!(open.wakes_up());
        ask("g", "CronDelete", "unnamed");
        answer("g", false, Value::Null);
        assert!(!open.wakes_up());
    }

    #[tokio::test]
    async fn an_end_names_the_turn_its_message_was_sent_for() {
        let mut claude = Claude::new();
        assert!(!claude.open.at_work());
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        assert!(claude.open.at_work() && claude.open.waits("t1"));
        let (uuid, text, priority) = claude.heard().await;
        assert_eq!((text.as_str(), priority), ("bake", None));
        assert!(claude.state(&uuid, "started").is_empty());
        assert_eq!(
            claude.result(&uuid),
            [News::Ended(Some("t1".into()), End::Done)]
        );
        assert!(!claude.open.at_work());
        // Until the Chat knows, the next one waits.
        assert!(!claude.open.free());
        claude.open.told();
        assert!(claude.open.free());
        assert!(claude.open.course().sent.is_empty());
        // Kept back: its turn was stopped, or Claude Code is ending.
        assert_eq!(claude.open.say(Some("t2"), "bake", || false), Ok(false));
        assert!(!claude.open.at_work());
        claude.open.end().await;
        assert!(claude.open.say(Some("t2"), "bake", || true).is_err());
    }

    // Prevents: a message sent while Claude worked getting lost, or going out
    // for ever.
    #[tokio::test]
    async fn a_message_dropped_unread_goes_out_once_more_under_a_new_id() {
        let mut claude = Claude::new();
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        let (first, ..) = claude.heard().await;
        claude.state(&first, "started");
        claude.open.say(None, "with rye", || true).unwrap();
        let (steered, _, priority) = claude.heard().await;
        assert_eq!(priority.as_deref(), Some("next"));

        assert!(claude.state(&steered, "cancelled").is_empty());
        let (again, text, _) = claude.heard().await;
        assert_eq!(text, "with rye");
        assert_ne!(again, steered);
        assert_eq!(claude.state(&again, "cancelled"), [News::Lost(None)]);
    }

    // Prevents: a turn that never ends, because Claude read its message into the
    // answer to the one before.
    #[tokio::test]
    async fn an_answer_to_two_messages_ends_the_later_ones_turn() {
        let mut claude = Claude::new();
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        let (first, ..) = claude.heard().await;
        claude.state(&first, "started");
        claude.open.say(Some("t2"), "with rye", || true).unwrap();
        let (second, ..) = claude.heard().await;
        assert!(claude.state(&second, "started").is_empty());
        assert!(claude.open.waits("t2"));
        assert_eq!(
            claude.result(&first),
            [News::Ended(Some("t2".into()), End::Done)]
        );
        assert!(!claude.open.waits("t2") && !claude.open.at_work());
    }

    #[tokio::test]
    async fn a_message_after_stop_cannot_pass_the_interrupt() {
        let mut claude = Claude::new();
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        claude.heard().await;
        let stop = claude.open.stop();
        claude.open.say(None, "with rye", || true).unwrap();
        let line = claude.said.next_line().await.unwrap().unwrap();
        let line: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(line["request"]["subtype"], "interrupt");
        assert_eq!(claude.heard().await.1, "with rye");
        drop(stop);
    }

    // Prevents: a Stop before Claude began sending the stopped message again, or
    // Claude at work right after it on one sent into the turn.
    #[tokio::test]
    async fn a_stop_ends_the_turn_and_runs_no_message_sent_into_it() {
        let mut claude = Claude::new();
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        let (first, ..) = claude.heard().await;
        claude.open.say(None, "with rye", || true).unwrap();
        let (steered, ..) = claude.heard().await;
        // Its answer never comes here: what is written before it counts.
        let stop = tokio::time::timeout(Duration::from_millis(50), claude.open.stop());
        assert!(stop.await.is_err());
        let line = claude.said.next_line().await.unwrap().unwrap();
        let line: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            line["request"],
            json!({ "subtype": "interrupt", "cancel_queued": true })
        );

        assert_eq!(
            claude.state(&first, "cancelled"),
            [News::Ended(
                Some("t1".into()),
                End::Stopped { by_person: true }
            )]
        );
        assert_eq!(claude.state(&steered, "cancelled"), [News::NotRead]);
        // The next one is the next that goes out.
        claude.open.say(Some("t2"), "bake again", || true).unwrap();
        assert_eq!(claude.heard().await.1, "bake again");
    }

    // Prevents: a composer that goes on showing the mode a card just changed.
    #[tokio::test]
    async fn a_change_of_the_mode_is_told_once() {
        let claude = Claude::new();
        assert_eq!(claude.open.mode(), None);
        let says = |kind: &str, mode: &str| {
            let news = json!({ "type": "system", "subtype": kind, "permissionMode": mode });
            claude.open.read(&news)
        };
        assert_eq!(says("init", "default"), [News::Mode("default".into())]);
        assert!(says("init", "default").is_empty());
        assert_eq!(
            says("status", "acceptEdits"),
            [News::Mode("acceptEdits".into())]
        );
        assert_eq!(claude.open.mode().as_deref(), Some("acceptEdits"));
    }

    #[tokio::test]
    async fn an_end_of_claude_code_ends_its_turn_and_sends_nothing() {
        let mut claude = Claude::new();
        claude.open.say(Some("t1"), "bake", || true).unwrap();
        let (uuid, ..) = claude.heard().await;
        // Never begun: the turn's message was not read.
        assert_eq!(claude.open.gone(), [News::Lost(Some("t1".into()))]);
        claude.open.say(Some("t2"), "bake", || true).unwrap();
        let (second, ..) = claude.heard().await;
        assert_ne!(uuid, second);
        claude.state(&second, "started");
        let news = claude.open.gone();
        assert!(
            matches!(&news[..], [News::Ended(Some(turn), End::Failed(_))] if turn == "t2"),
            "{news:?}"
        );
    }
}
