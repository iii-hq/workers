//! Who may act on a device right now, and who uses it. A person at the console can take control
//! (the worker's `control` function): until they give it back, or stop
//! renewing it, everybody else is refused at once, and what was under way
//! ends first. The same rules as the wheel of the `computer` worker.
//!
//! It keeps out agents of a chat, not programs on this machine: a call that no
//! chat makes counts as a person's, and the word a holder is known by tells one
//! window from another. It is no password.
//!
//! Between chats, whoever acts first uses the device, and other chats' agents
//! wait until that chat did nothing there for a while. Looking is free.
//!
//! A turn is the time between two changes of control: it ends when somebody takes
//! control, gives it back or lets it run out. Every act keeps the turn it began
//! in, so what belongs to an earlier one is known for good, however control went
//! on since.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::chat::{Chat, Chats, calling_session};
use crate::{now_ms, room};

/// One hold lasts at most this long: whoever has control renews it, and one
/// who went away lets go within a minute.
pub const MAX_SECONDS: u64 = 60;
/// How long an act under way has to end before control changes hands all the
/// same: a device that hangs is no reason to keep a person from it.
const ACT_ENDS_WITHIN: Duration = Duration::from_secs(5);

const STOPPED: &str = "stopped: a person took control of this device";
const BUSY: &str = "busy: a person has control of this device. Wait until `control` is gone \
from this worker's devices::list, then take a new screenshot: they may have changed the screen";
const ENDING: &str = "this device is being shut down or deleted; try again in a moment";
/// A device that started has taken its memory by then.
const SETTLES_WITHIN: Duration = Duration::from_secs(60);

/// Whether an agent's chat makes this call: the harness names the chat on the
/// call itself, or in the baggage of its turn. Read it in the handler's own
/// task.
pub fn called_by_a_chat() -> bool {
    calling_session().is_some()
}

/// Who makes a call.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    /// The chat whose agent it is; `None` for a person or a script.
    pub chat: Option<&'a Chat>,
    /// The word they took control with.
    pub holder: Option<&'a str>,
}

impl Caller<'_> {
    /// Whether it is the person known by this word. No chat is, whatever word it
    /// says.
    fn is(self, holder: &str) -> bool {
        self.chat.is_none() && self.holder == Some(holder)
    }
}

/// What a call is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// Look at the screen: changes nothing for whoever uses the device.
    Looking,
    /// Everything else.
    Using,
}

#[derive(Debug, Clone)]
struct Hold {
    holder: String,
    since_ms: i64,
    until: Instant,
}

/// The last time somebody took control.
#[derive(Debug, Clone)]
struct Taken {
    holder: String,
    /// The turn that began with it.
    turn: u64,
    /// The turn that began when somebody else than `holder` took it last; 0 when
    /// nobody did.
    by_others: u64,
}

/// Control as it is told: never the word of whoever has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ControlTold {
    pub since_ms: i64,
    /// It ends then, unless it is renewed.
    pub until_ms: i64,
    /// It is the control of the `holder` who asks.
    pub yours: bool,
}

impl Hold {
    fn told(&self, asker: Option<&str>) -> ControlTold {
        let left = self.until.saturating_duration_since(Instant::now());
        ControlTold {
            since_ms: self.since_ms,
            until_ms: now_ms() + left.as_millis() as i64,
            yours: asker == Some(self.holder.as_str()),
        }
    }
}

/// The chat whose agent used a device last.
#[derive(Debug, Clone)]
struct InUse {
    chat: Chat,
    last: Instant,
    last_ms: i64,
    /// Its acts under way.
    acts: usize,
    /// It did something there. Until then the device is the chat's only while
    /// it tries.
    did: bool,
}

impl InUse {
    /// By both clocks: [`Instant`] stands still while the machine sleeps.
    fn is_over(&self, hold: Duration) -> bool {
        // Off: not even while it acts.
        hold.is_zero()
            || self.acts == 0
                && (self.last.elapsed() >= hold
                    || now_ms() - self.last_ms >= hold.as_millis() as i64)
    }
}

/// Who uses a device, as it is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UseTold {
    pub chat: Chat,
    /// When its agent last did something there. The worker's hold later the
    /// device is free for other chats.
    pub last_ms: i64,
}

#[derive(Default)]
struct Device {
    hold: Option<Hold>,
    taken: Option<Taken>,
    /// Control ran out, which ended this turn, and nobody was told yet.
    ran_out: Option<u64>,
    /// Acts under way.
    acts: usize,
    in_use: Option<InUse>,
    /// An agent started it, and since when nobody did, saw or held anything.
    agents: Option<Instant>,
    /// It was shut down because nobody used it for so long.
    given_up: Option<Duration>,
    /// Acts that shut it down, erase or delete it.
    ending: usize,
}

