//! A message the Chat sends while a turn runs, typed into Claude Code at
//! once (`claude-code::harness::steer`, chat-harnesses H24), as Claude
//! Code's own terminal does: Claude Code queues what is typed while it
//! works and hands it to the model at its next step.
//!
//! The harness has the message in the Chat transcript already (it appends
//! it once this worker takes it), so the transcript's copy of it must not
//! become a second row, nor a "prompt typed in the terminal" turn. Each one
//! taken is kept as a [`Steer`] until the transcript shows it, matched by
//! its text, and saved with the conversation, so a worker that restarts
//! (a deploy) still knows it:
//!
//! - taken at a model step: a `queued_command` attachment (no user entry);
//! - Claude Code's turn ended first: it runs the message as its next prompt
//!   (a user entry), and the Chat turn, held open by its `turn_duration`
//!   ([`idle`]), goes on until that one ends;
//! - the turn was stopped first: Claude Code runs it right after the
//!   interruption, as it runs what was queued after an Esc, and a turn opens
//!   to follow it.
//!
//! One that cannot reach Claude Code any more (its typing failed, Claude
//! Code started again, the worker restarted before typing it) is said in
//! the Chat ([`LOST`]): the Chat shows it, and nothing else would tell that
//! Claude Code never read it.
//!
//! A question card waiting for its answer refuses it: the message waits in
//! the harness's queue, and once the asking turn has ended (it does when
//! the card opens) answers the card in a turn of its own, as the apps
//! expect a card's answer to arrive. In an agent's sub-agent the asking
//! turn runs on (only the person answers its cards, on the card): the
//! message waits until Claude Code ends that turn.

use std::borrow::Cow;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::cli::chat::user_text;
use crate::cli::pane;
use crate::cli::sess::{Sess, Steer};
use crate::cli::turns::THEIR_WORDS;
use crate::cli::worker::Worker;

/// What the Chat says when Claude Code runs a message sent into a turn that
/// was stopped before Claude Code took it.
pub const AFTER_STOP: &str = "Claude Code goes on with the message you sent while it worked.";

/// What the Chat says when a message taken into a turn never reached
/// Claude Code's model.
pub const LOST: &str =
    "A message you sent while Claude Code worked did not reach it; send it again.";

/// Only the harness can say that a person wrote a message sent into a turn.
pub(crate) enum Source {
    Person,
    Other,
    /// Waited for a question of Claude Code's (`behind.rs`).
    Behind,
}

impl Worker {
    /// `<ns>::harness::steer`: takes `message` into the running turn
    /// `turn_id`, or refuses it (the harness then queues it). Answers at
    /// once and types after: the harness waits for this answer under the
    /// conversation's lock.
    pub async fn on_steer(self: &Arc<Self>, payload: Value) -> Value {
        let field = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        let (id, turn_id, entry_id) = (
            field("session_id"),
            field("turn_id"),
            field("user_entry_id"),
        );
        let message = payload["message"].clone();
        let refuse = |why: &str| {
            tracing::info!(session = %id, turn = %turn_id, why, "a message sent into the turn waits in the queue");
            json!({ "accepted": false, "reason": why })
        };
        if id.is_empty() || turn_id.is_empty() || entry_id.is_empty() {
            return refuse("the request names no conversation, turn or entry");
        }
        // Restarting: the turns it left running are not picked up yet.
        if !self.is_resumed() {
            return refuse("the worker is starting");
        }
        if let Some(why) = message_refusal(&message) {
            return refuse(why);
        }
        if let Some(why) = self.limited_refusal(&id, &payload) {
            return refuse(&why);
        }
        // An app that answers by message chose on a held message's card,
        // while Claude goes on: the turn stays Claude's.
        let chosen = self.with(&id, |s| {
            s.turn.as_ref().filter(|t| t.id == turn_id && !t.stopping)?;
            if crate::cli::limited::by_no_person(&payload, s.limited) {
                return None;
            }
            crate::cli::message::answered_by(s, &message)
        });
        if let Some((question, choice)) = chosen.flatten() {
            tracing::info!(session = %id, turn = %turn_id, "a message sent into the turn answers a held message's card");
            let me = self.clone();
            tokio::spawn(async move { me.answer_held_by_message(&id, &question, choice).await });
            return json!({ "accepted": true });
        }
        // A launch held by a card (its message not typed yet): the message
        // waits in the queue; the card's own answer, or Stop, moves the
        // launch on.
        if self.with(&id, |s| s.ready_wait && !s.asks.is_empty()) == Some(true) {
            return refuse("Claude Code waits on a card: answer it, or stop the turn");
        }
        match self.pane(&id).filter(|p| p.alive()) {
            _ if self.links.get(&id).is_some() => {}
            Some(p) if pane::shows_dialog(&p.screen()) => {
                return refuse("Claude Code shows a dialog");
            }
            Some(_) => {}
            None => return refuse("no terminal is attached to Claude Code"),
        }
        // Checked, recorded and queued for typing at once: a turn end the
        // transcript shows now either comes first (the turn is gone,
        // refused) or finds the message on its way and holds the turn
        // (`idle`); and two messages taken one after the other are typed in
        // that order (Claude Code reads them in typing order).
        let me = self.clone();
        let taken = self.with(&id, |s| {
            if let Some(why) = refusal(s, &turn_id) {
                return Err(why);
            }
            crate::cli::turns::keep_said(s, &payload);
            s.steers.push(Steer {
                entry_id: entry_id.clone(),
                turn_id: turn_id.clone(),
                text: None,
                typed: None,
                held: false,
            });
            let (id, entry_id) = (id.clone(), entry_id.clone());
            let source = if payload["person"] == true {
                Source::Person
            } else {
                Source::Other
            };
            s.typing.push(Box::pin(async move {
                let free = |s: &str| !pane::shows_dialog(s);
                me.type_steer(&id, &entry_id, &message, free, source).await;
            }));
            Ok(())
        });
        match taken {
            Some(Ok(())) => {}
            Some(Err(why)) => return refuse(why),
            None => return refuse("the conversation is not this worker's"),
        }
        self.save_state();
        tracing::info!(session = %id, turn = %turn_id, entry = %entry_id, "a message sent into the running turn; typing it");
        json!({ "accepted": true })
    }

