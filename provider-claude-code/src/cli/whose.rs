//! Whose a conversation is: this worker's, or another agent's by now.
//!
//! A chat goes to another agent with a release (`release.rs`). The person can
//! also hand it over while this worker is away (`harness::switch { anyway }`):
//! then nobody tells it, and what it still has of the chat is over all the same.
//!
//! - Nothing is written into a conversation that is not known to be this
//!   worker's ([`Whose`]): not at its start, nor from when it lost the engine,
//!   until session-manager says who runs the chat. A write waits for that.
//! - One that is another agent's is let go of, as a release that moves it does
//!   ([`Worker::let_go_of`]). So is one that left and came back meanwhile: the
//!   chat's metadata, and each turn, say when it was last handed over.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use iii_sdk::runtime::IIIConnectionState;
use serde_json::{Value, json};
use tokio::sync::{OwnedMutexGuard, Semaphore};

use crate::cli::bg;
use crate::cli::chat::CallError;
use crate::cli::config::{Config, NAME, NS};
use crate::cli::sess::{CardAnswer, Left, Sess};
use crate::cli::util::sleep_ms;
use crate::cli::worker::Worker;

/// What a call writes into a conversation, or opens in it.
const WRITES: [&str; 8] = [
    "session::append",
    "session::update-message",
    "session::set-status",
    crate::cli::in_use::PATCH_META_FN,
    "harness::send",
    "harness::ask::open",
    crate::cli::permit::RELAY_FN,
    "harness::agent-named",
];
const GET_FN: &str = "session::get";
/// How often the connection is looked at: well below the time the SDK waits
/// before it connects again.
const LOOK: Duration = Duration::from_millis(200);
const ASK_AGAIN: Duration = Duration::from_secs(2);
/// How long the start waits to hear whose the conversations are. Every turn waits
/// for the start, and the harness gives a turn up after 10 seconds, so that one
/// conversation nobody answers for must not hold up the others: it is asked about
/// on, and picked up once that is known.
const START_WAIT: Duration = Duration::from_secs(3);
/// How many are asked about at a time.
const ASKS: usize = 16;
const STOPS: usize = 3;
const STOP_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Whose {
    #[default]
    Ours,
    /// It may have gone to another agent since.
    Unknown,
    /// Another agent's, or on its way there: nothing of this one's is for it.
    Another,
}

/// When the chat with the metadata `meta` was last handed over, if that was to
/// Claude Code.
fn came_at(meta: &Value) -> Option<i64> {
    let past = meta["metadata"]["earlier_harnesses"].as_array()?;
    let last = past.last().filter(|last| last["to"] == NS)?;
    last["until"].as_i64()
}

/// The conversation goes to another agent, or went: what was this one's is over.
pub(crate) fn leave(s: &mut Sess) {
    s.start_over();
    s.launch = None;
    s.instructions = None;
    // The harness forgets the account with the move.
    s.in_use = Default::default();
    s.due.clear();
    s.failed_relays.clear();
    s.whose = Whose::Another;
}

impl Worker {
    pub(crate) fn is_ours(&self, id: &str) -> bool {
        self.with(id, |s| s.whose).unwrap_or_default() == Whose::Ours
    }

    pub(crate) fn is_anothers(&self, id: &str) -> bool {
        self.with(id, |s| s.whose) == Some(Whose::Another)
    }

    /// Whether the engine is there. A call made while it is not goes out once it
    /// is back, before anybody could ask whose the chat is then.
    fn online(&self) -> bool {
        cfg!(test) || self.iii.get_connection_state() == IIIConnectionState::Connected
    }

    /// Waits, `limit_ms` at most, until `payload` may go to `function_id`. An
    /// error when it writes into a conversation that is another agent's, or that
    /// nobody could say is this one's.
    pub(crate) async fn may_write(
        &self,
        function_id: &str,
        payload: &Value,
        limit_ms: u64,
    ) -> Result<(), CallError> {
        let id = payload["session_id"].as_str();
        let Some(id) = id.filter(|_| WRITES.contains(&function_id)) else {
            return Ok(());
        };
        let until = Instant::now() + Duration::from_millis(limit_ms);
        while !(self.is_ours(id) && self.online()) {
            if self.is_anothers(id) || Instant::now() >= until {
                return Err(CallError::withheld(function_id));
            }
            sleep_ms(50).await;
        }
        Ok(())
    }

