//! Between turns. The process a turn leaves stays up for the next one, and
//! the agent may go on talking: with the sub-agents capability declared, an
//! agent ends its turn while its sub-agents still work, and their traffic
//! and requests keep coming; an agent may also speak on its own after its
//! turn. A task reads all of it while no turn holds the process, writes it
//! as a turn would, answers what asks for a person nobody is shown, and
//! stops the process once it has been idle for the idle timeout with no
//! sub-agent working.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::allow;
use crate::config::AutoAllow;
use crate::config::HARNESS_PREFIX;
use crate::elicitation;
use crate::manager::Manager;
use crate::names;
use crate::permission;
use crate::rpc::Inbound;
use crate::runtime::{CLOSE_TIMEOUT, Conversation, Live, lock};
use crate::subagents::Subagents;
use crate::transcript::{End, Mapper, StopReason};
use crate::uploads::Folder;
use crate::writer::TranscriptWriter;

/// How many cancelled permission requests one stretch between turns tells.
const MAX_DECLINED_NOTICES: u32 = 3;
const SEND_TIMEOUT_MS: u64 = 30_000;

/// The process with no turn, read by its task, which hands it to the turn
/// that wakes it and stops it otherwise. It stays in `conv.live` until the
/// turn holds the process, so a shutdown finds the process in one or the
/// other. Dropped, it kills the process with its task.
pub(crate) struct Parked {
    /// Taken by the turn that wakes the task.
    wake: Option<oneshot::Sender<oneshot::Sender<()>>>,
    task: JoinHandle<()>,
    /// Closed once the task handed the process over, or began to stop it.
    ended: watch::Receiver<()>,
    /// Where the task leaves the process for the turn that woke it.
    left: Arc<Mutex<Option<Live>>>,
    /// One of the agent's own sub-agents still works, as the task last read it.
    working: Arc<AtomicBool>,
    grace: Duration,
}

impl Parked {
    /// Asks for the process; once the answer comes, `take` gives it unless
    /// the task stops it. A turn that comes after another woke the task
    /// waits for the same answer, so none takes the process mid-handoff.
    pub(crate) fn wake(&mut self) -> impl Future<Output = ()> + use<> {
        let (done, held) = oneshot::channel();
        // The task reads a dropped `held` as a turn that was aborted.
        let held = self
            .wake
            .take()
            .and_then(|wake| wake.send(done).ok().map(|()| held));
        let mut ended = self.ended.clone();
        async move {
            let _ = ended.changed().await;
            drop(held);
        }
    }

    /// The process the task left for the turn that woke it. A task that is
    /// stopping the process instead is left in `conv.stopping` to finish
    /// that, where a shutdown waits for it.
    pub(crate) fn take(self, conv: &Conversation) -> Option<Live> {
        let live = lock(&self.left).take();
        if live.is_none() {
            let mut stopping = lock(&conv.stopping);
            stopping.retain(Parked::is_up);
            stopping.push(self);
        }
        live
    }

    /// Done once the task stopped the process, or handed it to a turn.
    pub(crate) async fn stop(mut self) {
        // A task not woken yet reads the dropped wake as a stop.
        drop(self.wake.take());
        let _ = (&mut self.task).await;
        // A turn aborted as the task handed it the process left it here.
        let mut left = lock(&self.left).take();
        Live::stop(&mut left, self.grace).await;
    }

    /// The process is still up.
    pub(crate) fn is_up(&self) -> bool {
        !self.task.is_finished()
    }

    /// One of the agent's own sub-agents still works after the turn.
    pub(crate) fn subagent_working(&self) -> bool {
        self.working.load(Ordering::Relaxed)
    }
}

impl Drop for Parked {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What the agent says on the conversation's own session with no prompt
/// open: an assistant message per agent message id, or per burst when it
/// gives none, closed after a quiet spell or when a turn starts.
pub(crate) struct Between {
    mapper: Mapper,
    writer: TranscriptWriter,
    /// The agent's id of the open message, when it gave one.
    message_id: Option<String>,
    /// When the agent last said something here.
    last: Instant,
    /// Cancelled permission requests told in the chat here; past the cap none is.
    declined: u32,
}

impl Between {
    /// Entry ids carry `id`, unique in the conversation: `<turn>_before`
    /// for the time before a new process's first prompt, `<turn>_after`
    /// for the time after a turn.
    pub(crate) fn new(subagents: &Subagents, id: &str) -> Between {
        Between {
            mapper: Mapper::new(id),
            writer: subagents.writer(id),
            message_id: None,
            last: Instant::now(),
            declined: 0,
        }
    }

    pub(crate) fn mapper(&mut self) -> &mut Mapper {
        &mut self.mapper
    }