    /// Types a message taken into the turn, its attachments saved first.
    /// One that cannot be typed is said in the Chat, which shows it already.
    /// `free`: whether the screen takes it.
    pub(crate) async fn type_steer(
        self: &Arc<Self>,
        id: &str,
        entry_id: &str,
        message: &Value,
        free: fn(&str) -> bool,
        source: Source,
    ) {
        // One with files is not on its way before they are saved: until then
        // a Stop drops it, as one that waits for a question (`behind.rs`).
        let files = crate::cli::attachments::attaches(message);
        let before = self.with(id, |s| s.stopped_ms).unwrap_or(0);
        let given_up = || {
            let on_its_way = |s: &mut Sess| s.steers.iter().any(|p| p.entry_id == entry_id);
            self.with(id, on_its_way) != Some(true) || files && self.stopped_since(id, before)
        };
        let said = crate::cli::turns::unless(given_up, self.message_text(id, message)).await;
        let Some(said) = said else {
            self.drop_stopped(id, entry_id).await;
            return;
        };
        let text = pane::typed_text(&said.prompt);
        let pictures = if self.links.get(id).is_some() {
            let pictures = self.pictures(id, &said.files).await;
            if given_up() {
                self.drop_stopped(id, entry_id).await;
                return;
            }
            pictures
        } else {
            Vec::new()
        };
        let ready = self.with(id, |s| {
            match s.steers.iter_mut().find(|p| p.entry_id == entry_id) {
                Some(p) => {
                    p.text = Some(normalize(&text));
                    p.typed = Some(text.clone());
                    true
                }
                None => false,
            }
        });
        // Given up meanwhile (Claude Code started again, the turn ended
        // idle): whoever gave it up said so in the Chat.
        if ready != Some(true) {
            return;
        }
        // Saved before it is typed: a worker that restarts in between knows
        // Claude Code's copy of it.
        self.save_state();
        // Typed even when the turn is being stopped: Claude Code then runs it
        // after the interruption, as the terminal does with a queued message.
        // Not while a dialog has the keys: the Stop ends its wait, as that of
        // a message not typed yet (`behind.rs`).
        let given_up = || {
            self.with(id, |s| {
                !s.steers.iter().any(|p| p.entry_id == entry_id)
                    || s.stop_owed.is_some() && s.turn.as_ref().is_none_or(|t| t.stopping)
            }) != Some(false)
        };
        let typed = match (self.links.get(id), self.pane(id).filter(|p| p.alive())) {
            (Some(open), _) => {
                let content = crate::cli::link::pictures::with_text(pictures, text, None);
                let person = matches!(source, Source::Person);
                let said = self.say_steer(id, &open, entry_id, content, person);
                match said {
                    // Reported lost already, or stopped before it went out.
                    Ok(false) => return self.stopped_before_read(id).await,
                    Ok(true) => self.make_room(id, &open),
                    Err(_) => {}
                }
                said.map_err(|_| "Claude Code just ended".to_string())
            }
            (None, Some(p)) if !free(&p.screen()) => Err("Claude Code shows a dialog".to_string()),
            (None, Some(p)) => {
                let waited = matches!(source, Source::Behind);
                let entered = if self.clear_prompt(id, &p, waited, given_up).await {
                    p.paste_and_enter(&text, given_up).await
                } else {
                    Ok(false)
                };
                self.with(id, |s| p.note_paste(&text, &mut s.pasted));
                self.save_state();
                entered.map_err(|e| e.to_string())
            }
            (None, None) => Err("no terminal is attached to Claude Code".to_string()),
        };
        let error = match typed {
            Ok(true) => {
                tracing::info!(session = %id, entry = %entry_id, "the message is typed into Claude Code");
                return;
            }
            Ok(false) => {
                "it was stopped under a dialog, or the person's words stand there since".to_string()
            }
            Err(error) => error,
        };
        let end = self
            .with(id, |s| {
                let at = s.steers.iter().position(|p| p.entry_id == entry_id)?;
                s.steers.remove(at);
                // Sent again, it would be kept from them again.
                let kept = s.kept.load(Ordering::SeqCst);
                let said = if kept { THEIR_WORDS } else { LOST };
                let end = s.steers.is_empty() && s.turn.as_ref().is_some_and(|t| t.held);
                Some((end, said))
            })
            .flatten();
        // Claude Code took it meanwhile, sent in the terminal, or whoever gave
        // it up said so in the Chat.
        let Some((end, said)) = end else {
            return;
        };
        tracing::warn!(session = %id, entry = %entry_id, %error, "typing a message sent into the turn failed");
        self.save_state();
        self.notice(id, said).await;
        if end {
            self.end_turn(id, "completed", json!({}), false).await;
        }
    }

    /// A restart may have given it up while its text was saved.
    pub(crate) fn say_steer(
        &self,
        id: &str,
        open: &crate::cli::link::open::Open,
        entry_id: &str,
        text: impl Into<Value>,
        person: bool,
    ) -> Result<bool, crate::cli::link::connection::Failed> {
        open.say_from(None, text, person, || {
            self.with(id, |s| {
                // Behind a Stop it would run as the next prompt.
                let goes_on = s.turn.as_ref().is_some_and(|turn| !turn.stopping);
                goes_on && s.steers.iter().any(|p| p.entry_id == entry_id)
            }) == Some(true)
        })
    }

    /// Drops the message `entry_id`, whose files were still coming when its
    /// turn was stopped, and says so. One given up before is said already.
    async fn drop_stopped(self: &Arc<Self>, id: &str, entry_id: &str) {
        let dropped = self.with(id, |s| {
            let before = s.steers.len();
            s.steers.retain(|p| p.entry_id != entry_id);
            s.steers.len() < before
        });
        if dropped == Some(true) {
            tracing::info!(session = %id, entry = %entry_id, "stopped before the files of a message sent into the turn were saved");
            self.save_state();
            self.notice(id, crate::cli::behind::STOPPED).await;
        }
    }

    /// A `queued_command` attachment: Claude Code took a prompt typed while
    /// it worked into its next model step. One the Chat sent is in the Chat
    /// already, where the harness put it.
    pub fn on_queued_command(self: &Arc<Self>, id: &str, attachment: &Value) {
        if attachment["type"] != "queued_command" {
            return;
        }
        // A turn's own message may also reach Claude in the middle of
        // another answer. Its UUID still counts after this line scrolls
        // out of the part of the transcript read on restart.
        if let Some(uuid) = attachment["source_uuid"].as_str()
            && self.with(id, |s| s.way == crate::cli::link::way::Way::Stream) == Some(true)
            && let Some(turn) = self.links.said.take(uuid)
        {
            self.with(id, |s| {
                if let Some(current) = s.turn.as_mut().filter(|t| t.id == turn) {
                    current.prompt_seen = true;
                }
            });
            self.save_state();
            return;
        }
        let prompt = user_text(&attachment["prompt"]);
        let (taken, _) = self
            .with(id, |s| take_matching(&mut s.steers, &prompt))
            .unwrap_or_default();
        if taken.is_empty() {
            return;
        }
        self.save_state();
        for steer in taken {
            tracing::info!(session = %id, turn = %steer.turn_id, entry = %steer.entry_id, "Claude Code took the message sent into the turn at its next step");
        }
    }