    /// [`Self::may_write`] for a call nobody waits for: now or not at all.
    pub(crate) fn may_write_now(&self, function_id: &str, payload: &Value) -> bool {
        let id = payload["session_id"].as_str();
        id.is_none_or(|id| !WRITES.contains(&function_id) || self.is_ours(id))
    }

    /// Any conversation may have gone to another agent from now on.
    pub(crate) fn doubt_owners(&self) {
        self.doubts.fetch_add(1, Ordering::SeqCst);
        for s in self.world().sessions.values_mut() {
            if s.parent.is_none() && s.whose == Whose::Ours {
                s.whose = Whose::Unknown;
            }
        }
    }

    /// Asks whose each conversation in doubt is, and lets go of what is over.
    /// Whether all are known now.
    pub(crate) async fn ask_owners(self: &Arc<Self>) -> bool {
        let doubts = self.doubts.load(Ordering::SeqCst);
        let unknown: Vec<String> = {
            let w = self.world();
            let all = w.sessions.values();
            all.filter(|s| s.whose == Whose::Unknown)
                .map(|s| s.session_id.clone())
                .collect()
        };
        let room = &Semaphore::new(ASKS);
        let asks = unknown.iter().map(|id| async move {
            let _room = room.acquire().await;
            self.ask_owner(id, doubts).await
        });
        let known = futures::future::join_all(asks).await;
        known.into_iter().all(|known| known)
    }

    fn any_in_doubt(&self) -> bool {
        let w = self.world();
        w.sessions.values().any(|s| s.whose == Whose::Unknown)
    }

    async fn ask_owner(self: &Arc<Self>, id: &str, doubts: u64) -> bool {
        let chat = self.call(GET_FN, json!({ "session_id": id }), 5_000).await;
        let meta = match &chat {
            Ok(chat) => &chat["meta"],
            Err(error) => {
                tracing::debug!(session = %id, %error, "whose the conversation is was not said; nothing is written into it meanwhile");
                return false;
            }
        };
        // A turn came meanwhile, which knows better.
        if self.with(id, |s| s.whose) != Some(Whose::Unknown) {
            return true;
        }
        // None named: a chat from before harnesses, or a deleted one.
        let harness = meta["harness"].as_str().unwrap_or_default();
        let whose = match harness.is_empty() || harness == NS {
            true => Whose::Ours,
            false => Whose::Another,
        };
        let came = came_at(meta);
        let over = self.with(id, |s| {
            whose == Whose::Another || came.is_some() && came != s.handed_over_at
        });
        if over == Some(true) {
            tracing::info!(session = %id, %harness, "the conversation went to another agent while this worker was away: it lets go of it");
            if let Err(error) = self.let_go_of(id).await {
                tracing::warn!(session = %id, %error, "letting go of the conversation failed; tried again");
                self.with(id, |s| s.whose = Whose::Unknown);
                return false;
            }
        }
        // The engine may have gone away again since. A turn that came meanwhile
        // made it this worker's, and that stands.
        let known = self.doubts.load(Ordering::SeqCst) == doubts;
        self.with(id, |s| {
            if whose == Whose::Ours || s.whose == Whose::Unknown {
                s.whose = if known { whose } else { Whose::Unknown };
            }
            s.handed_over_at = s.handed_over_at.max(came);
        });
        known
    }

