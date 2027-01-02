//! The card of a message another Claude Code session sent, which Claude Code
//! holds until the person reviews it (held-messages §1.3): when the
//! terminal's dialog shows it opens, the person's choice is given in that
//! dialog, and it closes when the dialog goes any other way.
//!
//! Claude Code goes on working while the dialog shows, so the turn that runs
//! is not the card's to end, and Escape, which would stop it, would decline
//! the message instead: a Stop meanwhile stops Claude at its next tool call
//! (`Worker::gate`).
//!
//! Two messages may read the same, one after the other. What Claude Code
//! writes in its transcript tells a delivered or dropped one from the next;
//! a declined one it does not write.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::bg;
use crate::cli::cards::{WITHDRAW_HOOK_GONE, WITHDRAW_IN_TERMINAL};
use crate::cli::held::{self, Choice, Dialog, HEADER, MSG_PREFIX, Release, Sender};
use crate::cli::inbox::Over;
use crate::cli::owner::{DOWN, DRAW_MS, UP};
use crate::cli::pane::{self, Pane};
use crate::cli::peer::{Address, Given, How, keep_given};
use crate::cli::permit::{RELAY_FN, relayed};
use crate::cli::sess::{Due, Sess};
use crate::cli::util::{now_ms, random_hex, sleep_ms};
use crate::cli::worker::Worker;

/// The withdrawal of a card nobody answered in time.
const WITHDRAW_EXPIRED: &str = "expired";
/// How long Claude Code may take to let a message through once the setting
/// for every conversation accepts them (1.1 s measured, 2.1.357).
const SETTING_MS: u64 = if cfg!(test) { 600 } else { 3_000 };
/// How long after its dialog went Claude Code may take to say why.
const SAID_MS: u64 = if cfg!(test) { 400 } else { 2_500 };
/// How long Claude Code may take to close the dialog it got an answer in.
const TAKEN_MS: u64 = if cfg!(test) { 1_500 } else { 6_000 };
/// How long an answered dialog that reads the same may still be the one
/// answered: past it, Claude Code is asked which it is ([`taken`]). A new
/// dialog takes no key in its first 100 to 150 ms (2.1.357).
const SAME_MS: u64 = if cfg!(test) { 300 } else { 1_200 };
/// How often a conversation whose terminal went asks whether its session
/// still runs, in looks.
const ADRIFT_LOOKS: u32 = 10;

/// Where a held message's card is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Its dialog showed; the card is on its way.
    #[default]
    Opening,
    /// It waits for the person.
    Open,
    /// Their choice is being given in the terminal.
    Answering,
    /// It could not be; Try again gives it.
    Failed,
    /// Its dialog went; what became of it is being read.
    Closing,
    /// No card of its own: the dialog is left to the terminal cards
    /// (`permit.rs`).
    Left,
}

/// What a choice keeps for later messages (the conversation's rule, the
/// setting), as far as it got. Written, it is never written again: only the
/// message is left to deliver, and what the person took back since stays so.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    /// Nothing of it is.
    #[default]
    Due,
    /// It is being written: over these settings files.
    Writing(Over),
    /// It is, or was and the person took it back.
    Done,
}

/// What Claude Code's transcript said became of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    Delivered(Release),
    Expired,
    /// Let through, and dropped by Claude Code all the same.
    Dropped,
}

/// The held message whose dialog the terminal shows, and its card.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Held {
    pub question: String,
    pub dialog: Dialog,
    pub sender: Sender,
    #[serde(default)]
    pub request: Value,
    /// The turn the card is in: the apps show it open while that is the
    /// conversation's last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    /// That turn is only the card's (opened for it, or its answer's), so a
    /// message declined ends it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_turn: bool,
    /// When its dialog was first seen.
    pub asked_ms: u64,
    #[serde(default)]
    pub phase: Phase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<Choice>,
    #[serde(default)]
    pub grant: Grant,
    /// The conversation's rule delivers it: it has no card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_rule: bool,
    /// Keys were pressed for it, which may not all be taken yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyed: bool,
    /// An Enter was, and what came of it is not known.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub entered: bool,
    /// Looks in a row that did not find its dialog.
    #[serde(skip)]
    pub missed: u32,
    /// Its line in the transcript is read once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fate: Option<Fate>,
    /// The message has its entry in the conversation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
    /// The terminal it was last seen in.
    #[serde(skip)]
    pub pane: usize,
}

impl Held {
    fn new(dialog: Dialog, asked_ms: u64, pane: usize) -> Self {
        Self {
            question: format!("{MSG_PREFIX}{}", random_hex(8)),
            sender: Sender::unknown(dialog.claimed.as_deref()),
            dialog,
            request: Value::Null,
            turn: None,
            own_turn: false,
            asked_ms,
            phase: Phase::Opening,
            choice: None,
            grant: Grant::Due,
            by_rule: false,
            keyed: false,
            entered: false,
            missed: 0,
            fate: None,
            told: false,
            pane,
        }
    }

    /// Whether it is this one's dialog: [`Phase::Left`] is not.
    pub fn waits(&self) -> bool {
        self.phase != Phase::Left
    }

    /// The card's id, when it has one.
    pub fn card(&self) -> Option<String> {
        (!self.by_rule && self.waits()).then(|| self.question.clone())
    }

    /// Who let it through.
    pub fn how(&self) -> How {
        match self.fate {
            _ if self.by_rule => How::Rule,
            _ if self.choice.is_some() => How::Person,
            Some(Fate::Delivered(Release::Setting)) => How::Setting,
            Some(Fate::Delivered(Release::Other)) => How::Direct,
            _ => How::Person,
        }
    }