    /// A prompt in the transcript, which may be messages the Chat sent into
    /// a turn that Claude Code runs as its next prompt (its turn ended, or
    /// was stopped, before it took them). Answers what of `text` is left for
    /// the caller to make a prompt of (typed in the terminal): None when all
    /// of it was such messages.
    pub async fn on_steered_prompt(self: &Arc<Self>, id: &str, text: &str) -> Option<String> {
        let found = self
            .with(id, |s| {
                let (taken, rest) = take_matching(&mut s.steers, text);
                if taken.is_empty() {
                    return None;
                }
                let running = match s.turn.as_mut() {
                    Some(turn) => {
                        turn.held = false;
                        true
                    }
                    None => false,
                };
                Some((running, rest))
            })
            .flatten();
        let Some((running, rest)) = found else {
            return Some(text.to_string());
        };
        self.save_state();
        if !rest.is_empty() {
            // Claude Code ran them with a prompt typed in the terminal: that
            // one opens a turn of its own, which follows them too.
            tracing::info!(session = %id, "Claude Code runs messages sent into the turn with a prompt typed in the terminal");
            return Some(rest);
        }
        if running {
            tracing::info!(session = %id, "Claude Code runs the message sent into the turn as its next prompt; the turn goes on");
        } else {
            tracing::info!(session = %id, "Claude Code runs the message sent into a stopped turn; opening a turn to follow it");
            self.wake(id, AFTER_STOP).await;
        }
        None
    }

    /// Gives up the messages still on their way in `id` (they will not
    /// reach Claude Code: it started again, exited, sits idle), and says so
    /// in the Chat. How many there were.
    pub async fn give_up_steers(self: &Arc<Self>, id: &str, why: &str) -> usize {
        let lost = self
            .with(id, |s| std::mem::take(&mut s.steers).len())
            .unwrap_or(0);
        if lost > 0 {
            tracing::warn!(session = %id, lost, why, "messages sent into the turn never reached Claude Code");
            self.save_state();
            self.notice(id, LOST).await;
        }
        lost
    }

    /// The person stopped the turn before Claude Code read these: they do not
    /// run, and the Chat says so. Not one sent into the turn that runs by now.
    pub(crate) async fn stopped_before_read(self: &Arc<Self>, id: &str) {
        let lost: Vec<Steer> = self
            .with(id, |s| {
                let now = s.turn.as_ref().filter(|turn| !turn.stopping);
                let now = now.map(|turn| turn.id.clone());
                let (on, lost) = std::mem::take(&mut s.steers)
                    .into_iter()
                    .partition(|steer| now.as_ref() == Some(&steer.turn_id));
                s.steers = on;
                lost
            })
            .unwrap_or_default();
        if !lost.is_empty() {
            tracing::info!(session = %id, count = lost.len(), "messages sent into the stopped turn were not read, and do not run");
            self.save_state();
            self.notice(id, LOST).await;
        }
    }

    /// After a restart, the messages on their way that were never typed
    /// (the worker stopped while it saved their attachments): given up and
    /// said in the Chat.
    pub async fn give_up_untyped_steers(self: &Arc<Self>, id: &str) {
        let lost = self
            .with(id, |s| {
                let before = s.steers.len();
                s.steers.retain(|p| p.text.is_some());
                before - s.steers.len()
            })
            .unwrap_or(0);
        if lost > 0 {
            tracing::warn!(session = %id, lost, "messages sent into the turn were not typed before the worker stopped");
            self.save_state();
            self.notice(id, LOST).await;
        }
    }

    /// At the start, before the transcript is skipped to its end, what it says
    /// from while the worker was away: the messages on their way that Claude
    /// Code took or ran are not any more, and the one typed last may not be put
    /// back (`put_back.rs`). Line by line, as when read live.
    pub fn messages_while_away(&self, id: &str, end: u64) {
        let waits = self.with(id, |s| {
            (s.typed.is_some() || !s.steers.is_empty()).then_some(s.offset)
        });
        let Some(offset) = waits.flatten().filter(|offset| end > *offset) else {
            return;
        };
        let Some(file) = self.jsonl_path(id) else {
            return;
        };
        let Ok(bytes) = crate::cli::mirror::read_at(&file, offset, end - offset) else {
            return;
        };
        let taken = self.with(id, |s| {
            let mut taken = Vec::new();
            for line in String::from_utf8_lossy(&bytes).lines() {
                if let Ok(entry) = serde_json::from_str(line) {
                    crate::cli::put_back::follow(s, &entry);
                    taken.extend(take_shown(&mut s.steers, &entry));
                }
            }
            taken
        });
        for steer in taken.unwrap_or_default() {
            tracing::info!(session = %id, turn = %steer.turn_id, entry = %steer.entry_id, "Claude Code took a message sent into the turn while the worker was away");
        }
    }
}

/// The messages on their way that `entry`, a line of the transcript, shows
/// Claude Code took (an attachment) or ran (a prompt), taken out of `steers`.
fn take_shown(steers: &mut Vec<Steer>, entry: &Value) -> Vec<Steer> {
    let prompt = match entry["type"].as_str() {
        Some("attachment") if entry["attachment"]["type"] == "queued_command" => {
            user_text(&entry["attachment"]["prompt"])
        }
        Some("user") if entry["isMeta"] != true => user_text(&entry["message"]["content"]),
        _ => return Vec::new(),
    };
    take_matching(steers, &prompt).0
}

/// Claude Code's turn was interrupted (a Stop), or ended while the worker
/// was away: what it had queued runs right after, or never. The messages
/// still on their way hold no later turn end ([`idle`] gives them up at the
/// next), and are still matched when Claude Code runs them.
pub(crate) fn turn_ended(s: &mut Sess) {
    for steer in &mut s.steers {
        steer.held = true;
    }
}