/// Forget a device nothing is known of.
fn tidy(devices: &mut HashMap<String, Device>, key: &str, hold: Duration) {
    if devices
        .get(key)
        .is_some_and(|d| d.acts == 0 && d.used(hold).is_none() && !d.is_known())
    {
        devices.remove(key);
    }
}

impl Device {
    fn held(&self) -> Option<&Hold> {
        self.hold.as_ref().filter(|h| h.until > Instant::now())
    }

    /// Control that ran out ends its turn before anybody else begins something.
    fn end_what_ran_out(&mut self, turns: &AtomicU64) {
        if self.hold.is_some() && self.held().is_none() {
            self.hold = None;
            self.ran_out = Some(turns.fetch_add(1, Ordering::Relaxed));
        }
    }

    /// The turn that began when somebody else than `caller` took control last.
    fn taken_from(&self, caller: Caller<'_>) -> u64 {
        match &self.taken {
            Some(taken) if caller.is(&taken.holder) => taken.by_others,
            Some(taken) => taken.turn,
            None => 0,
        }
    }

    fn used(&self, hold: Duration) -> Option<&InUse> {
        self.in_use.as_ref().filter(|u| !u.is_over(hold))
    }

    /// Something has to be remembered of it after everybody left.
    fn is_known(&self) -> bool {
        self.hold.is_some()
            || self.ran_out.is_some()
            || self.agents.is_some()
            || self.given_up.is_some()
    }

    fn is_unused(&self, limit: Duration) -> bool {
        let since = self
            .agents
            .filter(|_| self.acts == 0 && self.held().is_none());
        since.is_some_and(|since| since.elapsed() >= limit)
    }

    fn touch(&mut self) {
        if let Some(since) = &mut self.agents {
            *since = Instant::now();
        }
    }
}

/// What asking for control came to.
#[derive(Debug)]
pub struct Asked {
    /// Control as it is now; `None` when nobody has it.
    pub control: Option<ControlTold>,
    /// It is somebody else's now than before.
    pub changed: bool,
    /// The turn that ended, when it changed: what was pressed until then is to
    /// be lifted.
    pub over: u64,
    /// Why nobody can take it now.
    pub refused: Option<&'static str>,
}

/// Control of every device, keyed `<tenant>/<udid>`.
pub struct Controls {
    /// See [`Controls::new`].
    hold: Box<dyn Fn() -> Duration + Send + Sync>,
    devices: StdMutex<HashMap<String, Device>>,
    /// When a device was started, by its key.
    starts: StdMutex<HashMap<String, Instant>>,
    /// The turn it is, changed only under the lock of `devices`. Counted over all
    /// devices, so that one that was forgotten meanwhile never starts over.
    turns: AtomicU64,
    act_ended: Notify,
}

/// An act under way: control waits for it, and it asks whether it may go on.
pub struct Act {
    controls: Arc<Controls>,
    key: String,
    chat: Option<Chat>,
    holder: Option<String>,
    /// The turn it began in.
    turn: u64,
    /// It counts among the acts of the chat that uses the device.
    uses: bool,
    /// It ends the device because nobody did anything since then: anybody who
    /// comes back stops it.
    gives_up: Option<Instant>,
    /// It is past [`Self::ends_it`].
    ends: AtomicBool,
}

impl Act {
    /// Refuse to go on when somebody else took control since it began, also when
    /// they gave it back: the screen is not what it was. Ask after everything that
    /// takes time, right before the device is touched or looked at.
    pub fn check(&self) -> Result<(), String> {
        self.may_go_on(self.controls.lock().get(&self.key))
    }

    /// [`Self::check`], right before the device is shut down, erased or
    /// deleted: from here on nobody begins anything on it, or takes control of it,
    /// until this act is over.
    pub fn ends_it(&self) -> Result<(), String> {
        let mut devices = self.controls.lock();
        self.may_go_on(devices.get(&self.key))?;
        if let Some(device) = devices.get_mut(&self.key)
            && !self.ends.swap(true, Ordering::Relaxed)
        {
            device.ending += 1;
        }
        Ok(())
    }

    fn may_go_on(&self, device: Option<&Device>) -> Result<(), String> {
        if self.gives_up.is_some()
            && device.is_none_or(|d| d.acts != 1 || d.agents != self.gives_up)
        {
            return Err("somebody uses it again".into());
        }
        let caller = Caller {
            chat: self.chat.as_ref(),
            holder: self.holder.as_deref(),
        };
        if device.is_some_and(|d| d.taken_from(caller) > self.turn) {
            return Err(STOPPED.into());
        }
        Ok(())
    }

    pub fn turn(&self) -> u64 {
        self.turn
    }

