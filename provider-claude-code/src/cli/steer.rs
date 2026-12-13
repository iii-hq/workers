//! A message the Chat sends while a turn runs, typed into Claude Code at
//! once (`claude-code::harness::steer`, chat-harnesses H24), as Claude
//! Code's own terminal does: Claude Code queues what is typed while it
//! works and hands it to the model at its next step.
//!
//! The harness has the message in the Chat transcript already (it appends
//! it once this worker takes it), so the transcript's copy of it must not
//! become a second row, nor a "prompt typed in the terminal" turn. Each one
//! taken is kept as a [`Steer`] until the transcript shows it, matched by
//! its text:
//!
//! - taken at a model step: a `queued_command` attachment (no user entry);
//! - Claude Code's turn ended first: it runs the message as its next prompt
//!   (a user entry), and the Chat turn, held open by its `turn_duration`
//!   ([`idle`]), goes on until that one ends;
//! - the turn was stopped first: Claude Code runs it after the interruption,
//!   as queued messages run after a Stop, and a turn opens to follow it.
//!
//! A question card waiting for its answer refuses it: the message waits in
//! the harness's queue, and once the asking turn has ended (it does when
//! the card opens) answers the card in a turn of its own, as the apps
//! expect a card's answer to arrive.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::cli::chat::user_text;
use crate::cli::pane;
use crate::cli::sess::{Sess, Steer};
use crate::cli::worker::Worker;

/// What the Chat says when Claude Code runs a message sent into a turn that
/// was stopped before Claude Code took it.
pub const AFTER_STOP: &str = "Claude Code goes on with the message you sent while it worked.";

/// What the Chat says when a message taken into a turn never reached
/// Claude Code's model.
pub const LOST: &str =
    "A message you sent while Claude Code worked did not reach it; send it again.";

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
        match self.pane(&id).filter(|p| p.alive()) {
            Some(p) if pane::shows_dialog(&p.screen()) => {
                return refuse("Claude Code shows a dialog");
            }
            Some(_) => {}
            None => return refuse("no terminal is attached to Claude Code"),
        }
        // Checked and recorded at once: a turn end the transcript shows now
        // either comes first (the turn is gone, refused) or finds the
        // message on its way and holds the turn (`idle`).
        let taken = self.with(&id, |s| {
            if let Some(why) = refusal(s, &turn_id) {
                return Err(why);
            }
            s.steers.push(Steer {
                entry_id: entry_id.clone(),
                turn_id: turn_id.clone(),
                text: None,
                held: false,
            });
            Ok(s.typing.clone())
        });
        let typing = match taken {
            Some(Ok(typing)) => typing,
            Some(Err(why)) => return refuse(why),
            None => return refuse("the conversation is not this worker's"),
        };
        tracing::info!(session = %id, turn = %turn_id, entry = %entry_id, "a message sent into the running turn; typing it");
        let me = self.clone();
        tokio::spawn(async move {
            let _typing = typing.lock().await;
            me.type_steer(&id, &entry_id, &message).await;
        });
        json!({ "accepted": true })
    }

    /// Types a message taken into the turn, its attachments saved first.
    /// One that cannot be typed is said in the Chat, which shows it already.
    async fn type_steer(self: &Arc<Self>, id: &str, entry_id: &str, message: &Value) {
        let text = self.prompt_for(id, message).await;
        let ready = self.with(id, |s| {
            match s.steers.iter_mut().find(|p| p.entry_id == entry_id) {
                Some(p) => {
                    p.text = Some(normalize(&text));
                    true
                }
                None => false,
            }
        });
        // Dropped meanwhile: Claude Code restarted, or the turn ended idle.
        if ready != Some(true) {
            return;
        }
        // Typed even when the turn is being stopped: Claude Code then runs it
        // after the interruption, as the terminal does with a queued message.
        let typed = match self.pane(id).filter(|p| p.alive()) {
            Some(p) if pane::shows_dialog(&p.screen()) => {
                Err("Claude Code shows a dialog".to_string())
            }
            Some(p) => p
                .paste_and_enter(&text, || false)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string()),
            None => Err("no terminal is attached to Claude Code".to_string()),
        };
        let error = match typed {
            Ok(()) => {
                tracing::info!(session = %id, entry = %entry_id, "the message is typed into Claude Code");
                return;
            }
            Err(error) => error,
        };
        tracing::warn!(session = %id, entry = %entry_id, %error, "typing a message sent into the turn failed");
        let end = self
            .with(id, |s| {
                s.steers.retain(|p| p.entry_id != entry_id);
                s.steers.is_empty() && s.turn.as_ref().is_some_and(|t| t.held)
            })
            .unwrap_or(false);
        self.notice(id, LOST).await;
        if end {
            self.end_turn(id, "completed", json!({}), false).await;
        }
    }

    /// A `queued_command` attachment: Claude Code took a prompt typed while
    /// it worked into its next model step. One the Chat sent is in the Chat
    /// already, where the harness put it.
    pub fn on_queued_command(&self, id: &str, attachment: &Value) {
        if attachment["type"] != "queued_command" {
            return;
        }
        let prompt = user_text(&attachment["prompt"]);
        let taken = self
            .with(id, |s| take_matching(&mut s.steers, &prompt))
            .unwrap_or_default();
        for steer in taken {
            tracing::info!(session = %id, turn = %steer.turn_id, entry = %steer.entry_id, "Claude Code took the message sent into the turn at its next step");
        }
    }

    /// A prompt in the transcript that is a message the Chat sent into a
    /// turn, which Claude Code runs as its next prompt (its turn ended, or
    /// was stopped, before it took it): true when it is, and nothing else
    /// is made of it.
    pub async fn on_steered_prompt(self: &Arc<Self>, id: &str, text: &str) -> bool {
        let running = self
            .with(id, |s| {
                if take_matching(&mut s.steers, text).is_empty() {
                    return None;
                }
                Some(match s.turn.as_mut() {
                    Some(turn) => {
                        turn.held = false;
                        true
                    }
                    None => false,
                })
            })
            .flatten();
        match running {
            None => false,
            Some(true) => {
                tracing::info!(session = %id, "Claude Code runs the message sent into the turn as its next prompt; the turn goes on");
                true
            }
            Some(false) => {
                tracing::info!(session = %id, "Claude Code runs the message sent into a stopped turn; opening a turn to follow it");
                self.wake(id, AFTER_STOP).await;
                true
            }
        }
    }
}