/// Why a message cannot go into the turn `turn_id` of `s` now, or None.
pub(crate) fn refusal(s: &Sess, turn_id: &str) -> Option<&'static str> {
    if s.parent.is_some() {
        return Some("the conversation is a sub-agent's");
    }
    // It has the permission mode of whoever started it, and none of the
    // Chat's cards (`adopt.rs`).
    if s.outside {
        return Some("the turn runs in a Claude Code that the Chat did not start");
    }
    if s.launching.try_lock().is_err() {
        return Some("Claude Code is starting");
    }
    if !s.asks.is_empty() {
        return Some("a question card waits for its answer");
    }
    if crate::cli::message::waits(s) {
        return Some("a message from another conversation waits for its answer");
    }
    let Some(turn) = &s.turn else {
        return Some("no turn runs");
    };
    if turn.id != turn_id {
        return Some("another turn runs");
    }
    if turn.stopping {
        return Some("the turn is being stopped");
    }
    // Ended on Claude Code's sign-in error, it waits to run again on a
    // Claude Code that restarts (`accounts.rs`): nothing is typed into the
    // one that refused the sign-in, and the message waits for the new one.
    if turn.recovering {
        return Some("Claude Code restarts on its account's sign-in");
    }
    if turn.untyped || !turn.prompt_seen {
        return Some("the turn's own message has not reached Claude Code yet");
    }
    if turn.slash {
        return Some("the turn runs a command");
    }
    if !s.behind.is_empty() {
        return Some("earlier messages wait for Claude Code's question");
    }
    None
}

/// Why `message` is not typed into a running turn, or None. One that starts
/// with a `/` runs as a turn of its own, a command or not: Claude Code trims
/// what it queues, and reads a command in it whatever comes before the `/`.
/// So does one that starts with a `!`: the shell runs it, and what Claude
/// Code writes for it (`<bash-input>`) doesn't say which message it was.
pub(crate) fn message_refusal(message: &Value) -> Option<&'static str> {
    let blocks: Vec<Value> = match message {
        Value::String(text) => vec![json!({ "type": "text", "text": text })],
        _ => match &message["content"] {
            Value::String(text) => vec![json!({ "type": "text", "text": text })],
            Value::Array(blocks) => blocks.clone(),
            _ => Vec::new(),
        },
    };
    let words: String = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let words = pane::seen(&words);
    let words = words.trim();
    let attached = blocks
        .iter()
        .any(|b| b["type"] == "image" || b["type"] == "file");
    if words.is_empty() && !attached {
        return Some("the message is empty");
    }
    if words.starts_with('/') {
        return Some("a slash command runs as a turn of its own");
    }
    if words.starts_with('!') {
        return Some("a shell command runs as a turn of its own");
    }
    None
}

/// A message's text as it is compared, typed or in the transcript, where
/// Claude Code may write it in another form: it breaks and trims lines, keeps
/// a joiner or not, writes a letter and its accent as one character (NFC) and
/// a `<pasted_content>` of the person's own as `<\pasted_content>`.
fn normalize(text: &str) -> String {
    static OWN_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<\\(\s*/?\s*pasted_content\b)").unwrap());
    let text: String = text.chars().filter(|c| pane::draws(*c)).nfc().collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    OWN_TAG.replace_all(&words.join(" "), "<$1").into_owned()
}

/// `steer` as the state file has it: an earlier version of the worker saved
/// its text in another form than the one compared now.
pub(crate) fn restored(mut steer: Steer) -> Steer {
    steer.text = steer.text.map(|text| normalize(&text));
    steer
}

/// `text`, a prompt in the transcript, without the tags Claude Code puts
/// around what it takes for pasted (2.1.355: four lines or more, or some 800
/// characters): each in a line of its own, with four hexadecimal digits.
fn unwrapped(text: &str) -> Cow<'_, str> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^</?pasted_content id="[0-9a-f]{4}">(?:\n|$)"#).unwrap()
    });
    TAG.replace_all(text, "")
}

/// Whether `said`, a prompt in the transcript, is `typed` and nothing else.
pub(crate) fn says(said: &str, typed: &str) -> bool {
    let typed = normalize(typed);
    [said, &*unwrapped(said)]
        .iter()
        .any(|said| normalize(said) == typed)
}

/// The messages on their way that `text`, a prompt in the transcript, is, each
/// as it was typed; None when it has more.
pub(crate) fn sent_into_the_turn(steers: &[Steer], text: &str) -> Option<Vec<String>> {
    let (taken, rest) = take_matching(&mut steers.to_vec(), text);
    if taken.is_empty() || !rest.is_empty() {
        return None;
    }
    taken.into_iter().map(|steer| steer.typed).collect()
}

/// Takes the messages on their way that `text` is, or has: one, or several
/// typed one after another that Claude Code ran as one prompt, a line or
/// more each, maybe with lines typed in the terminal among them. Answers
/// them, in the order they were taken, and the lines left (empty when
/// `text` was all theirs). None matches a prompt typed in the terminal,
/// which is left whole.
pub(crate) fn take_matching(steers: &mut Vec<Steer>, text: &str) -> (Vec<Steer>, String) {
    if steers.is_empty() {
        return (Vec::new(), text.to_string());
    }
    // As it is too: a version that wraps nothing (2.1.300) leaves tags of the
    // person's own as they were typed.
    let without_tags = unwrapped(text);
    let mut readings = vec![text, &*without_tags];
    readings.dedup();
    if let Some(taken) = readings.iter().find_map(|said| take_whole(steers, said)) {
        return (taken, String::new());
    }
    // Some of its lines theirs: as it is read with more of them, and without
    // the tags (the last) when that is the same, for a tag of Claude Code's is
    // no line typed in the terminal.
    let (mut found, rest) = readings
        .iter()
        .map(|said| find_lines(steers, said))
        .max_by_key(|(found, _)| found.len())
        .unwrap_or_default();
    if found.is_empty() {
        return (Vec::new(), text.to_string());
    }
    found.sort_unstable();
    let taken = found
        .iter()
        .rev()
        .map(|&index| steers.remove(index))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (taken, rest)
}

/// What was typed for `steer`, as it is compared. None before it is, and for
/// one with nothing to read: a prompt without words is no message.
fn typed_for(steer: &Steer) -> Option<&str> {
    steer.text.as_deref().filter(|text| !text.is_empty())
}

/// The messages that `said` is, all of it: one, or a run of them from the
/// oldest, however Claude Code joined them.
fn take_whole(steers: &mut Vec<Steer>, said: &str) -> Option<Vec<Steer>> {
    let whole = normalize(said);
    if let Some(at) = steers
        .iter()
        .position(|p| typed_for(p) == Some(whole.as_str()))
    {
        return Some(vec![steers.remove(at)]);
    }
    let mut left = whole.as_str();
    let mut count = 0;
    for steer in steers.iter() {
        let Some(after) = typed_for(steer).and_then(|t| left.strip_prefix(t)) else {
            break;
        };
        left = after.trim_start();
        count += 1;
        if left.is_empty() {
            break;
        }
    }
    (count > 1 && left.is_empty()).then(|| steers.drain(..count).collect())
}