    /// The turn in which this caller took control, if it has held it since
    /// this act began. Taking it again with the same word starts a new hold.
    pub fn held_turn(&self) -> Option<u64> {
        let devices = self.controls.lock();
        let device = devices.get(&self.key)?;
        let held = device.held()?;
        let turn = device.taken.as_ref()?.turn;
        (self.chat.is_none() && self.holder.as_ref() == Some(&held.holder) && turn <= self.turn)
            .then_some(turn)
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// It did something: only now the device is this chat's. True when it was
    /// not before, which viewers want to know.
    pub fn did(&self) -> bool {
        let mut devices = self.controls.lock();
        let in_use = devices.get_mut(&self.key).and_then(|d| self.uses_of(d));
        in_use.is_some_and(|in_use| !std::mem::replace(&mut in_use.did, true))
    }

    /// The use this act is a part of.
    fn uses_of<'a>(&self, device: &'a mut Device) -> Option<&'a mut InUse> {
        let mine = self.chat.as_ref().filter(|_| self.uses)?;
        device.in_use.as_mut().filter(|u| u.chat.id == mine.id)
    }
}

impl Drop for Act {
    fn drop(&mut self) {
        let mut devices = self.controls.lock();
        if let Some(device) = devices.get_mut(&self.key) {
            device.acts = device.acts.saturating_sub(1);
            device.touch();
            if self.ends.load(Ordering::Relaxed) {
                device.ending = device.ending.saturating_sub(1);
            }
            let mut in_vain = false;
            if let Some(in_use) = self.uses_of(device) {
                in_use.acts = in_use.acts.saturating_sub(1);
                // Counted from its end: an act can take minutes.
                (in_use.last, in_use.last_ms) = (Instant::now(), now_ms());
                in_vain = in_use.acts == 0 && !in_use.did;
            }
            if in_vain {
                // It came to nothing, and nobody else has to wait for that.
                device.in_use = None;
            }
        }
        tidy(&mut devices, &self.key, self.controls.hold());
        drop(devices);
        self.controls.act_ended.notify_waiters();
    }
}