    async fn update(&mut self, update: &Value) {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        if let Some("agent_message_chunk" | "agent_thought_chunk") = kind {
            let id = update.get("messageId").and_then(Value::as_str);
            if id.is_some() && id != self.message_id.as_deref() {
                let writes = self.mapper.close_open();
                self.writer.apply(writes).await;
            }
            if id.is_some() || !self.mapper.is_open() {
                self.message_id = id.map(str::to_string);
            }
        }
        let writes = self.mapper.update(update);
        self.writer.apply(writes).await;
        self.last = Instant::now();
    }

    /// After a quiet spell, or as a turn starts: the open message closes,
    /// and its calls still running keep their cards for later updates.
    pub(crate) async fn close(&mut self) {
        let writes = self.mapper.close_open();
        self.writer.apply(writes).await;
        self.writer.flush().await;
        self.message_id = None;
    }

    /// The update is about a call written here: a turn that started meanwhile
    /// hands it back, so its card is not written twice.
    pub(crate) fn has_call(&self, update: &Value) -> bool {
        self.mapper.has_call_of(update)
    }

    pub(crate) async fn update_call(&mut self, update: &Value) {
        let writes = self.mapper.update(update);
        self.writer.apply(writes).await;
    }

    /// The process stops: the open message closes, and a call still
    /// running gets the error result a turn's end gives it.
    pub(crate) async fn finish(&mut self) {
        let writes = self.mapper.finish(End::Stop(StopReason::End));
        self.writer.apply(writes).await;
        self.writer.flush().await;
        self.message_id = None;
    }
}

impl Live {
    /// The process in `slot` stops: what the agent said between turns
    /// closes, and every sub-agent still working ends as lost. It stays in
    /// `slot` until only the kill is left, so a caller aborted meanwhile
    /// leaves it for the shutdown, which stops it again.
    pub(crate) async fn stop(slot: &mut Option<Live>, grace: Duration) {
        if let Some(live) = slot.as_mut() {
            let writes = live.subagents.lose(&mut live.between.mapper).await;
            live.between.writer.apply(writes).await;
            if let Some(line) = live.left_running.lost() {
                let data = json!({"reason": "info", "message": line});
                let writes = live.between.mapper.notice("background_lost", data);
                live.between.writer.apply(writes).await;
            }
            live.between.finish().await;
        }
        if let Some(live) = slot.take() {
            live.process.stop(grace).await;
        }
    }

    pub(crate) async fn tick(&mut self) {
        self.between.writer.tick().await;
        self.subagents.tick().await;
    }

    /// The conversation's model, which every message the process writes carries.
    pub(crate) fn set_model(&mut self, model: &str) {
        self.between.writer.set_model(model);
        self.subagents.set_model(model);
    }