/// Which of `steers` some lines of `said` are, and the other lines, typed in
/// the terminal.
fn find_lines(steers: &[Steer], said: &str) -> (Vec<usize>, String) {
    let lines: Vec<&str> = said.lines().collect();
    let mut found = Vec::new();
    let mut rest = Vec::new();
    let mut at = 0;
    'line: while at < lines.len() {
        for (index, steer) in steers.iter().enumerate() {
            let Some(typed) = typed_for(steer) else {
                continue;
            };
            if found.contains(&index) {
                continue;
            }
            // The lines from `at` on that are this message, if any are.
            let mut so_far = String::new();
            for (end, line) in lines.iter().enumerate().skip(at) {
                let line = normalize(line);
                if !so_far.is_empty() && !line.is_empty() {
                    so_far.push(' ');
                }
                so_far.push_str(&line);
                if so_far == typed {
                    found.push(index);
                    at = end + 1;
                    continue 'line;
                }
                if !typed.starts_with(so_far.as_str()) {
                    break;
                }
            }
        }
        rest.push(lines[at]);
        at += 1;
    }
    (found, rest.join("\n").trim().to_string())
}

/// What a `turn_duration` (Claude Code's turn ended) means for the Chat.
#[derive(Debug, PartialEq)]
pub(crate) enum Idle {
    /// No Chat turn runs: the one on its way ends as soon as it starts.
    NoTurn,
    /// The turn's message is not typed yet: what ended came before it.
    Before,
    /// The Chat turn ends.
    End,
    /// A message sent into the turn is on its way: Claude Code runs it next,
    /// and the turn goes on.
    Hold,
    /// Messages a turn end already waited for never showed: given up, and
    /// the turn ends.
    Lost(usize),
}