    /// The choice of the card the words of `message` name, and nothing else.
    /// Under the card's header: a label alone may be the person's word to
    /// Claude.
    fn named(&self, message: &Value) -> Option<Choice> {
        if self.phase != Phase::Open {
            return None;
        }
        let words = crate::cli::background::text_of(match message {
            Value::Object(o) => o.get("content").unwrap_or(message),
            _ => message,
        });
        let label = words.trim().strip_prefix(HEADER)?.strip_prefix(':')?;
        let label = crate::cli::ask::option_named(&self.request["questions"][0], label)?;
        Choice::of(&self.request, &label)
    }
}

/// A Stop Claude Code has not got ([`Sess::stop_owed`]): for the turn of its
/// own that ran when it came. A turn's end in the Chat is not that one's:
/// Claude goes on behind it until its next tool call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Owed {
    /// The prompt that turn answers, where it is known.
    #[serde(default)]
    prompt: Option<String>,
    /// The Chat's turn that was stopped.
    #[serde(default)]
    pub turn: Option<String>,
    at: u64,
    /// Looks in a row that found the dialog gone and Claude at work.
    #[serde(skip)]
    looks: u32,
}

impl Owed {
    /// A Stop for what runs in `s` now.
    pub fn now(s: &Sess) -> Self {
        Self {
            prompt: s.prompt.as_ref().map(|(prompt, _)| prompt.clone()),
            turn: s.turn_id(),
            at: now_ms(),
            looks: 0,
        }
    }

    /// Whether the tool call `event` (a hook's) is of the turn that was
    /// stopped: Claude Code gives each its prompt, a sub-agent's too
    /// (2.1.357). None when either is not known.
    pub fn is_for(&self, event: &Value) -> Option<bool> {
        Some(event["prompt_id"].as_str()? == self.prompt.as_deref()?)
    }
}

/// Claude Code began a turn of its own at `at`, for `prompt`. A Stop from
/// before is for no turn any more, and one that came since is for this one.
/// Said twice (a hook, then the transcript), or late, it changes nothing.
pub fn prompt_began(s: &mut Sess, prompt: &str, at: u64) {
    if let Some((last, since)) = &s.prompt
        && (last == prompt || *since > at)
    {
        return;
    }
    s.prompt = Some((prompt.to_string(), at));
    s.stop_owed.take_if(|owed| at >= owed.at);
    if let Some(owed) = &mut s.stop_owed {
        owed.prompt = Some(prompt.to_string());
    }
}

/// `entry`, a line of the main transcript: a prompt Claude Code read.
pub fn prompt_read(s: &mut Sess, entry: &Value) {
    if entry["type"] == "user"
        && let Some(prompt) = entry["turnPromptId"].as_str()
    {
        let at = entry["timestamp"]
            .as_str()
            .and_then(crate::cli::background::timestamp_ms);
        prompt_began(s, prompt, at.unwrap_or_else(now_ms));
    }
}

/// Whether a held message's dialog is up in `s`: what is typed waits behind
/// it, and Claude Code does not restart.
pub fn waits(s: &Sess) -> bool {
    s.held.as_ref().is_some_and(Held::waits)
}

/// The choice the person's `message` makes on the held message's card, when
/// that is all it says and no other card waits it could be about. An
/// agent's words never answer.
pub fn answered_by(s: &Sess, message: &Value) -> Option<(String, Choice)> {
    let held = s.held.as_ref().filter(|_| !s.delegated)?;
    s.asks.is_empty().then_some(())?;
    Some((held.question.clone(), held.named(message)?))
}

/// What a look at the terminal does.
enum Next {
    /// Not a held message, or one left to the terminal cards.
    Pass,
    /// Nothing now; the dialog is this one's.
    Wait,
    Open(Box<Held>),
    /// The card opens again below what came after it: the one to withdraw.
    Again(String, Box<Held>),
    Close(Box<Held>),
}

/// What came of a choice given in the terminal.
enum Outcome {
    /// As chosen.
    Done,
    /// The dialog went another way first: how (a relay's detail).
    Went(&'static str),
    Failed(String),
}

fn detail_of(fate: Option<Fate>) -> &'static str {
    match fate {
        Some(Fate::Delivered(_)) => held::DELIVERED,
        Some(Fate::Expired) => WITHDRAW_EXPIRED,
        Some(Fate::Dropped) => held::DROPPED,
        None => held::DECLINED,
    }
}

/// How the card of `question` went, for the harness.
fn applied(id: &str, question: &str, choice: Choice, detail: &str) -> Due {
    let payload = relayed(id, question, "applied", choice.label(), Some(detail));
    Due::new(RELAY_FN, payload)
}

/// The next step for `s`, whose terminal `pane` shows `shown` (`any`: some
/// held message, all of it readable or not).
fn next(s: &mut Sess, shown: Option<Dialog>, any: bool, pane: usize, now: u64) -> Next {
    let Some(h) = &mut s.held else {
        let Some(dialog) = shown else {
            s.held_look = None;
            // Drawn halfway, or in words this version does not know: the
            // terminal cards take it once it stays.
            return Next::Pass;
        };
        // On two looks in a row: one may catch it half drawn.
        return match s.held_look.take() {
            Some((seen, at)) if seen == dialog => {
                let held = Held::new(dialog, at, pane);
                s.held = Some(held.clone());
                Next::Open(Box::new(held))
            }
            _ => {
                s.held_look = Some((dialog, now));
                Next::Wait
            }
        };
    };
    let own = |waits: bool| if waits { Next::Wait } else { Next::Pass };
    if matches!(h.phase, Phase::Answering | Phase::Closing) {
        return own(any);
    }
    // Unreadable for a moment (a hint in place of its footer, a redraw).
    let same = shown.as_ref().map_or(any, |dialog| *dialog == h.dialog);
    if same && h.fate.is_none() {
        h.missed = 0;
        h.pane = pane;
        let moved = s
            .turn
            .as_ref()
            .filter(|t| h.phase == Phase::Open && Some(&t.id) != h.turn.as_ref());
        if moved.is_some() {
            let again = Held::new(h.dialog.clone(), h.asked_ms, pane);
            let old = std::mem::replace(h, again.clone());
            return Next::Again(old.question, Box::new(again));
        }
        return own(h.waits());
    }
    h.missed += 1;
    if h.missed < 2 && h.fate.is_none() {
        return own(h.waits());
    }
    match std::mem::replace(&mut h.phase, Phase::Closing) {
        Phase::Left => {
            s.held = None;
            own(any)
        }
        // What opens the card closes it.
        Phase::Opening => own(any),
        _ => Next::Close(Box::new(h.clone())),
    }
}