impl Controls {
    /// `hold` is asked each time: a chat that did nothing on a device for so long
    /// doesn't use it any more. Zero: no chat waits for another.
    pub fn new(hold: impl Fn() -> Duration + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            hold: Box::new(hold),
            devices: StdMutex::default(),
            starts: StdMutex::default(),
            turns: AtomicU64::default(),
            act_ended: Notify::default(),
        })
    }

    fn hold(&self) -> Duration {
        (self.hold)()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Device>> {
        self.devices.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Refuse a caller while somebody else has control.
    pub fn may(&self, key: &str, caller: Caller<'_>) -> Result<(), String> {
        may(self.lock().get(key), caller)
    }

    /// Begin an act, or refuse it. A chat that uses the device from now on
    /// keeps other chats' agents out for as long as it goes on.
    pub fn begin(
        self: &Arc<Self>,
        key: &str,
        caller: Caller<'_>,
        doing: Doing,
    ) -> Result<Act, String> {
        let mut devices = self.lock();
        may(devices.get(key), caller)?;
        if devices.get(key).is_some_and(|d| d.ending > 0) {
            return Err(ENDING.into());
        }
        let hold = self.hold();
        let using = caller
            .chat
            .filter(|chat| chat.certain && doing == Doing::Using && !hold.is_zero());
        let before = devices.get(key).and_then(|d| d.used(hold));
        if let (Some(chat), Some(before)) = (caller.chat, before)
            && doing == Doing::Using
            && before.chat.id != chat.id
        {
            return Err(in_use(before, hold, chat.certain));
        }
        let (acts, did) = before.map_or((0, false), |b| (b.acts, b.did));
        let device = devices.entry(key.to_string()).or_default();
        device.end_what_ran_out(&self.turns);
        device.acts += 1;
        device.touch();
        if let Some(chat) = using {
            device.in_use = Some(InUse {
                chat: chat.clone(),
                last: Instant::now(),
                last_ms: now_ms(),
                acts: acts + 1,
                did,
            });
        }
        Ok(Act {
            controls: self.clone(),
            key: key.to_string(),
            chat: caller.chat.cloned(),
            holder: caller.holder.map(str::to_string),
            turn: self.turns.load(Ordering::Relaxed),
            uses: using.is_some(),
            gives_up: None,
            ends: AtomicBool::new(false),
        })
    }

    /// Begin an act for the call being served, or refuse it. Only while nobody
    /// has control it takes the time to learn whose call it is.
    pub async fn begin_call(
        self: &Arc<Self>,
        chats: &Chats,
        key: &str,
        holder: Option<&str>,
        doing: Doing,
    ) -> Result<Act, String> {
        let session = calling_session();
        self.may_call(key, session.as_deref(), holder)?;
        let chat = match session {
            Some(session) if doing == Doing::Using => Some(chats.of(session).await),
            // Whose it is doesn't matter to somebody who only looks.
            Some(session) => Some(Chat::unknown(session)),
            None => None,
        };
        let caller = Caller {
            chat: chat.as_ref(),
            holder,
        };
        self.begin(key, caller, doing)
    }

    /// Refuse a call of `session` while a person has control.
    pub fn may_call(
        &self,
        key: &str,
        session: Option<&str>,
        holder: Option<&str>,
    ) -> Result<(), String> {
        let chat = session.map(|id| Chat::unknown(id.to_string()));
        let caller = Caller {
            chat: chat.as_ref(),
            holder,
        };
        self.may(key, caller)
    }

    /// The chat that uses a device.
    pub fn user(&self, key: &str) -> Option<UseTold> {
        let devices = self.lock();
        let used = devices.get(key)?.used(self.hold())?;
        Some(UseTold {
            chat: used.chat.clone(),
            last_ms: used.last_ms,
        })
    }

    // ── devices nobody uses ─────────────────────────────────────────────

    /// The device was started, by a chat's agent or by somebody else.
    pub fn started(&self, key: &str, by_an_agent: bool) {
        let mut devices = self.lock();
        let device = devices.entry(key.to_string()).or_default();
        device.agents = by_an_agent.then(Instant::now);
        device.given_up = None;
        tidy(&mut devices, key, self.hold());
        drop(devices);
        self.starts().insert(key.to_string(), Instant::now());
    }

    fn starts(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.starts.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many devices started so lately that the memory they take still
    /// counts as free.
    fn starting(&self) -> u64 {
        let mut starts = self.starts();
        starts.retain(|_, at| at.elapsed() < SETTLES_WITHIN);
        starts.len() as u64
    }

    /// The memory left for one more device, when `each` takes so much.
    pub async fn free_memory(&self, each: u64) -> Option<u64> {
        let promised = each * self.starting();
        Some(room::free_memory().await?.saturating_sub(promised))
    }

    /// Somebody watches it.
    pub fn seen(&self, key: &str) {
        if let Some(device) = self.lock().get_mut(key) {
            device.touch();
        }
    }

    /// The device is shut down. Nobody uses it, and nobody has to remember who
    /// started it.
    pub fn ended(&self, key: &str) {
        let mut devices = self.lock();
        if let Some(device) = devices.get_mut(key) {
            device.agents = None;
            device.in_use = None;
        }
        tidy(&mut devices, key, self.hold());
        drop(devices);
        self.starts().remove(key);
    }

    /// Devices an agent started and nobody used, watched or controlled for
    /// `limit`. One a person started is never among them.
    pub fn unused(&self, limit: Duration) -> Vec<String> {
        self.lock()
            .iter()
            .filter(|(_, d)| d.is_unused(limit))
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Begin to shut a device down that nobody used for `limit`, if that is
    /// still so.
    pub fn begin_giving_up(self: &Arc<Self>, key: &str, limit: Duration) -> Option<Act> {
        let mut devices = self.lock();
        let device = devices.get_mut(key).filter(|d| d.is_unused(limit))?;
        device.acts += 1;
        Some(Act {
            controls: self.clone(),
            key: key.to_string(),
            chat: None,
            holder: None,
            turn: self.turns.load(Ordering::Relaxed),
            uses: false,
            gives_up: device.agents,
            ends: AtomicBool::new(false),
        })
    }

    /// It is shut down because nobody used it for `limit`. Whoever comes back
    /// is told.
    pub fn give_up(&self, key: &str, limit: Duration) {
        self.lock().entry(key.to_string()).or_default().given_up = Some(limit);
    }

    /// Why a device is shut down, if it was given up.
    pub fn given_up(&self, key: &str) -> Option<String> {
        let limit = self.lock().get(key)?.given_up?;
        Some(format!(
            "was shut down because nobody used it for {} minutes; boot it again",
            limit.as_secs() / 60
        ))
    }

    pub fn told(&self, key: &str, asker: Option<&str>) -> Option<ControlTold> {
        let devices = self.lock();
        Some(devices.get(key)?.held()?.told(asker))
    }

    /// Take control for `seconds`, or go on with one's own; with 0, give one's
    /// own back. `if_free` takes it from nobody else, and nobody takes it of a
    /// device that is being shut down. Nothing new begins from here on;
    /// [`Self::acts_end`] waits for what is under way.
    pub fn ask(&self, key: &str, holder: &str, seconds: u64, if_free: bool) -> Asked {
        let mut devices = self.lock();
        let device = devices.entry(key.to_string()).or_default();
        device.touch();
        let before = device.held().map(|h| (h.holder == holder, h.since_ms));
        let mine = before.and_then(|(mine, since_ms)| mine.then_some(since_ms));
        let theirs = before.is_some() && mine.is_none();
        let refused = (seconds > 0 && mine.is_none() && device.ending > 0).then_some(ENDING);
        let changed = if seconds == 0 {
            if mine.is_some() {
                device.hold = None;
            }
            mine.is_some()
        } else if refused.is_some() || (theirs && if_free) {
            false
        } else {
            device.hold = Some(Hold {
                holder: holder.to_string(),
                since_ms: mine.unwrap_or_else(now_ms),
                until: Instant::now() + Duration::from_secs(seconds.min(MAX_SECONDS)),
            });
            mine.is_none()
        };
        let over = self.turns.fetch_add(u64::from(changed), Ordering::Relaxed);
        if changed && seconds > 0 {
            let by_others = match &device.taken {
                Some(last) if last.holder == holder => last.by_others,
                Some(last) => last.turn,
                None => 0,
            };
            device.taken = Some(Taken {
                holder: holder.to_string(),
                turn: over + 1,
                by_others,
            });
            device.ran_out = None;
        }
        let control = device.held().map(|h| h.told(Some(holder)));
        tidy(&mut devices, key, self.hold());
        Asked {
            control,
            changed,
            over,
            refused,
        }
    }

    /// Wait until no act is under way, 5 seconds at most.
    pub async fn acts_end(&self, key: &str) {
        let _ = tokio::time::timeout(ACT_ENDS_WITHIN, self.no_act(key)).await;
    }

    async fn no_act(&self, key: &str) {
        loop {
            // Listening before looking: an act that ends in between is heard.
            let mut ended = std::pin::pin!(self.act_ended.notified());
            ended.as_mut().enable();
            if self.lock().get(key).is_none_or(|s| s.acts == 0) {
                return;
            }
            ended.await;
        }
    }

    /// Take out what ended without a word, and tell what it was: `control`, with
    /// the turn that ended, or a chat's `use`.
    pub fn lapse(&self) -> Vec<(String, &'static str, Option<u64>)> {
        let mut lapsed = Vec::new();
        let mut devices = self.lock();
        for (key, device) in devices.iter_mut() {
            device.end_what_ran_out(&self.turns);
            if let Some(over) = device.ran_out.take() {
                lapsed.push((key.clone(), "control", Some(over)));
            }
            if device.acts == 0 && device.in_use.is_some() && device.used(self.hold()).is_none() {
                device.in_use = None;
                lapsed.push((key.clone(), "use", None));
            }
        }
        devices.retain(|_, d| d.acts > 0 || d.in_use.is_some() || d.is_known());
        lapsed
    }

    /// The device was deleted.
    pub fn forget(&self, key: &str) {
        self.lock().remove(key);
        self.starts().remove(key);
    }
}

fn may(device: Option<&Device>, caller: Caller<'_>) -> Result<(), String> {
    match device.and_then(Device::held) {
        Some(hold) if !caller.is(&hold.holder) => Err(BUSY.into()),
        _ => Ok(()),
    }
}

/// `certain`: it is known that the caller is of another chat.
fn in_use(by: &InUse, hold: Duration, certain: bool) -> String {
    let minutes = (now_ms() - by.last_ms) / 60_000;
    let when = match minutes {
        ..=0 => "just now".to_string(),
        1 => "a minute ago".to_string(),
        n => format!("{n} minutes ago"),
    };
    if !certain {
        return format!(
            "in use: {} works on this device (last {when}), and whether you are part of it \
             couldn't be looked up: session::get gave no answer. Try again in a minute, or take \
             another one from this worker's devices::list",
            by.chat.called()
        );
    }
    format!(
        "in use: {} works on this device (last {when}). Take another one from this worker's \
         devices::list, or wait: it is free when that chat did nothing there for {} minutes",
        by.chat.called(),
        hold.as_secs() / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "default/U1";
    const HOLD: Duration = Duration::from_secs(10 * 60);

    fn controls() -> Arc<Controls> {
        Controls::new(|| HOLD)
    }

    use Doing::{Looking, Using};

    fn person(holder: &str) -> Caller<'_> {
        Caller {
            chat: None,
            holder: Some(holder),
        }
    }

    fn chat(id: &str) -> Chat {
        Chat {
            id: id.into(),
            name: Some(format!("Chat {id}")),
            certain: true,
        }
    }

    fn agent(chat: &Chat) -> Caller<'_> {
        Caller {
            chat: Some(chat),
            // An agent that learned the word is still an agent.
            holder: Some("a"),
        }
    }

    /// Nobody renewed control.
    fn run_out(c: &Controls) {
        c.lock().get_mut(KEY).unwrap().hold.as_mut().unwrap().until = Instant::now();
    }

    #[test]
    fn only_the_holder_acts_until_control_is_given_back() {
        let one = chat("1");
        let c = controls();
        assert!(c.begin(KEY, agent(&one), Using).is_ok());
        let asked = c.ask(KEY, "a", 30, false);
        assert!(asked.changed && asked.control.unwrap().yours);

        assert!(c.begin(KEY, agent(&one), Using).is_err());
        assert!(c.begin(KEY, person("b"), Using).is_err());
        assert!(c.begin(KEY, person("a"), Using).is_ok());
        // Another device is not theirs.
        assert!(c.begin("default/U2", agent(&one), Using).is_ok());

        // Somebody else can't give it back.
        assert!(!c.ask(KEY, "b", 0, false).changed);
        assert!(c.begin(KEY, agent(&one), Using).is_err());
        let given = c.ask(KEY, "a", 0, false);
        assert!(given.changed && given.control.is_none());
        assert!(c.begin(KEY, agent(&one), Using).is_ok());
        assert!(
            !c.lock().contains_key(KEY),
            "nothing is kept of a free device"
        );
    }

    #[test]
    fn a_touch_takes_control_from_nobody() {
        let c = controls();
        assert!(c.ask(KEY, "a", 30, true).changed);
        assert!(!c.ask(KEY, "a", 30, true).changed);
        let theirs = c.ask(KEY, "b", 30, true);
        assert!(!theirs.changed && !theirs.control.unwrap().yours);
        // Pressing the button does.
        assert!(c.ask(KEY, "b", 30, false).changed);
        assert!(c.may(KEY, person("a")).is_err());
    }

    #[test]
    fn control_ends_by_itself_and_that_is_told_once() {
        let one = chat("1");
        let c = controls();
        c.ask(KEY, "a", 30, false);
        assert!(c.lapse().is_empty());
        run_out(&c);
        assert!(c.may(KEY, agent(&one)).is_ok());
        assert!(c.told(KEY, Some("a")).is_none());
        assert_eq!(c.lapse(), [(KEY.to_string(), "control", Some(1))]);
        assert!(c.lapse().is_empty());
    }

    #[test]
    fn a_hold_is_never_longer_than_a_minute() {
        let c = controls();
        let told = c.ask(KEY, "a", 86_400, false).control.unwrap();
        assert!(told.until_ms - now_ms() <= 60_000, "{told:?}");
    }

    #[tokio::test]
    async fn taking_control_waits_for_the_act_under_way() {
        let one = chat("1");
        let c = controls();
        let act = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(act.check().is_ok());
        c.ask(KEY, "a", 30, false);
        assert!(act.check().is_err());
        let taking = tokio::spawn({
            let c = c.clone();
            async move { c.acts_end(KEY).await }
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert!(!taking.is_finished());
        drop(act);
        tokio::time::timeout(Duration::from_secs(1), taking)
            .await
            .expect("it hears the act end")
            .unwrap();
    }

    #[test]
    fn an_act_from_before_a_takeover_never_goes_on() {
        let one = chat("1");
        let c = controls();
        let agents = c.begin(KEY, agent(&one), Using).unwrap();
        let scripts = c.begin(KEY, person("b"), Using).unwrap();
        let own = c.begin(KEY, person("a"), Using).unwrap();
        // What happens on another device stops nothing here.
        c.ask("default/U2", "b", 30, false);
        assert!(agents.check().is_ok());

        c.ask(KEY, "a", 30, false);
        c.ask(KEY, "a", 0, false);
        assert_eq!(agents.check().unwrap_err(), STOPPED);
        assert_eq!(scripts.ends_it().unwrap_err(), STOPPED);
        // Nobody else was there, however often they took it.
        c.ask(KEY, "a", 30, false);
        assert!(own.check().is_ok());
        run_out(&c);
        assert!(agents.check().is_err());

        // It is free again for what begins now.
        let next = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(next.check().is_ok());
        c.ask(KEY, "b", 30, false);
        c.ask(KEY, "b", 0, false);
        assert!(next.check().is_err() && own.check().is_err());
    }

    #[test]
    fn a_video_touch_belongs_to_one_unbroken_hold() {
        let c = controls();
        let window = person("viewer");
        let asked = c.ask(KEY, "viewer", 30, false);
        let down = c.begin(KEY, window, Using).unwrap();
        assert_eq!(down.held_turn(), Some(asked.over + 1));
        c.ask("default/U2", "another", 30, false);
        c.ask(KEY, "viewer", 30, false);
        let moving = c.begin(KEY, window, Using).unwrap();
        assert!(moving.turn() > down.turn());
        assert_eq!(moving.held_turn(), down.held_turn());
        c.ask(KEY, "viewer", 0, false);
        assert_eq!(down.held_turn(), None);
        c.ask(KEY, "viewer", 30, false);
        assert_eq!(moving.held_turn(), None);
    }

    #[test]
    fn what_begins_after_control_ended_is_of_a_later_turn() {
        let one = chat("1");
        let c = controls();
        c.ask(KEY, "a", 30, false);
        let held = c.begin(KEY, person("a"), Using).unwrap();
        let given = c.ask(KEY, "a", 0, false);
        let next = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(held.turn() <= given.over && given.over < next.turn());
        drop((held, next));

        // Also before anybody noticed that it ran out.
        c.ask(KEY, "a", 30, false);
        let held = c.begin(KEY, person("a"), Using).unwrap().turn();
        run_out(&c);
        let next = c.begin(KEY, agent(&one), Using).unwrap().turn();
        let over = c.lapse()[0].2.unwrap();
        assert!(held <= over && over < next);
    }

    #[tokio::test(start_paused = true)]
    async fn an_act_that_hangs_keeps_nobody_out() {
        let one = chat("1");
        let c = controls();
        let _hangs = c.begin(KEY, agent(&one), Using).unwrap();
        let began = tokio::time::Instant::now();
        c.ask(KEY, "a", 30, false);
        c.acts_end(KEY).await;
        assert!(began.elapsed() >= ACT_ENDS_WITHIN);
        assert!(began.elapsed() < ACT_ENDS_WITHIN * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_chat_waits_until_the_first_is_done_there() {
        let c = controls();
        let (one, two) = (chat("1"), chat("2"));
        assert!(c.begin(KEY, agent(&one), Using).unwrap().did());
        assert!(!c.begin(KEY, agent(&one), Using).unwrap().did());
        let error = c.begin(KEY, agent(&two), Using).err().unwrap();
        assert!(error.starts_with("in use: the chat 'Chat 1'"), "{error}");
        assert_eq!(c.user(KEY).unwrap().chat, one);
        // It may look, which makes the device neither its own nor the other's.
        assert!(!c.begin(KEY, agent(&two), Looking).unwrap().did());
        // A person never waits for an agent.
        assert!(c.begin(KEY, person("a"), Using).is_ok());

        // The first goes on, so the time counts from there.
        tokio::time::advance(HOLD - Duration::from_secs(1)).await;
        let long = c.begin(KEY, agent(&one), Using).unwrap();
        tokio::time::advance(Duration::from_secs(120)).await;
        drop(long);
        tokio::time::advance(HOLD - Duration::from_secs(1)).await;
        assert!(c.begin(KEY, agent(&two), Using).is_err());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(c.user(KEY).is_none());
        assert_eq!(c.lapse(), [(KEY.to_string(), "use", None)]);
        assert!(c.begin(KEY, agent(&two), Using).unwrap().did());
    }

    #[test]
    fn with_the_hold_off_no_chat_waits_for_another() {
        let c = Controls::new(|| Duration::ZERO);
        let (one, two) = (chat("1"), chat("2"));
        // Nobody is told that a chat began either.
        let first = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(!first.did());
        assert!(c.begin(KEY, agent(&two), Using).is_ok());
        assert!(c.user(KEY).is_none());
    }

    #[test]
    fn an_act_that_came_to_nothing_keeps_nobody_waiting() {
        let c = controls();
        let (one, two) = (chat("1"), chat("2"));
        let start = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(c.begin(KEY, agent(&two), Using).is_err(), "while it tries");
        // Refused for lack of memory, say.
        drop(start);
        assert!(c.begin(KEY, agent(&two), Using).is_ok());
    }

    #[test]
    fn one_failed_act_takes_nothing_from_the_others_of_its_chat() {
        let c = controls();
        let (one, two) = (chat("1"), chat("2"));
        let fails = c.begin(KEY, agent(&one), Using).unwrap();
        let works = c.begin(KEY, agent(&one), Using).unwrap();
        drop(fails);
        assert!(c.begin(KEY, agent(&two), Using).is_err(), "one goes on");
        assert!(works.did(), "viewers hear of it now");
        drop(works);
        assert!(c.begin(KEY, agent(&two), Using).is_err());
        drop(c.begin(KEY, agent(&one), Using).unwrap());
        assert!(c.begin(KEY, agent(&two), Using).is_err());
    }

    #[test]
    fn a_night_asleep_frees_a_device() {
        let c = controls();
        let (one, two) = (chat("1"), chat("2"));
        c.begin(KEY, agent(&one), Using).unwrap().did();
        // The other clock stood still meanwhile.
        c.lock()
            .get_mut(KEY)
            .unwrap()
            .in_use
            .as_mut()
            .unwrap()
            .last_ms -= 8 * 3_600_000;
        assert!(c.user(KEY).is_none());
        assert!(c.begin(KEY, agent(&two), Using).is_ok());
    }

    #[test]
    fn nobody_begins_on_a_device_that_ends() {
        let c = controls();
        let one = chat("1");
        let ends = c.begin(KEY, person("a"), Using).unwrap();
        ends.ends_it().unwrap();
        let error = c.begin(KEY, agent(&one), Using).err().unwrap();
        assert_eq!(error, ENDING);
        drop(ends);
        assert!(c.begin(KEY, agent(&one), Using).is_ok());
    }

    #[test]
    fn nobody_takes_control_of_a_device_that_ends() {
        let c = controls();
        c.ask(KEY, "a", 30, false);
        let _hangs = c.begin(KEY, person("a"), Looking).unwrap();
        let ends = c.begin(KEY, person("a"), Using).unwrap();
        ends.ends_it().unwrap();
        let asked = c.ask(KEY, "b", 30, false);
        assert_eq!((asked.changed, asked.refused), (false, Some(ENDING)));
        // Whoever has it keeps it and may give it back.
        let renewed = c.ask(KEY, "a", 30, true);
        assert!(renewed.refused.is_none() && renewed.control.unwrap().yours);
        assert!(c.ask(KEY, "a", 0, false).changed);
        assert!(c.ask(KEY, "a", 30, false).refused.is_some());
        drop(ends);
        // Also while another act hangs.
        assert!(c.ask(KEY, "b", 30, false).changed);
    }

    #[tokio::test(start_paused = true)]
    async fn what_starts_has_not_taken_its_memory_yet() {
        let c = controls();
        c.started(KEY, true);
        c.started("default/U2", false);
        assert_eq!(c.starting(), 2);
        c.ended(KEY);
        assert_eq!(c.starting(), 1);
        tokio::time::advance(SETTLES_WITHIN).await;
        assert_eq!(c.starting(), 0);
    }

    #[test]
    fn a_session_nobody_knows_waits_too_and_keeps_none_waiting() {
        let c = controls();
        let (one, unknown) = (chat("1"), Chat::unknown("s-9".into()));
        assert!(!c.begin(KEY, agent(&unknown), Using).unwrap().did());
        assert!(c.begin(KEY, agent(&one), Using).unwrap().did());
        let error = c.begin(KEY, agent(&unknown), Using).err().unwrap();
        assert!(error.contains("couldn't be looked up"), "{error}");
        assert!(c.begin(KEY, agent(&unknown), Looking).is_ok());
        // The chat itself needs no lookup.
        let itself = Chat::unknown("1".into());
        assert!(c.begin(KEY, agent(&itself), Using).is_ok());
        assert_eq!(c.user(KEY).unwrap().chat, one);
        // It is an agent all the same.
        c.ask(KEY, "a", 30, false);
        assert!(c.begin(KEY, agent(&unknown), Using).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn whoever_comes_back_in_time_keeps_the_device() {
        let c = controls();
        let (one, limit) = (chat("1"), Duration::from_secs(60));
        c.started(KEY, true);
        tokio::time::advance(limit).await;
        assert_eq!(c.unused(limit), [KEY]);
        // Between the look and the shutdown,
        drop(c.begin(KEY, agent(&one), Using).unwrap());
        assert!(c.begin_giving_up(KEY, limit).is_none());
        // and while the shutdown waits for its turn.
        tokio::time::advance(limit).await;
        let giving_up = c.begin_giving_up(KEY, limit).unwrap();
        assert!(giving_up.check().is_ok());
        let back = c.begin(KEY, agent(&one), Using).unwrap();
        assert!(giving_up.check().is_err());
        // Also when that is over already, or was only a look.
        tokio::time::advance(Duration::from_millis(1)).await;
        drop(back);
        assert!(giving_up.ends_it().is_err());
        drop(giving_up);
        tokio::time::advance(limit).await;
        let giving_up = c.begin_giving_up(KEY, limit).unwrap();
        c.seen(KEY);
        assert!(giving_up.ends_it().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn only_what_an_agent_started_and_nobody_uses_is_given_up() {
        let c = controls();
        let one = chat("1");
        let limit = Duration::from_secs(30 * 60);
        c.started(KEY, true);
        c.started("default/persons", false);
        tokio::time::advance(limit - Duration::from_secs(1)).await;
        c.seen(KEY);
        tokio::time::advance(limit - Duration::from_secs(1)).await;
        assert!(c.unused(limit).is_empty(), "somebody watched");
        let act = c.begin(KEY, agent(&one), Looking).unwrap();
        tokio::time::advance(limit).await;
        assert!(c.unused(limit).is_empty(), "something is under way");
        drop(act);
        tokio::time::advance(limit).await;
        assert_eq!(c.unused(limit), [KEY]);

        c.give_up(KEY, limit);
        c.ended(KEY);
        assert!(c.unused(Duration::ZERO).is_empty());
        assert!(c.given_up(KEY).unwrap().contains("for 30 minutes"));
        c.started(KEY, false);
        assert!(c.given_up(KEY).is_none());
        assert!(c.lock().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_somebody_controls_is_not_given_up() {
        let c = controls();
        c.started(KEY, true);
        tokio::time::advance(Duration::from_secs(3_600)).await;
        c.ask(KEY, "a", 30, false);
        assert!(c.unused(Duration::ZERO).is_empty());
    }
}