    /// Lets go of a conversation that went to another agent without a release:
    /// nothing of its session, nor of what was always allowed in it, counts any
    /// more, whatever Claude Code does just now. That is stopped behind it, and
    /// nothing is deleted.
    pub(crate) async fn let_go_of(self: &Arc<Self>, id: &str) -> Result<(), String> {
        // The conversation's standing rules end when it leaves.
        self.end_rules(id)?;
        let config = self.claude_config(id);
        let children = self.with(id, |s| s.children.clone()).unwrap_or_default();
        let gone = self.with(id, |s| {
            // A session the Chat only followed belongs to the terminal.
            let bg = s.bg.clone().filter(|_| !s.outside);
            let asks = std::mem::take(&mut s.asks);
            leave(s);
            if let Some(bg) = &bg {
                let session = Left {
                    folder: config.config_dir.clone(),
                    bg: bg.clone(),
                };
                s.left.retain(|left| *left != session);
                s.left.push(session);
            }
            (bg, asks)
        });
        self.set_pane(id, None);
        if let Err(error) = self.save_now().await {
            tracing::warn!(session = %id, %error, "that the conversation is over here is not on disk yet; the next start asks again");
        }
        let Some((bg, asks)) = gone else {
            return Ok(());
        };
        for (_, mut card) in asks {
            if let Some(tx) = card.tx.take() {
                let _ = tx.send(Some(CardAnswer {
                    cancelled: true,
                    gone: true,
                    ..Default::default()
                }));
            }
        }
        // Not while something of before still starts: that has it.
        let launching = self.with(id, |s| s.launching.clone());
        let launching = launching.and_then(|lock| lock.try_lock_owned().ok());
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            if let Some(bg) = bg {
                me.stop_left(&id, &config, &bg, launching).await;
            }
            // Their own conversations no longer read as working.
            for (_, child) in children {
                if me.with(&child, |c| c.ready && !c.done) == Some(true) {
                    let why = "the conversation went to another agent";
                    me.end_stopped_child(&child, None, why).await;
                }
            }
        });
        Ok(())
    }

    /// Stops the background session of a conversation that is over here.
    /// `launching`: held until that was tried once, so that a new one starts
    /// behind it.
    async fn stop_left(
        &self,
        id: &str,
        config: &Config,
        bg: &str,
        launching: Option<OwnedMutexGuard<()>>,
    ) {
        let mut launching = launching;
        for attempt in 1..=STOPS {
            if matches!(bg::find_strict(config, bg).await, Ok(None)) {
                return;
            }
            match bg::stop(config, bg).await {
                Ok(()) => return,
                Err(error) => {
                    tracing::warn!(session = %id, %bg, attempt, %error, "a background session whose conversation went to another agent still runs");
                }
            }
            launching.take();
            if attempt < STOPS {
                tokio::time::sleep(STOP_AGAIN).await;
            }
        }
        self.tell_left(id, config, bg).await;
    }

    /// Says in the chat, whoever runs it now, that its old session could not be
    /// stopped: the one thing of this worker's that is still for the person there.
    async fn tell_left(&self, id: &str, config: &Config, bg: &str) {
        let stop = crate::cli::folder::stop_command(config.config_dir_env.as_deref(), bg);
        let message = format!(
            "{NAME} did not stop when this chat went to another agent, and may still work in the folder. To stop it: {stop}"
        );
        let payload = json!({
            "session_id": id,
            // One entry, however often it is sent.
            "entry_id": format!("cc_n_left_{bg}"),
            "custom": {
                "custom_type": "notice",
                "data": { "reason": "info", "message": message, "tone": "warn" },
            },
        });
        for _ in 0..STOPS {
            match self
                .call_anyway("session::append", payload.clone(), 10_000)
                .await
            {
                Ok(_) => return,
                Err(error) => {
                    tracing::warn!(session = %id, %bg, %error, "that the old session still runs could not be said in the chat");
                }
            }
            tokio::time::sleep(STOP_AGAIN).await;
        }
    }

    /// At the start, before anything is picked up or written: asks whose the
    /// conversations are, on for good, and waits a moment for it.
    pub(crate) async fn settle_owners(self: &Arc<Self>) {
        self.doubt_owners();
        self.spawn_owner_loops();
        let until = Instant::now() + START_WAIT;
        while self.any_in_doubt() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The conversations the start could not pick up, as nobody had said whose
    /// they are: each once that is known. A turn that came meanwhile did it.
    pub(crate) fn pick_up_later(self: &Arc<Self>) {
        let late: Vec<String> = {
            let w = self.world();
            let all = w.sessions.values().filter(|s| s.whose == Whose::Unknown);
            all.map(|s| s.session_id.clone()).collect()
        };
        if !late.is_empty() {
            tracing::warn!(
                conversations = late.len(),
                "nobody said yet whose some conversations are: nothing is written into them until then"
            );
        }
        for id in late {
            let me = self.clone();
            tokio::spawn(async move {
                while me.with(&id, |s| s.whose) == Some(Whose::Unknown) {
                    tokio::time::sleep(LOOK).await;
                }
                if me.is_ours(&id) {
                    me.resume_turns_of(Some(&id)).await;
                    me.finish_switches_of(Some(&id)).await;
                }
            });
        }
    }

    pub(crate) fn spawn_owner_loops(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                if !me.online() {
                    me.doubt_owners();
                }
                tokio::time::sleep(LOOK).await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let wait = match me.online() && !me.ask_owners().await {
                    true => ASK_AGAIN,
                    false => LOOK,
                };
                tokio::time::sleep(wait).await;
            }
        });
    }
}

#[cfg(test)]
#[path = "whose_tests.rs"]
mod tests;