/// The Chat's side of a `turn_duration` in `s`. A message on its way holds
/// one turn end: Claude Code runs it right after, or it never reached
/// Claude Code (a restart) and is given up at the next.
pub(crate) fn idle(s: &mut Sess) -> Idle {
    let Some(turn) = s.turn.as_mut() else {
        s.ended_without_turn = true;
        return Idle::NoTurn;
    };
    if turn.untyped && !turn.stopping {
        return Idle::Before;
    }
    // Typed next, into this turn (`behind.rs`).
    if !s.behind.is_empty() && !turn.stopping {
        turn.held = true;
        return Idle::Hold;
    }
    if s.steers.is_empty() {
        return Idle::End;
    }
    if s.steers.iter().any(|p| !p.held) {
        for steer in &mut s.steers {
            steer.held = true;
        }
        turn.held = true;
        return Idle::Hold;
    }
    Idle::Lost(std::mem::take(&mut s.steers).len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Turn;

    fn running(turn_id: &str) -> Sess {
        let mut s = Sess::new("s1", "/tmp");
        let mut turn = Turn::new(turn_id, 1);
        turn.prompt_seen = true;
        s.turn = Some(turn);
        s
    }

    fn steer(entry: &str, text: Option<&str>) -> Steer {
        Steer {
            entry_id: entry.into(),
            turn_id: "t1".into(),
            text: text.map(str::to_string),
            typed: None,
            held: false,
        }
    }

    // Prevents: a message typed into a turn Claude Code cannot take it in
    // (a stopped one, one whose own prompt is not in yet, a command's
    // screen, a sub-agent's conversation): it waits in the queue instead.
    // `Sess` starts its write chain on the runtime.
    #[tokio::test]
    async fn only_a_running_typed_turn_takes_a_message() {
        let s = running("t1");
        assert_eq!(refusal(&s, "t1"), None);
        assert_eq!(refusal(&s, "t0"), Some("another turn runs"));

        let mut s = running("t1");
        s.turn = None;
        assert_eq!(refusal(&s, "t1"), Some("no turn runs"));

        for change in [
            |t: &mut Turn| t.stopping = true,
            |t: &mut Turn| t.untyped = true,
            |t: &mut Turn| t.prompt_seen = false,
            |t: &mut Turn| t.slash = true,
        ] {
            let mut s = running("t1");
            change(s.turn.as_mut().unwrap());
            assert!(refusal(&s, "t1").is_some());
        }

        let mut s = running("t1");
        s.parent = Some("main".into());
        assert_eq!(refusal(&s, "t1"), Some("the conversation is a sub-agent's"));

        let s = running("t1");
        let launching = s.launching.clone();
        let _held = launching.try_lock().unwrap();
        assert_eq!(refusal(&s, "t1"), Some("Claude Code is starting"));
    }

    // Prevents: a message typed into the Claude Code that refused its
    // sign-in while tmux is asked where the account's sign-in lives (the
    // turn's prompt was seen, its terminal shows no dialog), then lost when
    // it restarts: it waits in the queue until the turn runs again.
    // `Sess` starts its write chain on the runtime.
    #[tokio::test]
    async fn a_turn_waiting_to_run_again_after_a_sign_in_error_refuses_a_message() {
        let mut s = running("t1");
        s.turn.as_mut().unwrap().recovering = true;
        assert_eq!(
            refusal(&s, "t1"),
            Some("Claude Code restarts on its account's sign-in")
        );
        // Once its message is typed again, it takes messages as before.
        s.turn.as_mut().unwrap().recovering = false;
        assert_eq!(refusal(&s, "t1"), None);
    }

    // Prevents: a message typed while Claude Code waits on a question card
    // (its Enter would land in the hook's wait), instead of answering the
    // card in a turn of its own.
    // `Sess` starts its write chain on the runtime.
    #[tokio::test]
    async fn a_card_waiting_for_its_answer_refuses_a_message() {
        let mut s = running("t1");
        s.asks.push((
            "q1".into(),
            crate::cli::sess::Pending {
                request: Value::Null,
                tx: None,
            },
        ));
        assert_eq!(
            refusal(&s, "t1"),
            Some("a question card waits for its answer")
        );
    }

    #[test]
    fn a_slash_command_or_an_empty_message_is_not_typed_into_a_turn() {
        assert_eq!(
            message_refusal(&json!({"role":"user","content":[{"type":"text","text":"/compact"}]})),
            Some("a slash command runs as a turn of its own")
        );
        // Prevents: one Claude Code answers itself, which the model never
        // reads and the Chat says is lost.
        for text in ["/ x and more", "/", "/9x", "/日报", " \n/_x", "//"] {
            assert_eq!(
                message_refusal(&json!(text)),
                Some("a slash command runs as a turn of its own"),
                "{text:?}"
            );
        }
        // Prevents: a command the shell ran, said lost and sent again: it
        // runs twice.
        for text in ["!ls", " \n! ls", "\u{200b}!ls", "!"] {
            assert_eq!(
                message_refusal(&json!(text)),
                Some("a shell command runs as a turn of its own"),
                "{text:?}"
            );
        }
        assert_eq!(message_refusal(&json!("Ship it!\n!ls")), None);
        assert_eq!(
            message_refusal(&json!({"role":"user","content":[{"type":"text","text":"  "}]})),
            Some("the message is empty")
        );
        assert_eq!(
            message_refusal(&json!("\u{200b}/compact")),
            Some("a slash command runs as a turn of its own")
        );
        assert_eq!(
            message_refusal(&json!("\u{200b}")),
            Some("the message is empty")
        );
        assert_eq!(message_refusal(&json!("end with BANANA")), None);
        assert_eq!(message_refusal(&json!("see /tmp or a/b")), None);
        assert_eq!(
            message_refusal(
                &json!({"role":"user","content":[{"type":"image","attachment_id":"a1"}]})
            ),
            None
        );
    }

    // Prevents: the transcript's copy of a message the Chat has already made
    // into a second row, or a terminal prompt taken for one.
    #[test]
    fn a_message_is_matched_by_its_text() {
        let mut steers = vec![steer("e1", Some("end with BANANA")), steer("e2", None)];
        assert_eq!(
            take_matching(&mut steers, "typed in the terminal"),
            (Vec::new(), "typed in the terminal".to_string())
        );
        // Not typed yet: nothing in the transcript can be it.
        assert!(take_matching(&mut steers, "").0.is_empty());
        let (taken, rest) = take_matching(&mut steers, "  end with\nBANANA ");
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].entry_id, "e1");
        assert_eq!(rest, "");
        assert_eq!(steers.len(), 1);
        assert!(take_matching(&mut steers, "end with BANANA").0.is_empty());
    }

    // Prevents: two messages Claude Code ran as one prompt made into a
    // prompt typed in the terminal.
    #[test]
    fn messages_run_as_one_prompt_are_all_taken() {
        let mut steers = vec![
            steer("e1", Some("first")),
            steer("e2", Some("second one")),
            steer("e3", Some("third")),
        ];
        let (taken, rest) = take_matching(&mut steers, "first second one");
        assert_eq!(entries(&taken), ["e1", "e2"]);
        assert_eq!(rest, "");
        assert_eq!(steers.len(), 1);
        // Not a message that only starts a line.
        assert!(take_matching(&mut steers, "third and more").0.is_empty());
    }

    fn entries(steers: &[Steer]) -> Vec<&str> {
        steers.iter().map(|s| s.entry_id.as_str()).collect()
    }

    // Prevents: messages Claude Code ran in one prompt with a line typed in
    // the terminal left on their way (none matched the whole prompt): the
    // Chat showed them a second time in that prompt's row, and the turn
    // waited for them, then said them lost.
    #[test]
    fn messages_run_with_a_prompt_typed_in_the_terminal_are_taken_from_it() {
        let mut steers = vec![
            steer("e1", Some("end with BANANA")),
            steer("e2", Some("and with PEAR")),
            steer("e3", Some("never shown")),
        ];
        let (taken, rest) = take_matching(
            &mut steers,
            "end with\nBANANA\nlook at main.rs\nthen at lib.rs\nand with PEAR",
        );
        assert_eq!(entries(&taken), ["e1", "e2"]);
        assert_eq!(rest, "look at main.rs\nthen at lib.rs");
        assert_eq!(entries(&steers), ["e3"]);

        // One message after a line typed in the terminal.
        let mut steers = vec![steer("e1", Some("end with BANANA"))];
        let (taken, rest) = take_matching(&mut steers, "fix the build\nend with BANANA");
        assert_eq!(entries(&taken), ["e1"]);
        assert_eq!(rest, "fix the build");
    }

    fn typed(entry: &str, text: &str) -> Steer {
        steer(entry, Some(&normalize(&pane::typed_text(text))))
    }

    // Prevents: a message Claude Code writes in another form than it was
    // typed taken for one typed in the terminal: a second row and a second
    // turn, or the Chat saying that it did not reach Claude Code. Each pair
    // is what 2.1.355 wrote for it, at a step or as its next prompt.
    #[test]
    fn a_message_is_matched_in_the_form_claude_code_writes_it() {
        let long = "The backup ran last night and nobody looked at it. ".repeat(17);
        for (sent, written) in [
            (
                "Also check:\n- one\n- two\n- three",
                "<pasted_content id=\"d1ac\">\nAlso check:\n- one\n- two\n- three\n</pasted_content id=\"d1ac\">",
            ),
            (
                "\n\n  one\n\n  two\n\nthree\n\n",
                "<pasted_content id=\"484f\">\n\n\n  one\n\n  two\n\nthree\n\n\n</pasted_content id=\"484f\">",
            ),
            (
                &long,
                &format!("<pasted_content id=\"04a8\">\n{long}\n</pasted_content id=\"04a8\">"),
            ),
            // One character for a letter and its accent, two for a letter
            // and its nukta.
            ("cafe\u{301} e aca\u{303}o", "caf\u{e9} e ac\u{e3}o"),
            ("\u{95c}\u{93e}", "\u{921}\u{93c}\u{93e}"),
            // A version that keeps fewer joiners.
            ("👩\u{200d}🚀 می\u{200c}خواهم", "👩🚀 میخواهم"),
            // The person's own tags.
            (
                "What does <pasted_content id=\"x\">this</pasted_content> do?",
                "What does <\\pasted_content id=\"x\">this<\\/pasted_content> do?",
            ),
            ("Is it < Pasted_Content>?", "Is it <\\ Pasted_Content>?"),
            ("Is it <\\pasted_content>?", "Is it <\\pasted_content>?"),
            (
                "<pasted_content id=\"d1ac\">\na\nb\n</pasted_content id=\"d1ac\">",
                "<pasted_content id=\"484f\">\n<\\pasted_content id=\"d1ac\">\na\nb\n<\\/pasted_content id=\"d1ac\">\n</pasted_content id=\"484f\">",
            ),
        ] {
            let mut steers = vec![typed("e1", sent)];
            let (taken, rest) = take_matching(&mut steers, written);
            assert_eq!(entries(&taken), ["e1"], "{sent:?}");
            assert_eq!(rest, "", "{sent:?}");
        }
    }

    // Prevents: a message with the tags of a paste in it, copied from a
    // transcript, not known in 2.1.300, which wraps none and writes them as
    // they were typed: a second turn, or the Chat saying that it was lost.
    #[test]
    fn a_message_with_the_tags_in_it_is_matched_where_nothing_is_wrapped() {
        let own = "<pasted_content id=\"d1ac\">\na\nb\n</pasted_content id=\"d1ac\">";
        for (written, left) in [
            (own.to_string(), ""),
            (format!("{own}\nand one more"), ""),
            (
                format!("typed in the terminal\n{own}"),
                "typed in the terminal",
            ),
        ] {
            let mut steers = vec![typed("e1", own), typed("e2", "and one more")];
            let (taken, rest) = take_matching(&mut steers, &written);
            assert_eq!(taken[0].entry_id, "e1", "{written:?}");
            assert_eq!(rest, left, "{written:?}");
        }
        // Another message after the line typed in the terminal.
        let mut steers = vec![typed("e1", own), typed("e2", "ok then")];
        let (taken, rest) = take_matching(&mut steers, &format!("{own}\ntyped here\nok then"));
        assert_eq!(entries(&taken), ["e1", "e2"]);
        assert_eq!(rest, "typed here");
        // One that is only a tag.
        let mut steers = vec![typed("e1", "<pasted_content id=\"d1ac\">")];
        let (taken, _) = take_matching(&mut steers, "<pasted_content id=\"d1ac\">");
        assert_eq!(entries(&taken), ["e1"]);
    }

    // Prevents: one of two messages taken for the other: Claude Code puts no
    // `\` in a word that only begins like its tag, so this one is the
    // person's.
    #[test]
    fn a_backslash_before_another_word_is_the_persons() {
        let mut steers = vec![
            typed("e1", "Is it <\\pasted_contents>?"),
            typed("e2", "Is it <pasted_contents>?"),
        ];
        let (taken, _) = take_matching(&mut steers, "Is it <pasted_contents>?");
        assert_eq!(entries(&taken), ["e2"]);
    }

    // Prevents: a prompt with no words (a picture pasted in the terminal, an
    // empty paste) taken for a message.
    #[test]
    fn a_prompt_with_nothing_to_read_is_no_message() {
        for text in [
            "",
            " \n\u{200b}",
            "<pasted_content id=\"d1ac\">\n\n</pasted_content id=\"d1ac\">",
        ] {
            let mut steers = vec![steer("e1", Some("")), steer("e2", Some("two"))];
            let (taken, rest) = take_matching(&mut steers, text);
            assert_eq!((taken.len(), rest.as_str()), (0, text));
        }
    }

    // Prevents: what the person typed in the terminal beside a message
    // Claude Code wrapped losing a tag of their own, or keeping Claude
    // Code's.
    #[test]
    fn only_claude_codes_own_tags_are_left_out_of_what_was_typed_in_the_terminal() {
        let mut steers = vec![typed("e1", "one\n\ntwo\nthree"), typed("e2", "five")];
        let own = "<pasted_content id=\"484f\"> and <pasted_content id=\"484f\">\n<pasted_content id=\"x\">";
        let (taken, rest) = take_matching(
            &mut steers,
            &format!(
                "explain <\\pasted_content> \n\n<pasted_content id=\"484f\">\none\n\ntwo\nthree\n</pasted_content id=\"484f\">\n\n{own}"
            ),
        );
        assert_eq!(entries(&taken), ["e1"]);
        assert_eq!(rest, format!("explain <\\pasted_content> \n\n{own}"));
        // A paste in the terminal that has none of them is left whole.
        let pasted = "<pasted_content id=\"484f\">\none\ntwo\nthree\n</pasted_content id=\"484f\">";
        let (taken, rest) = take_matching(&mut steers, pasted);
        assert_eq!((taken.len(), rest.as_str()), (0, pasted));
        assert_eq!(entries(&steers), ["e2"]);
    }

    // Prevents: a turn that ends while a message sent into it is on its way
    // (taken just as Claude Code went idle), which Claude Code then runs as
    // a prompt typed in the terminal: a second row and a second turn.
    // `Sess` starts its write chain on the runtime.
    #[tokio::test]
    async fn a_turn_end_waits_once_for_a_message_on_its_way() {
        let mut s = running("t1");
        assert_eq!(idle(&mut s), Idle::End);

        let mut s = running("t1");
        s.steers.push(steer("e1", Some("end with BANANA")));
        assert_eq!(idle(&mut s), Idle::Hold);
        assert!(s.turn.as_ref().unwrap().held);
        // A second end with the same message still not shown: it never
        // reached Claude Code.
        assert_eq!(idle(&mut s), Idle::Lost(1));
        assert!(s.steers.is_empty());

        // One that waited for a question, typed next into the turn that
        // answered it: what ends now is the work the question interrupted.
        let mut s = running("t1");
        s.behind.push(
            serde_json::from_value(json!({ "message": { "role": "user", "content": "go on" } }))
                .unwrap(),
        );
        assert_eq!(idle(&mut s), Idle::Hold);
        assert_eq!(idle(&mut s), Idle::Hold);
        assert_eq!(
            refusal(&s, "t1"),
            Some("earlier messages wait for Claude Code's question")
        );

        // The end of the work before the turn's message, not typed yet.
        let mut s = running("t1");
        s.turn.as_mut().unwrap().untyped = true;
        assert_eq!(idle(&mut s), Idle::Before);
        s.turn.as_mut().unwrap().stopping = true;
        assert_eq!(idle(&mut s), Idle::End);

        let mut s = running("t1");
        s.turn = None;
        assert_eq!(idle(&mut s), Idle::NoTurn);
        assert!(s.ended_without_turn);
    }

    // Prevents: a message taken as Claude Code goes idle lost, or run twice.
    // Either the turn end is read first (the turn is gone and the message
    // is refused, so the harness queues it) or the message is recorded
    // first (the end holds the turn, and Claude Code's next prompt is it).
    #[tokio::test]
    async fn a_message_taken_as_claude_code_goes_idle_runs_once_in_the_same_turn() {
        let dir = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(dir.path());
        w.world().sessions.insert("s1".into(), running("t1"));

        // Recorded first.
        w.with("s1", |s| {
            assert_eq!(refusal(s, "t1"), None);
            s.steers.push(steer("e1", Some("end with BANANA")));
        });
        assert_eq!(w.with("s1", idle), Some(Idle::Hold));
        // Claude Code runs it as its next prompt: no row, no turn of its own.
        assert_eq!(w.on_steered_prompt("s1", "end with BANANA").await, None);
        w.with("s1", |s| {
            assert!(s.steers.is_empty());
            let turn = s.turn.as_ref().unwrap();
            assert_eq!(turn.id, "t1");
            assert!(!turn.held);
            assert!(s.external.is_empty());
        });
        // That prompt's own end ends the turn.
        assert_eq!(w.with("s1", idle), Some(Idle::End));

        // The turn end first: the worker took the turn, and refuses.
        w.with("s1", |s| s.turn = None);
        assert_eq!(
            w.with("s1", |s| refusal(s, "t1")),
            Some(Some("no turn runs"))
        );
    }

    // Prevents: the attachment Claude Code writes when its model takes a
    // message leaving it on its way, which would hold the turn's end.
    #[tokio::test]
    async fn a_message_taken_at_a_model_step_is_no_longer_on_its_way() {
        let dir = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(dir.path());
        w.world().sessions.insert("s1".into(), running("t1"));
        w.with("s1", |s| {
            s.steers.push(steer("e1", Some("end with BANANA")))
        });

        w.on_queued_command(
            "s1",
            &json!({ "type": "queued_command", "prompt": "end with BANANA",
                "commandMode": "prompt", "origin": { "kind": "human" } }),
        );

        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
        assert_eq!(w.with("s1", idle), Some(Idle::End));
        // A prompt typed in the terminal is not taken for it.
        assert_eq!(
            w.on_steered_prompt("s1", "something else").await.as_deref(),
            Some("something else")
        );
    }

    // Prevents: a message the harness hands over while nothing can type it
    // (no terminal) recorded as on its way.
    #[tokio::test]
    async fn without_a_terminal_a_message_is_refused_and_not_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(dir.path());
        w.world().sessions.insert("s1".into(), running("t1"));
        let request = json!({ "session_id": "s1", "turn_id": "t1", "harness": "claude-code",
            "user_entry_id": "e1", "message": "end with BANANA" });

        // Starting: the turns it left running are not picked up yet.
        assert_eq!(w.on_steer(request.clone()).await["accepted"], false);
        w.mark_resumed();
        let mut request = request;
        request["said"] = json!("[Said aloud here.]");
        let answer = w.on_steer(request).await;

        assert_eq!(answer["accepted"], false);
        assert_eq!(answer["reason"], "no terminal is attached to Claude Code");
        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
        // The harness keeps it for the turn that the message starts.
        assert_eq!(w.with("s1", |s| s.said.clone()), Some(None));
    }

    // Prevents: a message on its way to a Claude Code that is started again
    // (another model, an exit) dropped without a word: the Chat shows it,
    // and Claude Code never read it.
    #[tokio::test]
    async fn starting_claude_code_again_says_the_messages_on_their_way_are_lost() {
        use crate::cli::worker::tests_support::{notices, record_calls, worker};
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // A `claude` that starts a background session and lists it; its
        // terminal ends at once.
        std::fs::write(
            dir.path().join("claude.sh"),
            r#"case "$1" in
--bg) echo "backgrounded · ab12cd34" ;;
agents) echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"ab12cd34-0000","status":"idle"}]' ;;
esac
"#,
        )
        .unwrap();
        let bin = dir.path().join("claude");
        std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        let mut s = Sess::new("s1", &dir.path().display().to_string());
        s.steers.push(steer("e1", Some("end with BANANA")));
        w.world().sessions.insert("s1".into(), s);

        let want = crate::cli::sess::Want {
            model: Some("claude-haiku-5-5".into()),
            effort: None,
            skip_permissions: None,
            auto_compact: None,
        };
        // Its terminal shows no prompt: the launch fails after the start.
        assert!(w.ensure_claude("s1", &want).await.is_err());

        assert_eq!(
            w.with("s1", |s| s.bg.clone()),
            Some(Some("ab12cd34".into()))
        );
        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
        assert!(notices(&w).iter().any(|n| n == LOST), "{:?}", notices(&w));
    }

    /// A conversation whose terminal is a stand-in for `claude attach`: a
    /// script that writes every byte typed into it to `typed` in `dir`.
    fn typing_into_a_file(dir: &std::path::Path) -> (Arc<Worker>, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let typed = dir.join("typed");
        let script = dir.join("claude");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n/bin/stty raw -echo\nexec /bin/cat > '{}'\n",
                typed.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = crate::cli::worker::tests_support::worker(dir);
        w.mark_resumed();
        w.world().sessions.insert("s1".into(), running("t1"));
        let pane = crate::cli::pane::Pane::attach(&w.config, "bg1", Default::default()).unwrap();
        w.set_pane("s1", Some(pane));
        (w, typed)
    }

    // Prevents: a message with a character nobody sees, which is not typed,
    // told from Claude Code's copy of it: shown twice, in a turn of its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_message_is_known_by_what_was_typed() {
        let dir = tempfile::tempdir().unwrap();
        let (w, typed) = typing_into_a_file(dir.path());
        let answer = w
            .on_steer(json!({ "session_id": "s1", "turn_id": "t1",
                "harness": "claude-code", "user_entry_id": "e1",
                "message": "Call \u{202a}+55 11 5555-0100\u{202c} today",
                "said": "[Said aloud here.]" }))
            .await;
        assert_eq!(answer["accepted"], true);
        let said = w.take_said("s1", "Call +55 11 5555-0100 today");
        assert_eq!(said.as_deref(), Some("[Said aloud here.]"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let text = std::fs::read_to_string(&typed).unwrap_or_default();
            if text.ends_with('\r') {
                assert_eq!(text, "\u{1b}[200~Call +55 11 5555-0100 today\u{1b}[201~\r");
                break;
            }
            assert!(std::time::Instant::now() < deadline, "typed: {text:?}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let copy = "Call +55 11 5555-0100 today";
        assert_eq!(w.on_steered_prompt("s1", copy).await, None);
        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
    }

    // Prevents: two messages sent one right after the other typed into
    // Claude Code in the other order (each typing task raced for the
    // terminal), so Claude Code reads them reversed, and a prompt it makes
    // of both matches neither.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn messages_are_typed_in_the_order_they_were_taken() {
        let dir = tempfile::tempdir().unwrap();
        let (w, typed) = typing_into_a_file(dir.path());
        // Both taken on one of the runtime's threads, as the handlers are.
        let me = w.clone();
        let answers = tokio::spawn(async move {
            let mut answers = Vec::new();
            for (entry, text) in [("e1", "first message"), ("e2", "second message")] {
                answers.push(
                    me.on_steer(json!({ "session_id": "s1", "turn_id": "t1",
                        "harness": "claude-code", "user_entry_id": entry, "message": text }))
                        .await["accepted"]
                        .clone(),
                );
            }
            answers
        })
        .await
        .unwrap();
        assert_eq!(answers, [json!(true), json!(true)]);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let text = loop {
            let text = std::fs::read_to_string(&typed).unwrap_or_default();
            if text.contains("first message") && text.contains("second message") {
                break text;
            }
            assert!(std::time::Instant::now() < deadline, "typed: {text:?}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert!(
            text.find("first message") < text.find("second message"),
            "typed: {text:?}"
        );
    }
}