impl Worker {
    /// One look at the terminal `pane` for a held message: opens its card,
    /// or closes the one whose dialog went. False when the terminal shows
    /// no held message this card is about, and the look goes on.
    pub(crate) async fn held_tick(self: &Arc<Self>, id: &str, pane: &Arc<Pane>) -> bool {
        let screen = pane.screen();
        let (shown, any) = (held::read(&screen), held::shows(&screen));
        self.stop_owed(id, pane, &screen, any).await;
        let at = Arc::as_ptr(pane) as usize;
        let next = self
            .with(id, |s| next(s, shown, any, at, now_ms()))
            .unwrap_or(Next::Pass);
        match next {
            Next::Pass => return false,
            Next::Wait => {}
            Next::Open(held) => {
                tracing::info!(session = %id, question = %held.question, "Claude Code holds a message from another session");
                self.save_state();
                let (me, id) = (self.clone(), id.to_string());
                tokio::spawn(async move { me.open_held(&id, *held).await });
            }
            Next::Again(old, held) => {
                self.ask_below(id, &old);
                self.save_state();
                let (me, id) = (self.clone(), id.to_string());
                tokio::spawn(async move { me.open_held(&id, *held).await });
            }
            Next::Close(held) => {
                let (me, id) = (self.clone(), id.to_string());
                tokio::spawn(async move { me.close_held(&id, *held).await });
            }
        }
        any
    }

    /// The conversation's terminal went while its card waits: opened again
    /// while the session runs; with the session gone, so is the message.
    pub(crate) async fn held_adrift(self: &Arc<Self>, id: &str) {
        let look = self.with(id, |s| {
            let h = s.held.as_mut()?;
            if matches!(h.phase, Phase::Answering | Phase::Closing) {
                return None;
            }
            h.missed += 1;
            let due = h.missed % ADRIFT_LOOKS == 2 && s.launching.try_lock().is_ok();
            due.then(|| (h.clone(), s.bg.clone()))
        });
        let Some(Some((held, bg))) = look else {
            return;
        };
        let runs = match &bg {
            Some(bg) => bg::runs_or_asks(&self.claude_config(id), bg).await,
            None => Ok(false),
        };
        match (runs, bg) {
            (Ok(true), Some(bg)) => {
                let _ = self.attach(id, &bg).await;
            }
            (Ok(_), _) => self.held_gone(id, &held.question),
            (Err(error), _) => {
                tracing::debug!(%error, session = %id, "listing the background sessions failed")
            }
        }
    }

    /// Claude Code went, and what it held with it: its card closes.
    pub(crate) fn held_gone(self: &Arc<Self>, id: &str, question: &str) {
        let held = self
            .with(id, |s| {
                s.held_look = None;
                s.held.take_if(|h| h.question == question)
            })
            .flatten();
        let Some(held) = held else {
            return;
        };
        self.save_state();
        if let Some(card) = held.card() {
            tracing::info!(session = %id, question = %card, "Claude Code went with the message it held");
            self.withdraw_card(id, &card, WITHDRAW_HOOK_GONE, None);
        }
    }