    fn is_pending(&self) -> bool {
        self.between.writer.is_pending() || self.subagents.is_pending()
    }
}

/// Hands the process in `slot` to a task until a turn or a stop takes it
/// back, in `conv.live`. It leaves `slot` only then, so a turn aborted
/// meanwhile leaves it to the shutdown. `turn` is the mapper of the turn
/// that ended.
pub(crate) async fn park(
    manager: &Arc<Manager>,
    conv: &Arc<Conversation>,
    slot: &mut Option<Live>,
    turn: &mut Mapper,
) {
    let Some(live) = slot.as_mut() else { return };
    live.between.close().await;
    live.between.mapper.take_compactions(turn);
    live.between.mapper.forget_notice();
    // A call still running keeps the mapper that wrote its card.
    if !live.between.mapper.has_running() {
        let mut after = Between::new(&live.subagents, &format!("{}_after", turn.id()));
        after.mapper.take_compactions(&mut live.between.mapper);
        live.between = after;
    }
    // Commands that go on keep the cards the turn wrote.
    let cards = live.left_running.take_cards();
    live.between.mapper.adopt(cards);
    let run = &manager.options.run;
    let (idle, turn_idle) = manager.settings().await;
    let idle = run.idle.unwrap_or(idle);
    let turn_idle = run.turn_idle.unwrap_or(turn_idle);
    let (wake, woken) = oneshot::channel();
    let (ending, ended) = watch::channel(());
    let left = Arc::default();
    // Stored before the task runs: one that stops at once must find it.
    let mut parked = lock(&conv.live);
    let live = slot.take().expect("checked above");
    // Set before the task's first poll, so a release at once sees it.
    let working = Arc::new(AtomicBool::new(live.subagents.working()));
    let task = tokio::spawn(read(
        manager.clone(),
        conv.clone(),
        live,
        (Arc::clone(&left), Arc::clone(&working)),
        woken,
        ending,
        (idle, turn_idle),
    ));
    *parked = Some(Parked {
        wake: Some(wake),
        task,
        ended,
        left,
        working,
        grace: run.stop_grace,
    });
}

/// Reads the agent until a turn takes the process; stops it when woken by
/// a stop, or once it sat idle for `idle` with no sub-agent working, or
/// closed its output. A sub-agent the agent never ends holds off the idle
/// stop only until the agent said nothing for the longer of `idle` and
/// `turn_idle`.
async fn read(
    manager: Arc<Manager>,
    conv: Arc<Conversation>,
    mut live: Live,
    (left, working): (Arc<Mutex<Option<Live>>>, Arc<AtomicBool>),
    mut woken: oneshot::Receiver<oneshot::Sender<()>>,
    ending: watch::Sender<()>,
    (idle, turn_idle): (Duration, Duration),
) {
    let timings = manager.options.run.clone();
    // A stop from here on is for what the last turn left behind.
    let stopped = conv.stops.load(Ordering::SeqCst);
    let mut last = Instant::now();
    let (idled, woke) = loop {
        let quiet = live.between.last + timings.quiet;
        let busy = live.subagents.working();
        working.store(busy, Ordering::Relaxed);
        let wait = match busy {
            true => idle.max(turn_idle),
            false => idle,
        };
        // Stopped for being idle, it would take its commands with it.
        let stops = (last + wait).max(live.left_running.holds_until().unwrap_or(last));
        let told = live.left_running.due();
        tokio::select! {
            woke = &mut woken => break (false, woke.ok()),
            message = live.inbound.recv() => {
                let Some(message) = message else {
                    // It exited by itself: what ended before is still told.
                    while live.left_running.due().is_some() {
                        tell(&manager, &conv, stopped, &mut live).await;
                    }
                    break (true, None);
                };
                if let Inbound::State { session_id, state } = &message
                    && *session_id == live.acp_session_id
                {
                    live.left_running.state(state);
                }
                // What the agent sends between turns is activity; a v2 state
                // snapshot is not, as an idle agent sends them too.
                if !matches!(message, Inbound::State { .. }) {
                    last = Instant::now();
                }
                handle(&manager, &conv.key, &mut live, message, true).await;
                working.store(live.subagents.working(), Ordering::Relaxed);
                live.tick().await;
            }
            () = sleep_until(stops) => break (true, None),
            () = sleep_until(told.unwrap_or(last)), if told.is_some() => tell(&manager, &conv, stopped, &mut live).await,
            () = sleep_until(quiet), if live.between.mapper.is_open() => live.between.close().await,
            () = sleep(timings.stream_batch), if live.is_pending() => live.tick().await,
        }
    };
    // From here the process goes to a turn or stops, and its sub-agents end as lost.
    working.store(false, Ordering::Relaxed);
    // A wake that came with the idle stop still gets the process.
    let woke = woke.or_else(|| woken.try_recv().ok());
    // A turn aborted before the process came back leaves it to the stop.
    if let Some(done) = woke
        && !done.is_closed()
    {
        *lock(&left) = Some(live);
        return;
    }
    // A turn that wakes the task from here on starts its own process at once.
    drop(ending);
    if idled && live.values.caps.close && !live.process.rpc.is_closed() {
        let params = json!({"sessionId": live.acp_session_id});
        let close = live.process.rpc.request("session/close", params);
        let _ = timeout(CLOSE_TIMEOUT, close).await;
    }
    Live::stop(&mut Some(live), timings.stop_grace).await;
}

/// Goes on with the chat after commands it left running. The harness queues
/// the turn when another one runs. A stop after the first `stopped`, or a chat
/// that left this agent, ends it; what the harness took before is the harness's to stop.
async fn tell(manager: &Manager, conv: &Arc<Conversation>, stopped: u64, live: &mut Live) {
    let mut folder = Folder::new(manager.options.uploads_cache.clone());
    let told = live.left_running.take(|name, output| {
        let saved = folder.text(name, output);
        if let Err(error) = &saved {
            tracing::warn!(%error, "the output of a command left running could not be kept");
        }
        saved.ok()
    });
    let Some(message) = told else { return };
    let payload = json!({
        "harness": format!("{HARNESS_PREFIX}{}", live.key),
        "session_id": live.session_id,
        // Tried again with it, the harness takes it once.
        "idempotency_key": format!("acp_background_{}", uuid::Uuid::new_v4()),
        "message": message,
        // A chat deleted meanwhile stays deleted.
        "options": {"require_existing_session": true},
    });
    let host = manager.host().clone();
    let waits = manager.options.run.tell_again.clone();
    let conv = Arc::downgrade(conv);
    // On its own: the turn it starts waits for this task to hand the process over.
    tokio::spawn(async move {
        for wait in waits {
            sleep(wait).await;
            let now = conv.upgrade().map(|c| c.stops.load(Ordering::SeqCst));
            if now != Some(stopped) {
                return;
            }
            let sent = host
                .call("harness::send", payload.clone(), SEND_TIMEOUT_MS)
                .await;
            let Err(error) = sent else { return };
            tracing::warn!(%error, "the chat could not go on after a command it left running");
        }
    });
}

/// One message from the agent while no turn reads it: the task's, and what
/// a turn reads before its prompt goes out. An option change goes to the
/// chat's record only when it is `agents_own`, not the effect of a turn's sets.
pub(crate) async fn handle(
    manager: &Arc<Manager>,
    key: &str,
    live: &mut Live,
    message: Inbound,
    agents_own: bool,
) {
    let (session, update) = match message {
        Inbound::Request { id, method, params } => {
            return answer(manager, live, id, &method, &params).await;
        }
        Inbound::Notification { method, mut params } if method == "session/update" => (
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string),
            params
                .get_mut("update")
                .map(Value::take)
                .unwrap_or_default(),
        ),
        // No card is open between turns, so a withdrawn request finds none.
        Inbound::Notification { .. }
        | Inbound::Fence(_)
        | Inbound::State { .. }
        | Inbound::ReplayComplete { .. } => return,
    };
    live.named.note(session.as_deref(), &update);
    if session.as_deref() != Some(live.acp_session_id.as_str()) {
        live.subagents
            .child(session.as_deref(), &update, None)
            .await;
        return;
    }
    if live.continues_commands {
        live.left_running.note(&update, None);
    }
    let written = live.between.has_call(&update);
    let mut writes = Vec::new();
    let mapper = &mut live.between.mapper;
    let update = live
        .subagents
        .launched(update, (written, false), None, mapper, &mut writes)
        .await;
    let Some(update) = update else {
        live.between.writer.apply(writes).await;
        live.subagents.settled();
        return;
    };
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("usage_update") => live.values.absorb_update(&update),
        Some("config_option_update" | "current_mode_update" | "available_commands_update") => {
            let before = live.values.chat_options();
            live.values.absorb_update(&update);
            let after = live.values.chat_options();
            // First, so the windows are told the list the new value is in.
            manager
                .update_cache(key, live.sign_ins, |c| {
                    c.keeping_currents(|c| c.absorb_update(&update));
                })
                .await;
            if agents_own {
                manager
                    .options_reported(&live.session_id, key, &before, &after)
                    .await;
            }
        }
        // Codex names a session while its first turn runs, or after it.
        Some(names::UPDATE) => {
            (manager.names).pass_on(manager.host(), &live.session_id, &update);
        }
        Some("subagent_update" | "session_message" | "session_message_chunk") => {
            let mapper = &mut live.between.mapper;
            let writes = live.subagents.conversation(&update, None, mapper).await;
            live.between.writer.apply(writes).await;
            live.subagents.settled();
        }
        _ => live.between.update(&update).await,
    }
}