/// Why a message cannot go into the turn `turn_id` of `s` now, or None.
pub(crate) fn refusal(s: &Sess, turn_id: &str) -> Option<&'static str> {
    if s.parent.is_some() {
        return Some("the conversation is a sub-agent's");
    }
    if s.launching.try_lock().is_err() {
        return Some("Claude Code is starting");
    }
    if !s.asks.is_empty() {
        return Some("a question card waits for its answer");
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
    if turn.untyped || !turn.prompt_seen {
        return Some("the turn's own message has not reached Claude Code yet");
    }
    if turn.slash {
        return Some("the turn runs a command");
    }
    None
}

/// Why `message` is not typed into a running turn, or None. A slash
/// command runs as a turn of its own.
fn message_refusal(message: &Value) -> Option<&'static str> {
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
    let words = words.trim();
    let attached = blocks
        .iter()
        .any(|b| b["type"] == "image" || b["type"] == "file");
    if words.is_empty() && !attached {
        return Some("the message is empty");
    }
    if words.starts_with('/')
        && words
            .chars()
            .nth(1)
            .is_some_and(|c| c.is_ascii_alphabetic())
    {
        return Some("a slash command runs as a turn of its own");
    }
    None
}

/// A prompt's text as it is compared: Claude Code may break or trim lines.
fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Takes the messages on their way that `text` is: one, or several typed
/// one after another that Claude Code ran as one prompt. None matches a
/// prompt typed in the terminal.
pub(crate) fn take_matching(steers: &mut Vec<Steer>, text: &str) -> Vec<Steer> {
    let text = normalize(text);
    if text.is_empty() || steers.is_empty() {
        return Vec::new();
    }
    if let Some(at) = steers
        .iter()
        .position(|p| p.text.as_deref() == Some(text.as_str()))
    {
        return vec![steers.remove(at)];
    }
    let mut rest = text.as_str();
    let mut count = 0;
    for steer in steers.iter() {
        let Some(typed) = steer.text.as_deref() else {
            break;
        };
        match rest.strip_prefix(typed) {
            Some(after) => {
                rest = after.trim_start();
                count += 1;
                if rest.is_empty() {
                    break;
                }
            }
            None => break,
        }
    }
    if count > 1 && rest.is_empty() {
        steers.drain(..count).collect()
    } else {
        Vec::new()
    }
}

/// What a `turn_duration` (Claude Code's turn ended) means for the Chat.
#[derive(Debug, PartialEq)]
pub(crate) enum Idle {
    /// No Chat turn runs: the one on its way ends as soon as it starts.
    NoTurn,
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
        assert_eq!(
            message_refusal(&json!({"role":"user","content":[{"type":"text","text":"  "}]})),
            Some("the message is empty")
        );
        assert_eq!(message_refusal(&json!("end with BANANA")), None);
        assert_eq!(
            message_refusal(&json!({"role":"user","content":"/ alone is text"})),
            None
        );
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
        assert!(take_matching(&mut steers, "typed in the terminal").is_empty());
        // Not typed yet: nothing in the transcript can be it.
        assert!(take_matching(&mut steers, "").is_empty());
        let taken = take_matching(&mut steers, "  end with\nBANANA ");
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].entry_id, "e1");
        assert_eq!(steers.len(), 1);
        assert!(take_matching(&mut steers, "end with BANANA").is_empty());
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
        let taken = take_matching(&mut steers, "first\nsecond one");
        assert_eq!(
            taken
                .iter()
                .map(|s| s.entry_id.as_str())
                .collect::<Vec<_>>(),
            ["e1", "e2"]
        );
        assert_eq!(steers.len(), 1);
        // Only a whole run of them, from the oldest.
        assert!(take_matching(&mut steers, "third and more").is_empty());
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
        assert!(w.on_steered_prompt("s1", "end with BANANA").await);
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
        assert!(!w.on_steered_prompt("s1", "something else").await);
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
        let answer = w.on_steer(request).await;

        assert_eq!(answer["accepted"], false);
        assert_eq!(answer["reason"], "no terminal is attached to Claude Code");
        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
    }
}