    /// Opens the card of `held`, unless the conversation's rule delivers it.
    async fn open_held(self: Arc<Self>, id: &str, mut held: Held) {
        let question = held.question.clone();
        let session = self
            .session_at(Address {
                from: held.dialog.from.as_deref(),
                pid: held.dialog.pid,
                started: None,
            })
            .await;
        held.sender = self
            .sender(session.as_ref(), held.dialog.claimed.as_deref())
            .await;
        let held_at = self.held_at(id, &held.dialog);
        let whole = match session {
            Some(session) => {
                let (dialog, held_at) = (held.dialog.clone(), held_at.clone());
                tokio::task::spawn_blocking(move || session.text_of(&dialog, &held_at))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        if held.sender.is_here() && self.peers_ruled(id) {
            let taken = self.with(id, |s| {
                let h = s.held.as_mut().filter(|h| h.question == question)?;
                h.sender = held.sender.clone();
                h.by_rule = true;
                h.phase = Phase::Answering;
                Some(())
            });
            if taken.flatten().is_none() {
                return;
            }
            match self.give(id, &question, Choice::Deliver).await {
                Outcome::Done | Outcome::Went(_) => {
                    tracing::info!(session = %id, "the conversation's rule delivered a message");
                    self.held_done(id, &question, None).await;
                    return;
                }
                Outcome::Failed(why) => {
                    tracing::warn!(session = %id, %why, "the conversation's rule could not deliver a message; the person is asked");
                    self.with(id, |s| {
                        if let Some(h) = s.held.as_mut().filter(|h| h.question == question) {
                            h.by_rule = false;
                            h.phase = Phase::Opening;
                        }
                    });
                }
            }
        }
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        let config = self.claude_config(id);
        let waits = self
            .with(id, |s| s.launch.as_ref().and_then(|l| l.waits_ms))
            .flatten();
        let held_ms = held_at.now.first().copied().unwrap_or(held.asked_ms);
        let own = crate::cli::inbox::own_deadline(&config);
        held.request = held::card(
            &held.dialog,
            &held.sender,
            whole.as_deref(),
            !crate::cli::inbox::overridden(std::path::Path::new(&cwd), &config.claude_args),
            held.asked_ms,
            crate::cli::inbox::expires_ms(waits, own, held_ms),
        );
        let Some((turn, own_turn)) = self.turn_for_held(id).await else {
            tracing::warn!(session = %id, "no turn to ask about a held message in; it is asked as any dialog");
            self.leave_held(id, &question);
            return;
        };
        let wanted = self.with(id, |s| {
            let h = s
                .held
                .as_mut()
                .filter(|h| h.question == question && h.phase == Phase::Opening)?;
            h.sender = held.sender.clone();
            h.request = held.request.clone();
            h.turn = Some(turn.clone());
            h.own_turn = own_turn;
            Some(())
        });
        if wanted.flatten().is_none() {
            // Its dialog went meanwhile: no card.
            self.keep_told(id, &question, None);
            self.end_held_turn(id, &turn, own_turn).await;
            return;
        }
        let opened = self
            .call(
                "harness::ask::open",
                json!({ "session_id": id, "turn_id": turn, "question_id": question, "request": held.request }),
                10_000,
            )
            .await;
        let details = match opened {
            Ok(details) => details,
            Err(error) => {
                tracing::warn!(%error, %question, "harness::ask::open refused a held message's card; it is asked as any dialog");
                self.leave_held(id, &question);
                self.end_held_turn(id, &turn, own_turn).await;
                return;
            }
        };
        // After the stream's entries, in the order the terminal shows.
        if let Some(chain) = self.with(id, |s| s.chain.clone()) {
            let (me, sid, tid, q, r) = (
                self.clone(),
                id.to_string(),
                turn.clone(),
                question.clone(),
                held.request.clone(),
            );
            let _ = chain
                .push(Box::pin(async move {
                    me.write_card(&sid, &tid, &q, &r, &details).await
                }))
                .await;
        }
        let state = self.with(id, |s| {
            let h = s.held.as_mut().filter(|h| h.question == question)?;
            if h.phase == Phase::Opening {
                h.phase = Phase::Open;
            }
            Some(h.clone())
        });
        self.save_state();
        let Some(now) = state.flatten() else {
            // Claude Code went as it opened.
            self.withdraw_card(id, &question, WITHDRAW_HOOK_GONE, None);
            return self.end_held_turn(id, &turn, own_turn).await;
        };
        match now.phase {
            Phase::Open => {
                tracing::info!(session = %id, %question, complete = %now.request["held_message"]["complete"], "held message card open");
                // Claude goes on with what it does: only a turn opened for
                // the card, or one whose message waits behind it, ends.
                let ends = self.with(id, |s| {
                    s.turn_id().as_deref() == Some(turn.as_str())
                        && !s.delegated
                        && (own_turn || !s.behind.is_empty() || crate::cli::behind::keep(s, &turn))
                });
                if ends == Some(true) {
                    self.end_turn_of(id, Some(&turn), "completed", json!({}), true)
                        .await;
                }
            }
            // Its dialog went as it opened.
            Phase::Closing => {
                self.clone().close_held(id, now).await;
                self.end_held_turn(id, &turn, own_turn).await;
            }
            // Answered as it opened: the answer goes on.
            _ => {}
        }
    }

    /// The turn a held message's card belongs to: the running one, else one
    /// opened for it (true), else, with another card waiting for its answer,
    /// the last one, which that card is in.
    async fn turn_for_held(self: &Arc<Self>, id: &str) -> Option<(String, bool)> {
        let look = |s: &mut Sess| (s.turn_id(), s.asks.is_empty());
        match self.with(id, look)? {
            (Some(turn), _) => Some((turn, false)),
            (None, true) => Some((self.turn_for_card(id).await?, true)),
            (None, false) => Some((self.last_turn(id).await?, false)),
        }
    }

    /// Ends the turn `turn` opened for a card that is not to be (`own`).
    async fn end_held_turn(self: &Arc<Self>, id: &str, turn: &str, own: bool) {
        if own {
            self.end_turn_of(id, Some(turn), "completed", json!({}), true)
                .await;
        }
    }

    /// Leaves the dialog of `question` to the terminal cards.
    fn leave_held(&self, id: &str, question: &str) {
        self.with(id, |s| {
            if let Some(h) = s.held.as_mut().filter(|h| h.question == question) {
                h.phase = Phase::Left;
            }
        });
    }

    /// Its dialog went with no choice given here: the card closes with what
    /// became of the message.
    async fn close_held(self: Arc<Self>, id: &str, held: Held) {
        let question = held.question.clone();
        let fate = self.fate_of(id, &question).await;
        let reached = self
            .pane(id)
            .is_some_and(|pane| Arc::as_ptr(&pane) as usize == held.pane);
        // Another terminal, that never showed it: Claude Code started again,
        // and what it held went with the one before.
        let gone = fate.is_none() && !reached;
        // One that could not be answered: its relay ends.
        let failed = match held.choice.filter(|_| held.phase == Phase::Closing) {
            Some(choice) => Some(self.stands_as(id, choice).await),
            None => None,
        };
        let receipt = failed.map(|choice| {
            let detail = match gone {
                true => crate::cli::permit::CLOSED_IN_TERMINAL,
                false => detail_of(fate),
            };
            applied(id, &question, choice, detail)
        });
        self.keep_told(id, &question, receipt.clone());
        self.save_state();
        tracing::info!(session = %id, %question, ?fate, gone, "a held message's dialog went: its card closes");
        if let Some(receipt) = receipt {
            self.need_ended(&question, "closed_in_terminal", None);
            self.send_due(id, &receipt).await;
            return;
        }
        match fate {
            Some(Fate::Expired) => self.withdraw_card(id, &question, WITHDRAW_EXPIRED, None),
            None if gone => self.withdraw_card(id, &question, WITHDRAW_HOOK_GONE, None),
            _ => self.withdraw_card(id, &question, WITHDRAW_IN_TERMINAL, Some(detail_of(fate))),
        }
    }

    /// What the transcript says became of the message of `question`, waited
    /// for a moment.
    async fn fate_of(self: &Arc<Self>, id: &str, question: &str) -> Option<Fate> {
        let until = now_ms() + SAID_MS;
        loop {
            self.catch_up(id).await;
            let fate = self
                .with(id, |s| {
                    s.held
                        .as_ref()
                        .filter(|h| h.question == question)
                        .and_then(|h| h.fate)
                })
                .flatten();
            if fate.is_some() || now_ms() >= until {
                return fate;
            }
            sleep_ms(100).await;
        }
    }

    /// Forgets the message of `question`; one Claude reads and has no entry
    /// yet is kept for it, and so is how its card went, `receipt`, until the
    /// harness has it.
    fn keep_told(&self, id: &str, question: &str, receipt: Option<Due>) -> Option<Held> {
        self.with(id, |s| {
            let held = s.held.take_if(|h| h.question == question)?;
            s.held_look = None;
            if let Some(receipt) = receipt {
                s.keep_due(receipt);
            }
            let delivered = match held.fate {
                Some(fate) => matches!(fate, Fate::Delivered(_)),
                None => held.by_rule || held.choice.is_some_and(|c| c != Choice::Decline),
            };
            if delivered && !held.told {
                let given = Given {
                    dialog: held.dialog.clone(),
                    sender: held.sender.clone(),
                    how: held.how(),
                    question: held.card(),
                };
                keep_given(&mut s.let_through, given);
            }
            Some(held)
        })
        .flatten()
    }

    /// `<ns>::harness::answer` of a held message's card. Words that are no
    /// choice of it choose nothing: the card asks again. Turned down, the
    /// dialog is left to its terminal.
    pub(crate) fn on_held_answer(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        answer: &Value,
        by: Option<String>,
    ) -> Value {
        let taken = self.with(id, |s| {
            let h = s.held.as_mut().filter(|h| {
                h.question == question && matches!(h.phase, Phase::Opening | Phase::Open)
            })?;
            let label = crate::cli::ask::chosen(answer);
            match label.and_then(|label| Choice::of(&h.request, label)) {
                Some(choice) => {
                    h.phase = Phase::Answering;
                    h.choice = Some(choice);
                    Some(choice)
                }
                None if crate::cli::js::truthy(answer.get("dismissed")) => {
                    h.phase = Phase::Left;
                    None
                }
                None => {
                    let look = (h.dialog.clone(), h.asked_ms);
                    s.held = None;
                    s.held_look = Some(look);
                    None
                }
            }
        });
        let Some(choice) = taken.flatten() else {
            tracing::info!(session = %id, %question, "an answer to a held message's card chose nothing");
            return json!({ "delivered": false });
        };
        self.save_state();
        let (me, id, question) = (self.clone(), id.to_string(), question.to_string());
        tokio::spawn(async move { me.give_held(&id, &question, choice, by.as_deref()).await });
        json!({ "delivered": true })
    }

    /// The person chose on the card of `question` with a message (`turn`:
    /// the turn that message opened, none when it was sent into the running
    /// one): through the harness, which closes the card.
    pub(crate) async fn answer_held_by_message(
        self: Arc<Self>,
        id: &str,
        question: &str,
        choice: Choice,
    ) {
        let answers = json!([{ "header": HEADER, "choice": choice.label() }]);
        let sent = self
            .call(
                "harness::ask::answer",
                json!({
                    "session_id": id, "question_id": question, "answers": answers,
                    "dismissed": false, "by": { "channel": "chat" },
                }),
                10_000,
            )
            .await;
        // Handed over already: this finds the card answered.
        let handed = matches!(&sent, Ok(entry) if entry["outcome"] != "not_delivered");
        if !handed {
            if let Err(error) = sent {
                tracing::warn!(%error, %question, "harness::ask::answer failed; the choice is given all the same");
            }
            self.on_held_answer(
                id,
                question,
                &json!({ "answers": answers }),
                Some("chat".into()),
            );
        }
    }

    /// Gives `choice` for the message of `question` and says how it went.
    async fn give_held(
        self: Arc<Self>,
        id: &str,
        question: &str,
        choice: Choice,
        by: Option<&str>,
    ) -> bool {
        let label = choice.label();
        self.relay_state(id, question, "applying", label, None, None)
            .await;
        // What was to be kept was not: the message waits, for them to see.
        let outcome = match self.grant_held(id, question, choice, by).await {
            Ok(()) => self.give(id, question, choice).await,
            Err(why) => Outcome::Failed(why),
        };
        let detail = match outcome {
            Outcome::Done => choice.outcome(),
            Outcome::Went(detail) => detail,
            Outcome::Failed(why) => {
                tracing::warn!(session = %id, %question, %why, "the choice about a held message could not be given");
                let turn = self.with(id, |s| {
                    let h = s.held.as_mut().filter(|h| h.question == question)?;
                    h.phase = Phase::Failed;
                    h.turn.clone().filter(|_| h.own_turn)
                });
                self.save_state();
                self.need_opened(
                    id,
                    question,
                    "answer_not_taken",
                    "Held message from another session",
                    Vec::new(),
                );
                let attach = self.attach_of(id);
                self.relay_state(id, question, "failed", label, attach.as_deref(), Some(&why))
                    .await;
                // Its card waits for Try again; Claude has nothing to do.
                if let Some(turn) = turn.flatten() {
                    self.end_held_turn(id, &turn, true).await;
                }
                return false;
            }
        };
        tracing::info!(session = %id, %question, detail, "the choice about a held message was given");
        let choice = self.stands_as(id, choice).await;
        self.need_ended(question, "chosen_in_chat", Some(choice.label()));
        // The card reads "applying" until this is taken.
        let receipt = applied(id, question, choice, detail);
        self.held_done(id, question, Some(receipt.clone())).await;
        self.send_due(id, &receipt).await
    }

    /// `choice` as its card says it went: one that keeps something for later
    /// messages only where that stands, else a delivery and no more.
    async fn stands_as(&self, id: &str, choice: Choice) -> Choice {
        let stands = match choice {
            Choice::AlwaysHere => self.peers_ruled(id),
            Choice::AlwaysEverywhere => (self.inbox_get().await).is_ok_and(|s| s["always"] == true),
            _ => true,
        };
        if stands { choice } else { Choice::Deliver }
    }

    /// Writes what `choice` keeps for later messages, once ([`Grant`]).
    async fn grant_held(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        choice: Choice,
        by: Option<&str>,
    ) -> Result<(), String> {
        if !matches!(choice, Choice::AlwaysHere | Choice::AlwaysEverywhere) {
            return Ok(());
        }
        let words = |error| match error {
            iii_sdk::Error::Remote { message, .. } => message,
            other => other.to_string(),
        };
        let is = |grant: Grant| {
            self.with(id, |s| {
                if let Some(h) = s.held.as_mut().filter(|h| h.question == question) {
                    h.grant = grant;
                }
            });
        };
        let _grants = self.grants.lock().await;
        let grant = self
            .with(id, |s| {
                s.held
                    .as_ref()
                    .filter(|h| h.question == question)
                    .map(|h| h.grant.clone())
            })
            .flatten();
        let result = match grant {
            None | Some(Grant::Done) => return Ok(()),
            Some(Grant::Due) => {
                let over = match choice {
                    Choice::AlwaysEverywhere => self.inbox_over().await.map_err(words)?,
                    _ => Over::new(),
                };
                is(Grant::Writing(over.clone()));
                // On disk first: a worker that starts again in the middle
                // does not take the person's choice for one never kept.
                let written = match self.save_now().await {
                    Err(why) => Err(format!("the choice could not be saved: {why}")),
                    Ok(()) if choice == Choice::AlwaysHere => {
                        self.record_peers_rule(id, by, question)
                    }
                    Ok(()) => self.inbox_on(over).await.map_err(words),
                };
                is(if written.is_ok() {
                    Grant::Done
                } else {
                    Grant::Due
                });
                written
            }
            // The worker stopped in the middle. What does not stand now may
            // have stood, and been taken back: it is not written again.
            Some(Grant::Writing(over)) => {
                let stands = match choice {
                    Choice::AlwaysHere => self.peers_ruled(id),
                    _ => crate::cli::inbox::all_accept(&over),
                };
                is(Grant::Done);
                match stands {
                    true => Ok(()),
                    false => Err(match self.inbox_back(over).await.map_err(words) {
                        Ok(()) => "the worker stopped while it saved that choice, and later messages still wait for a review. Try again delivers only this one".into(),
                        Err(why) => format!("the worker stopped while it saved that choice, which holds for some conversations only. {why}"),
                    }),
                }
            }
        };
        self.save_state();
        result
    }

    /// The person turned "in every conversation" off: no answer given before
    /// writes it again.
    ///
    /// An error where that is not on disk, from this time or one before.
    pub(crate) async fn turned_off(self: &Arc<Self>) -> Result<(), String> {
        for s in self.world().sessions.values_mut() {
            let held = s.held.as_mut();
            if let Some(h) = held.filter(|h| h.choice == Some(Choice::AlwaysEverywhere)) {
                h.grant = Grant::Done;
            }
        }
        self.save_now().await
    }

    /// `claude-code::permissions::retry-relay` for a held message's card:
    /// None when no answer to it waits.
    pub(crate) async fn retry_held(self: &Arc<Self>, id: &str, question: &str) -> Option<bool> {
        // How it went is known, and only the harness does not have it.
        let receipt = self.with(id, |s| {
            s.due
                .iter()
                .find(|due| due.function == RELAY_FN && due.payload["question_id"] == question)
                .cloned()
        });
        if let Some(receipt) = receipt.flatten() {
            return Some(self.send_due(id, &receipt).await);
        }
        let choice = self
            .with(id, |s| {
                let h = s
                    .held
                    .as_mut()
                    .filter(|h| h.question == question && h.phase == Phase::Failed)?;
                h.phase = Phase::Answering;
                h.choice
            })
            .flatten()?;
        Some(self.clone().give_held(id, question, choice, None).await)
    }

    /// The message of `question` is answered: the next may show. A turn that
    /// was only its card's ends, unless Claude goes on with the message.
    async fn held_done(self: &Arc<Self>, id: &str, question: &str, receipt: Option<Due>) {
        let Some(held) = self.keep_told(id, question, receipt) else {
            return;
        };
        self.save_state();
        let delivered = match held.fate {
            Some(fate) => matches!(fate, Fate::Delivered(_)),
            None => held.choice != Some(Choice::Decline),
        };
        if let Some(turn) = held.turn.filter(|_| held.own_turn && !delivered) {
            self.end_turn_of(id, Some(&turn), "completed", json!({}), true)
                .await;
        }
    }

    /// Gives `choice` in the dialog of `question`, while the terminal shows
    /// that one whole, and waits until Claude Code took it.
    async fn give(self: &Arc<Self>, id: &str, question: &str, choice: Choice) -> Outcome {
        let held = |s: &mut Sess| s.held.as_ref().filter(|h| h.question == question).cloned();
        let Some(Some(card)) = self.with(id, held) else {
            return Outcome::Went(crate::cli::permit::CLOSED_IN_TERMINAL);
        };
        let fate = || self.with(id, held).flatten().and_then(|h| h.fate);
        if choice == Choice::AlwaysEverywhere {
            // Claude Code reads the setting as it changes.
            let until = now_ms() + SETTING_MS;
            while now_ms() < until {
                self.catch_up(id).await;
                match fate() {
                    Some(Fate::Delivered(_)) => return Outcome::Done,
                    Some(fate) => return Outcome::Went(detail_of(Some(fate))),
                    None => sleep_ms(100).await,
                }
            }
        }
        let Some(pane) = self.pane(id) else {
            return Outcome::Failed("no terminal is attached".into());
        };
        let _typing = match self.typing_lock(id).await {
            Ok(lock) => lock,
            Err(why) => return Outcome::Failed(why),
        };
        let went = async |me: &Arc<Self>| match me.fate_of(id, question).await {
            Some(fate) => Outcome::Went(detail_of(Some(fate))),
            None => Outcome::Went(crate::cli::permit::CLOSED_IN_TERMINAL),
        };
        let wanted = if choice == Choice::Decline {
            &card.dialog.decline
        } else {
            &card.dialog.deliver
        };
        // Another that reads the same may take its place at once.
        let twins = || {
            let holding = self.holding(id);
            let same = holding
                .iter()
                .filter(|h| Some(&h.from) == card.dialog.from.as_ref());
            same.count() > 1
        };
        // The Enter of an answer given before, taken since: this dialog is
        // the next one's, which nobody answered.
        if card.entered && twins() && taken(&pane, &card.dialog).await {
            return if choice == Choice::Decline {
                Outcome::Done
            } else {
                went(self).await
            };
        }
        self.with(id, |s| {
            if let Some(h) = s.held.as_mut().filter(|h| h.question == question) {
                h.keyed = true;
            }
        });
        self.save_state();
        let pressed = press(&pane, &card.dialog, wanted, card.keyed, || fate().is_some());
        match pressed.await {
            Pressed::Entered => {}
            Pressed::Gone => return went(self).await,
            Pressed::Failed(why) => return Outcome::Failed(why),
        }
        let entered = now_ms();
        self.with(id, |s| {
            if let Some(h) = s.held.as_mut().filter(|h| h.question == question) {
                h.entered = true;
            }
        });
        let twins = twins();
        let mut gone = 0;
        let mut asked = false;
        loop {
            sleep_ms(100).await;
            self.catch_up(id).await;
            match (fate(), choice) {
                (Some(Fate::Delivered(_)), Choice::Decline) => {
                    return Outcome::Went(held::DELIVERED);
                }
                (Some(Fate::Delivered(_)), _) => return Outcome::Done,
                (Some(fate), _) => return Outcome::Went(detail_of(Some(fate))),
                (None, _) => {}
            }
            let since = now_ms().saturating_sub(entered);
            let screen = pane.screen();
            let same = held::read(&screen)
                .map_or_else(|| held::shows(&screen), |dialog| dialog == card.dialog);
            gone = if same { 0 } else { gone + 1 };
            if gone >= 2 && choice == Choice::Decline {
                // Claude Code writes nothing for a message declined.
                return Outcome::Done;
            }
            if gone >= 2 && since >= SAID_MS {
                // For one let through it does: without it, nothing says
                // Claude reads it.
                return Outcome::Went(crate::cli::permit::CLOSED_IN_TERMINAL);
            }
            // The next one, which reads the same? Claude Code draws at any
            // time, and that says nothing.
            if same && twins && since >= SAME_MS && choice == Choice::Decline && !asked {
                asked = true;
                if taken(&pane, &card.dialog).await {
                    return Outcome::Done;
                }
            }
            if since >= TAKEN_MS && same {
                return Outcome::Failed("Claude Code's dialog did not close".into());
            }
            if !pane.alive() {
                return Outcome::Failed("the terminal closed".into());
            }
        }
    }

    /// After a restart: the card as it is now. One answered while the worker
    /// was away was not delivered, so it asks again; a choice under way is
    /// given again, unless the transcript says what became of the message.
    pub(crate) async fn held_resumed(self: &Arc<Self>, id: &str) -> bool {
        let Some(held) = self.with(id, |s| s.held.clone()).flatten() else {
            return false;
        };
        let question = held.question.clone();
        match held.phase {
            Phase::Opening | Phase::Open | Phase::Closing => {
                let open = self.card_still_open(id, &question).await.is_some();
                self.with(id, |s| match s.held.take_if(|_| !open) {
                    Some(gone) => tracing::info!(question = %gone.question, "a held message's card closed while the worker was away: it asks again"),
                    None => {
                        if let Some(h) = &mut s.held {
                            h.phase = Phase::Open;
                        }
                    }
                });
            }
            Phase::Answering if held.by_rule => {
                // Its next look delivers it.
                self.with(id, |s| s.held = None);
            }
            Phase::Answering => {
                let (me, id) = (self.clone(), id.to_string());
                tokio::spawn(async move {
                    if let Some(bg) = me.with(&id, |s| s.bg.clone()).flatten() {
                        let _ = me.attach(&id, &bg).await;
                    }
                    let Some(choice) = held.choice else {
                        return;
                    };
                    me.give_held(&id, &question, choice, None).await;
                });
            }
            Phase::Failed => {}
            Phase::Left => {
                self.with(id, |s| s.held = None);
            }
        }
        self.save_state();
        true
    }

    /// A Stop that came while a held message's dialog was up pressed nothing
    /// (Escape would have declined it): pressed once the dialog went, while
    /// Claude still works in the turn that was stopped. A message just let
    /// through waits in Claude Code's queue then: that turn would read it,
    /// and stop at the first call it asks for; once it ends, the message
    /// starts one of its own (2.1.357). The draft of a message stopped under
    /// the dialog goes too.
    pub(crate) async fn stop_owed(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
        screen: &str,
        any: bool,
    ) {
        if any {
            return;
        }
        if pane::open_dialog(screen).is_none() {
            // It also forgets that the person's words kept one, once they went,
            // or sees them in a prompt that was not drawn before: saved, or a
            // worker that starts again would keep the next one, or send them.
            let kept = || self.with(id, |s| s.kept.load(Ordering::SeqCst)) == Some(true);
            let was = kept();
            let _ = pane.keeps_words(false);
            if was != kept() {
                self.save_state();
            }
            self.take_back(id, pane, true).await;
        }
        if self.with(id, |s| s.stop_owed.is_some()) != Some(true) {
            return;
        }
        // A prompt read since then starts another turn (`prompt_read`).
        self.catch_up(id).await;
        let quiet = pane::quiet_for_restart(screen) == Some(true);
        let due = self.with(id, |s| {
            let owed = s.stop_owed.as_mut()?;
            // On two looks: the line of that prompt may be on its way.
            owed.looks += 1;
            let due = owed.looks >= 2;
            if quiet {
                s.stop_owed = None;
            }
            (due && !quiet).then_some(())
        });
        // Owed until it is pressed: the next message's dialog may be up.
        if due.flatten().is_some() && matches!(pane.escape(), Ok(true)) {
            tracing::info!(session = %id, "stopping what Claude Code went on with behind a held message");
            self.with(id, |s| {
                s.stop_owed = None;
                crate::cli::put_back::stopped(s);
            });
        }
    }
}

enum Pressed {
    Entered,
    /// Another dialog, or none, or the message went another way.
    Gone,
    Failed(String),
}

/// Whether Claude Code took the Enter pressed before, with a dialog up that
/// reads as the one it was for: it takes keys in order, so another pressed
/// now that moves the selection comes after it. The selection goes back.
async fn taken(pane: &Pane, dialog: &Dialog) -> bool {
    let selection = || {
        held::look(&pane.screen())
            .filter(|look| look.dialog == *dialog)
            .map(|look| (look.way_to(&dialog.decline), look.aside()))
    };
    let mut moved = false;
    let Some((_, aside)) = selection() else {
        return false;
    };
    for way in [aside, -aside] {
        let Some((from, _)) = selection() else {
            break;
        };
        if pane.write(if way > 0 { DOWN } else { UP }).is_err() {
            break;
        }
        let until = now_ms() + DRAW_MS;
        while selection().is_none_or(|(now, _)| now == from) {
            if now_ms() >= until {
                return moved;
            }
            sleep_ms(80).await;
        }
        moved = true;
    }
    moved
}

/// Moves the selection of `dialog` to its option `wanted` and presses Enter:
/// each key from a screen that shows that dialog whole, and only while the
/// transcript has not said the message `went`. `keyed`: keys pressed before
/// may still be on their way, so one that only moves the selection has to
/// show first: Claude Code takes them in order, and an Enter left over would
/// go to the next message.
async fn press(
    pane: &Pane,
    dialog: &Dialog,
    wanted: &str,
    keyed: bool,
    went: impl Fn() -> bool,
) -> Pressed {
    let mut keyed = keyed;
    let mut until = now_ms() + DRAW_MS;
    let mut keys = 0;
    let mut settled = false;
    loop {
        if went() {
            return Pressed::Gone;
        }
        let screen = pane.screen();
        match held::look(&screen).filter(|look| look.dialog == *dialog) {
            Some(look) => match look.way_to(wanted).map(|way| match way {
                0 if std::mem::take(&mut keyed) => look.aside(),
                way => way,
            }) {
                // Looked at twice once a key moved it: Enter goes to what
                // is selected by then.
                Some(0) if keys > 0 && !settled => {
                    settled = true;
                    sleep_ms(150).await;
                }
                Some(0) => {
                    return match pane.write(b"\r") {
                        Ok(()) => Pressed::Entered,
                        Err(error) => Pressed::Failed(error.to_string()),
                    };
                }
                Some(way) if keys < 4 => {
                    keys += 1;
                    (settled, keyed) = (false, false);
                    if let Err(error) = pane.write(if way > 0 { DOWN } else { UP }) {
                        return Pressed::Failed(error.to_string());
                    }
                    // Drawn again before the next key is chosen: with one
                    // still on its way, Enter would take the other option.
                    let drawn = now_ms() + DRAW_MS;
                    until = drawn;
                    while held::look(&pane.screen()).is_some_and(|now| now == look) {
                        if now_ms() >= drawn {
                            return Pressed::Failed("Claude Code did not take the key".into());
                        }
                        sleep_ms(80).await;
                    }
                }
                _ => return Pressed::Failed("the choice could not be selected".into()),
            },
            // A redraw caught halfway, or a hint over its footer.
            None if now_ms() < until => sleep_ms(100).await,
            None if held::shows(&screen) && held::read(&screen).is_none() => {
                return Pressed::Failed("its dialog could not be read whole".into());
            }
            None => return Pressed::Gone,
        }
    }
}

#[cfg(test)]
mod tests;