/// A request while no turn runs, a background sub-agent's say: the chat's
/// `auto_allow` level allows a permission request as in a turn; anything
/// that needs the person is answered as unseen, as during a replay, since no
/// card can open. A permission request answered so is told in the chat.
async fn answer(manager: &Manager, live: &mut Live, id: Value, method: &str, params: &Value) {
    let rpc = &live.process.rpc;
    let permission = method != elicitation::METHOD;
    let folder = live.folder.as_ref();
    let allow = match permission {
        true => {
            let stops = live.stops.load(Ordering::SeqCst);
            let level = match live.limited {
                true => AutoAllow::Off,
                false => manager.level_now(&live.session_id, &live.key).await,
            };
            // As in a turn: a stop while the mode was read wins over it.
            if live.stops.load(Ordering::SeqCst) != stops {
                let _ = rpc.respond(id, Ok(permission::cancelled()));
                return;
            }
            allow::answer(level, params, folder, &live.named)
        }
        false => None,
    };
    let session = params.get("sessionId").and_then(Value::as_str);
    live.named.note(session, &params["toolCall"]);
    if let Some(allow) = allow {
        let _ = rpc.respond(id, Ok(permission::selected(&allow)));
        return;
    }
    tracing::debug!(%method, ?session, "a request came while no turn runs, so nobody can answer it; it is answered as unseen");
    let _ = rpc.respond(id, Ok(elicitation::unshown(method)));
    if !permission || live.between.declined == MAX_DECLINED_NOTICES {
        return;
    }
    live.between.declined += 1;
    let name = manager.snapshot(&live.key).map(|(entry, _)| entry.name);
    let name = name.unwrap_or_else(|_| live.key.clone());
    let what = permission::title(params)
        .map(|title| format!(" to “{title}”"))
        .unwrap_or_default();
    let message =
        format!("{name} asked for permission{what} while no turn ran, so it was cancelled.");
    let data = json!({"reason": "permission_declined", "message": message, "tone": "warn"});
    let suffix = format!("declined_{}", live.between.declined);
    let writes = live.between.mapper.notice(&suffix, data);
    live.between.writer.apply(writes).await;
}
