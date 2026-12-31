//! Claude Code's dialogs as Chat question cards (through the hooks).

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::cli::config::{NS, PROVIDER};
use crate::cli::ended::{Call, Ended};
use crate::cli::hooks::Abort;
use crate::cli::permission::{self, Decision, Place, Request};
use crate::cli::sess::{CardAnswer, Pending, Sess};
use crate::cli::turns::card_answer_json;
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

const ASK_FN: &str = "harness::ask";
const ASK_WAITING: &str = "Waiting for the person's answer.";
/// Question ids of folder-trust cards.
pub const TRUST_PREFIX: &str = "cc_trust_";
/// Question ids of terminal cards (D18).
pub const TERM_PREFIX: &str = "cc_term_";
/// A terminal card that offers the dialog's own options: a question to the
/// apps, as every `cc_q_` card is.
pub const TERM_CHOICE_PREFIX: &str = "cc_q_term_";

/// Whether a message sent while the cards `asks` wait is no answer to them:
/// they are about dialogs that take one of their options and nothing else, or
/// a sub-agent asks, whom the person does not write to here without the card's
/// heading, and it names no option. It waits behind them, as one sent before
/// they opened.
pub fn waits_behind(asks: &[(String, crate::cli::sess::Pending)], message: &Value) -> bool {
    let words = crate::cli::background::text_of(match message {
        Value::Object(o) => o.get("content").unwrap_or(message),
        _ => message,
    });
    !asks.is_empty()
        && asks.iter().all(|(question, card)| {
            let answers = crate::cli::ask::answers_from_message(&card.request, &words);
            let to_others = is_terminal_card(question)
                || (card.by_sub_agent && !crate::cli::ask::has_heading_of(&card.request, &words));
            to_others && crate::cli::ask::chosen(&json!({ "answers": answers })).is_none()
        })
}

/// How long a card looks for its Chat turn.
const TURN_FOR_CARD_MS: u64 = 15_000;

/// Whether a hook of Claude Code's waits on the card `question`: a permission
/// or a question.
pub(crate) fn is_hook_card(question: &str) -> bool {
    (question.starts_with("cc_p_") || question.starts_with("cc_q_")) && !is_terminal_card(question)
}

/// Whether `question` is a card the tick opened for a dialog with no card.
pub(crate) fn is_terminal_card(question: &str) -> bool {
    question.starts_with(TERM_PREFIX) || question.starts_with(TERM_CHOICE_PREFIX)
}
/// The notice for a message that waits behind a sub-agent's card: the phone
/// apps show a card only in the last turn.
pub(crate) const BEHIND_SUB_AGENT: &str = "A sub-agent waits for your permission, and your message goes to Claude Code after that. Answer on its card, or write “Allow once” or “Deny”.";
const ANSWERED_IN_TERMINAL: &str = "Answered in the terminal.";
const ENDED_BY_CLAUDE: &str =
    "Claude Code stopped waiting for the permission, refused the call and went on.";
pub const WITHDRAW_IN_TERMINAL: &str = "answered_in_terminal";
pub const WITHDRAW_TURN_STOPPED: &str = "turn_stopped";
pub const WITHDRAW_HOOK_GONE: &str = "hook_gone";
/// How long after a Stop a hook that goes away went with it (Escape closes
/// the dialog and drops the hook within a second or two).
pub const STOP_DROPS_HOOK_MS: u64 = 15_000;

/// The most pages of 200 open cards [`Worker::open_asks`] reads.
const OPEN_PAGES: usize = 20;

/// How long a resumed worker gives a hook to come back for its card: the
/// hook command tries again every second while the worker restarts.
const HOOK_BACK_MS: u64 = if cfg!(test) { 100 } else { 5_000 };
/// How long an answer waits for its hook: as long as a hook has to come back.
const ANSWER_WAITS_MS: u64 = if cfg!(test) { 1_000 } else { HOOK_BACK_MS };
/// When it has waited at the latest, from its arrival: the harness gives up on
/// `<ns>::harness::answer` after 10 seconds, the start's pick-up included.
const ANSWER_BY_MS: u64 = 8_000;
/// The notice for an answer that found no hook: Claude Code went away, and
/// its question with it, while the card was still open.
const NOBODY_WAITED: &str = "Claude Code no longer waited for this answer, so it did not get it. If it still needs to know, it asks again.";

/// [`NOBODY_WAITED`]; with what the person answered a question, to send as a
/// message. Not for a permission: "Allow once" says nothing without its call.
/// Nor with Claude Code's sign-in words in it, for which a notice says nothing
/// else (`notice_about`).
fn nobody_waited(question: &str, answer: Option<&str>) -> String {
    match answer.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text)
            if question.starts_with("cc_q_")
                && !crate::cli::accounts::says_claude_codes_sign_in(text) =>
        {
            format!("{NOBODY_WAITED} You can also send your answer as a message:\n{text}")
        }
        _ => NOBODY_WAITED.to_string(),
    }
}

/// How long the gate waits for the transcript to say whose turn a call is:
/// well inside the time its hook has (`hooks.rs`).
const STOP_READ: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 150 } else { 1_000 });

fn card_id(prefix: &str, id: Option<&str>) -> String {
    let raw = id
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    format!("{prefix}_{clean}")
}

/// The open cards of `harness::ask::list` that only the worker that opened
/// them waited for: folder trust, terminal and held message cards.
fn stale_cards(list: &Value) -> Vec<String> {
    list["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["state"] == "open")
        .filter_map(|entry| entry["question_id"].as_str())
        .filter(|q| {
            q.starts_with(TRUST_PREFIX)
                || is_terminal_card(q)
                || q.starts_with(crate::cli::held::MSG_PREFIX)
        })
        .map(str::to_string)
        .collect()
}

/// The notice for a message sent while several cards wait (the app answers
/// by message only with one open).
pub const SEVERAL_OPEN: &str = "Several questions are waiting, and a message cannot say which one it answers: it answered none. Answer each from its card, or in Claude Code's terminal.";
/// The notice for a message sent while the waiting cards could not be listed.
pub const UNLISTED_OPEN: &str = "The waiting questions could not be listed, so a message cannot say which one it answers: it answered none. Answer from the card, or in Claude Code's terminal.";

/// The open hook cards (permission, questions) of `harness::ask::list`:
/// with no hook in flight and a dialog waiting, none has a hook left.
pub fn orphan_cards(list: &Value) -> Vec<String> {
    list["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["state"] == "open")
        .filter_map(|entry| entry["question_id"].as_str())
        .filter(|q| is_hook_card(q))
        .map(str::to_string)
        .collect()
}

/// Whether `harness::ask::answer` handed the answer to this worker's hook.
/// The harness closes the card either way: when `<ns>::harness::answer`
/// failed or timed out, the entry it answers says `not_delivered`.
fn delivered(entry: &Value) -> bool {
    entry["outcome"] != "not_delivered"
}

impl Worker {
    /// Withdraws the card `question`, saying why (permission-requests §6.2):
    /// `answered_in_terminal` (with `detail` `allowed` or `denied` when
    /// known), `turn_stopped`, or `hook_gone` (the hook, or the worker, went away).
    pub fn withdraw_card(&self, id: &str, question: &str, reason: &str, detail: Option<&str>) {
        let mut payload = json!({ "session_id": id, "question_id": question, "reason": reason });
        if let Some(detail) = detail {
            payload["detail"] = json!(detail);
        }
        self.call_void("harness::ask::withdraw", payload);
    }

    /// Withdraws again a card whose turn ended while it opened (`answer`
    /// says cancelled): that end's withdrawal may have reached the harness
    /// before the card did. With the end's own reason.
    fn withdraw_ended(&self, id: &str, question: &str, answer: Option<&CardAnswer>) {
        if let Some(end) = answer.filter(|answer| answer.cancelled) {
            let reason = if end.gone {
                WITHDRAW_HOOK_GONE
            } else {
                WITHDRAW_TURN_STOPPED
            };
            self.withdraw_card(id, question, reason, None);
        }
    }

    /// Every open card of the conversation `id` (`harness::ask::list`, all
    /// its pages), as `{"entries": [...]}`. An error when a page fails, or
    /// when there are more than [`OPEN_PAGES`] pages: what was read is not
    /// all there is.
    pub async fn open_asks(&self, id: &str) -> anyhow::Result<Value> {
        let mut entries = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..OPEN_PAGES {
            let mut payload = json!({ "session_id": id, "state": "open", "limit": 200 });
            if let Some(cursor) = &cursor {
                payload["cursor"] = json!(cursor);
            }
            let page = self.call("harness::ask::list", payload, 10_000).await?;
            entries.extend(page["entries"].as_array().cloned().unwrap_or_default());
            match page["cursor"].as_str().filter(|c| !c.is_empty()) {
                Some(next) if Some(next) != cursor.as_deref() => cursor = Some(next.to_string()),
                _ => return Ok(json!({ "entries": entries })),
            }
        }
        anyhow::bail!("conversation {id} has more open cards than the worker reads")
    }

    /// Folder-trust and terminal cards an earlier worker left open: nothing
    /// waits for their answer any more (a hook's card is different: the hook
    /// asks again and the card is picked up). The next message asks about
    /// the folder again; a dialog still open gets a terminal card of its own.
    /// True when it withdrew one (its dialog may still wait).
    pub async fn withdraw_stale_cards(&self, id: &str) -> bool {
        let Ok(list) = self.open_asks(id).await else {
            return false;
        };
        // The card of the held message kept with the conversation is picked
        // up (`message.rs`).
        let held = self
            .with(id, |s| s.held.as_ref().map(|h| h.question.clone()))
            .flatten();
        let mut stale = stale_cards(&list);
        stale.retain(|q| Some(q) != held.as_ref());
        for question in &stale {
            tracing::info!(%question, "withdrawing a card an earlier worker left open");
            self.withdraw_card(id, question, WITHDRAW_HOOK_GONE, None);
        }
        !stale.is_empty()
    }

    /// At resume, once hooks had [`HOOK_BACK_MS`] to come back: the hook
    /// cards (permission, questions) an earlier worker left open that no
    /// hook waits on, withdrawn `hook_gone`. Never while a hook is in
    /// flight (it may be about to pick its card up).
    pub async fn withdraw_orphan_hook_cards(self: &Arc<Self>, id: &str) {
        let mut tries = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(HOOK_BACK_MS)).await;
            if self.with(id, |s| s.hooks_in_flight == 0) == Some(true) {
                break;
            }
            tries += 1;
            if tries >= 12 {
                return;
            }
        }
        let Ok(list) = self.open_asks(id).await else {
            return;
        };
        // Read after the call: a hook that arrived meanwhile keeps its card.
        let orphans = self
            .with(id, |s| {
                if s.hooks_in_flight > 0 {
                    return Vec::new();
                }
                orphan_cards(&list)
                    .into_iter()
                    .filter(|q| !s.asks.iter().any(|(a, _)| a == q))
                    .collect()
            })
            .unwrap_or_default();
        for question in orphans {
            tracing::info!(%question, "withdrawing a card whose hook did not come back");
            self.withdraw_card(id, &question, WITHDRAW_HOOK_GONE, None);
        }
    }

    /// The open cards of the conversation and its sub-agents: this worker's
    /// waiters and what `harness::ask::list` shows (a card no hook waits on
    /// counts too: a message cannot say it is not about it). None when a
    /// list failed: a card it would have shown may be the one meant.
    async fn open_cards_in_tree(&self, id: &str) -> Option<Vec<String>> {
        let mut open: Vec<String> = self
            .with(id, |s| s.asks.iter().map(|(q, _)| q.clone()).collect())
            .unwrap_or_default();
        let mut ids = vec![id.to_string()];
        ids.extend(
            self.world()
                .sessions
                .values()
                .filter(|s| s.parent.as_deref() == Some(id))
                .map(|s| s.session_id.clone()),
        );
        for sid in ids {
            let list = match self.open_asks(&sid).await {
                Ok(list) => list,
                Err(error) => {
                    tracing::warn!(%error, session = %sid, "the open cards could not be listed");
                    return None;
                }
            };
            for q in list["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["state"] == "open")
                .filter_map(|e| e["question_id"].as_str())
            {
                if !open.iter().any(|o| o == q) {
                    open.push(q.to_string());
                }
            }
        }
        Some(open)
    }

    /// The answer to the card `question` that was here before its hook.
    fn take_early(s: &mut Sess, question: &str) -> Option<CardAnswer> {
        let at = (s.early_answers.iter()).position(|early| early.question == question)?;
        let early = s.early_answers.remove(at);
        let _ = early.taken.send(());
        Some(early.answer)
    }

    /// Hands `answer` to the card's hook, or leaves it for the hook to find
    /// until `until`. False when none came: the answer is gone then.
    async fn settle_or_wait(
        &self,
        id: &str,
        question: &str,
        answer: CardAnswer,
        until: u64,
    ) -> bool {
        let taken = self.with(id, |s| {
            if let Some(at) = s.asks.iter().position(|(q, _)| q == question) {
                let (_, mut pending) = s.asks.remove(at);
                return Err(pending.tx.take().map(|tx| tx.send(Some(answer))).is_some());
            }
            if !is_hook_card(question) {
                return Err(false);
            }
            let (taken, waits) = oneshot::channel();
            s.early_answers.retain(|early| early.question != question);
            s.early_answers.push(crate::cli::sess::EarlyAnswer {
                question: question.to_string(),
                answer,
                taken,
            });
            Ok(waits)
        });
        match taken {
            Some(Ok(mut waits)) => {
                let left = std::time::Duration::from_millis(until.saturating_sub(now_ms()));
                if let Ok(taken) = tokio::time::timeout(left, &mut waits).await {
                    return taken.is_ok();
                }
                // Given up in one step with the look: a hook has it, or none gets it.
                self.with(id, |s| {
                    s.early_answers.retain(|early| early.question != question);
                });
                waits.try_recv().is_ok()
            }
            Some(Err(settled)) => settled,
            None => false,
        }
    }

    /// Registers `tx` for the answer to the card `question`, in place of an
    /// older waiter. An answer that is here already goes there at once.
    fn await_card(
        &self,
        id: &str,
        question: &str,
        request: &Value,
        by_sub_agent: bool,
        tx: oneshot::Sender<Option<CardAnswer>>,
    ) -> Option<()> {
        self.with(id, |s| {
            s.asks.retain(|(q, _)| q != question);
            if let Some(answer) = Self::take_early(s, question) {
                let _ = tx.send(Some(answer));
                return;
            }
            s.asks.push((
                question.to_string(),
                Pending {
                    request: request.clone(),
                    tx: Some(tx),
                    by_sub_agent,
                },
            ));
        })
    }

    /// Removes the waiter for the card `question`; false when it was gone
    /// (an answer took it, or the turn ended or the conversation went away
    /// and answered it).
    fn take_waiter(&self, id: &str, question: &str) -> bool {
        self.with(id, |s| {
            let at = s.asks.iter().position(|(q, _)| q == question)?;
            s.asks.remove(at);
            Some(())
        })
        .flatten()
        .is_some()
    }

    /// Hands an answer to the card `question`, once.
    fn settle(&self, id: &str, question: &str, answer: Option<CardAnswer>) -> bool {
        let tx = self
            .with(id, |s| {
                let at = s.asks.iter().position(|(q, _)| q == question)?;
                let (_, mut pending) = s.asks.remove(at);
                pending.tx.take()
            })
            .flatten();
        match tx {
            Some(tx) => {
                let _ = tx.send(answer);
                true
            }
            None => false,
        }
    }

    /// The Chat turn a card belongs to: the running one; while another card
    /// waits for its answer, which holds back a new turn, the last one, which
    /// that card is in; else one opened for it (a question with no turn).
    pub(crate) async fn turn_for_card(self: &Arc<Self>, id: &str) -> Option<String> {
        let mut opened = false;
        let since = now_ms();
        // Claude Code asks for several calls at once (its sub-agents'), and
        // each card ends the turn it opens in: looked at anew each time.
        while now_ms().saturating_sub(since) < TURN_FOR_CARD_MS {
            let look = |s: &mut Sess| (s.turn_id(), s.waking, s.asks.is_empty());
            match self.with(id, look)? {
                (Some(turn), ..) => return Some(turn),
                (None, true, _) => {}
                (None, false, false) => {
                    if let Some(turn) = self.last_turn(id).await {
                        return Some(turn);
                    }
                }
                (None, false, true) if !opened => {
                    opened = true;
                    self.wake(id, "Claude Code has a question.").await;
                    continue;
                }
                (None, false, true) => {}
            }
            sleep_ms(250).await;
        }
        None
    }

    /// The conversation's last Chat turn, as the harness knows it.
    pub(crate) async fn last_turn(&self, id: &str) -> Option<String> {
        let status = self
            .call("harness::status", json!({ "session_id": id }), 10_000)
            .await
            .inspect_err(|error| tracing::warn!(%error, session = %id, "harness::status failed"))
            .ok()?;
        status["turn_id"].as_str().map(str::to_string)
    }

    /// The card `question` when the harness still holds it open (the hook
    /// asks again after a worker restart).
    pub(crate) async fn card_still_open(&self, id: &str, question: &str) -> Option<Value> {
        let list = self.open_asks(id).await.ok()?;
        list["entries"]
            .as_array()?
            .iter()
            .find(|e| e["question_id"] == question && e["state"] == "open")
            .cloned()
    }

    /// The card in the conversation. The Chat apps draw a question card from
    /// a `harness::ask` call and its result, whose `details` is the
    /// AskResponse `harness::ask::open` answered (`status: awaiting_answer`):
    /// the two entries acp-client writes, the result with the harness's entry
    /// id (`e_<turn>_<question>`).
    pub(crate) async fn write_card(
        &self,
        id: &str,
        turn: &str,
        question: &str,
        request: &Value,
        details: &Value,
    ) {
        let details = merged_details(details, request);
        let timestamp = now_ms();
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("cc_ask_{question}"),
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "function_call", "id": question, "function_id": ASK_FN, "arguments": request }],
                    "stop_reason": "function_call", "agent": NS, "provider": PROVIDER, "model": "claude-code", "timestamp": timestamp,
                },
                "origin": { "turn_id": turn },
            }),
        )
        .await;
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("e_{turn}_{question}"),
                "message": {
                    "role": "function_result", "function_call_id": question, "function_id": ASK_FN,
                    "content": [{ "type": "text", "text": ASK_WAITING }], "details": details, "is_error": false,
                    "timestamp": timestamp,
                },
                "origin": { "turn_id": turn },
            }),
        )
        .await;
    }

    /// Opens a question card and waits for the person. Answers their answer,
    /// or None when there is no card (Claude Code then asks in the terminal)
    /// or the hook went away (Claude Code was interrupted).
    pub async fn open_card(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        request: Value,
        abort: Abort,
    ) -> Option<CardAnswer> {
        self.open_card_watching(id, question, request, abort, None)
            .await
    }

    /// [`Self::open_card`]; with a `call`, a permission card that the person
    /// may answer in the terminal instead: Claude Code shows its dialog
    /// while the hook waits, and goes on without the hook's answer once the
    /// dialog is answered there (2.1.346), so the dialog closing withdraws
    /// the card (`answered_in_terminal`) and answers None. So does the
    /// call's result in the transcript, however it came (`ended.rs`):
    /// `hook_gone` when Claude Code refused the call by itself.
    pub async fn open_card_watching(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        request: Value,
        abort: Abort,
        call: Option<Call<'_>>,
    ) -> Option<CardAnswer> {
        // Answered before this hook came back: the harness has closed the
        // card, and would open no other for it.
        // Not for a hook that is gone again: nobody would get it.
        if !abort.aborted()
            && let Some(answer) = self.with(id, |s| Self::take_early(s, question)).flatten()
        {
            tracing::info!(%question, "the card was answered before its hook came back");
            return Some(answer);
        }
        let mut asking_turn: Option<String> = None;
        let mut late = false;
        let mut since = now_ms();
        let (tx, mut rx) = oneshot::channel();
        let by_sub_agent = call.as_ref().is_some_and(|call| call.agent.is_some());
        if let Some(open) = self.card_still_open(id, question).await {
            self.await_card(id, question, &request, by_sub_agent, tx)?;
            tracing::info!(%question, "question card picked up again");
            // The harness took the card (`asked_at`) after the hook came.
            since = (open["permission"]["asked_ms"].as_u64())
                .or_else(|| open["asked_at"].as_u64())
                .unwrap_or(since);
            // Its turn may still run (a worker from before this one kept it running).
            let current = self.with(id, |s| s.turn_id()).flatten();
            if current.is_some() && current.as_deref() == open["turn_id"].as_str() {
                asking_turn = current;
            }
        } else {
            let turn = self.turn_for_card(id).await?;
            if abort.aborted() {
                return None;
            }
            // Waiting before the card opens: other surfaces (the harness's
            // `on-ask`) show it at once, and an answer that finds no waiter
            // closes the card as not delivered, with the hook still waiting.
            // Not before `turn_for_card`: a waiting card holds back its wake.
            self.await_card(id, question, &request, by_sub_agent, tx)?;
            // A terminal card whose dialog closed during the waits above (the
            // tick let go of it, and found no waiter to settle): no card.
            if !self.terminal_card_wanted(id, question) {
                self.take_waiter(id, question);
                return None;
            }
            let details = match self
                .call(
                    "harness::ask::open",
                    json!({ "session_id": id, "turn_id": turn, "question_id": question, "request": request }),
                    10_000,
                )
                .await
            {
                Ok(details) => details,
                Err(error) => {
                    tracing::warn!(%error, "harness::ask::open failed");
                    if format!("{error:#}").contains("stale_turn") {
                        self.with(id, |s| s.none_beside = s.asks.iter().any(|(q, _)| q != question));
                    }
                    // The open may still have reached the harness and the
                    // card been answered (`on_answer` took the waiter and
                    // said delivered): that answer goes to the hook, and
                    // Claude Code goes on in the turn that asked. A waiter
                    // still here had no answer.
                    if self.take_waiter(id, question) {
                        return None;
                    }
                    let answer = rx.await.ok().flatten();
                    self.withdraw_ended(id, question, answer.as_ref());
                    return answer;
                }
            };
            // Its dialog closed while the card opened: the tick's withdraw
            // may have reached the harness before the open did.
            if !self.terminal_card_wanted(id, question) {
                self.take_waiter(id, question);
                self.withdraw_card(id, question, WITHDRAW_IN_TERMINAL, None);
                return None;
            }
            // No waiter left: answered while it opened, or its turn ended.
            late = self.with(id, |s| s.asks.iter().all(|(q, _)| q != question)) == Some(true);
            // After the stream's entries, so the card follows the call that asked.
            let chain = self.with(id, |s| s.chain.clone())?;
            let (me, sid, tid, q, r) = (
                self.clone(),
                id.to_string(),
                turn.clone(),
                question.to_string(),
                request.clone(),
            );
            let _ = chain
                .push(Box::pin(async move {
                    me.write_card(&sid, &tid, &q, &r, &details).await
                }))
                .await;
            tracing::info!(%question, "question card open");
            asking_turn = Some(turn);
        }
        // The Android and Apple apps send a card's answer as the person's next
        // message, and show the card answered once the conversation's turn
        // moves past the one that asked. So the asking turn ends here (Claude
        // Code waits in the hook) and the answer arrives as a turn of its own.
        // What the turn still had to type (a launch waits for Claude Code's
        // prompt, a dialog in the way) waits behind the card (`behind.rs`).
        // It does not end in an agent's sub-agent: only the
        // person answers its cards, on the card itself (a message is refused,
        // `delegated.rs`), so its turn runs until Claude Code ends its work.
        // Ended here, it would tell the agent the sub-agent finished while it
        // only waits on the person, and start the agent's next queued
        // message, which Claude Code must refuse while the card waits.
        if let Some(turn) = &asking_turn
            && self.with(id, |s| s.turn_id()).flatten().as_deref() == Some(turn.as_str())
            && let Some((kept, delegated)) = self.with(id, |s| {
                // A folder's card holds back its launch, which types the
                // message itself (`trust_then_start`).
                let kept = !question.starts_with(TRUST_PREFIX) && crate::cli::behind::keep(s, turn);
                (kept, s.delegated)
            })
        {
            if kept {
                self.save_state();
                tracing::info!(session = %id, %turn, %question, "the turn's message waits for the card's answer");
            }
            self.with(id, |s| {
                if delegated {
                    return;
                }
                // Only a message typed already is still to show in the
                // transcript; one never typed is no prompt to wait for.
                if let Some(t) = &s.turn
                    && !t.prompt_seen
                    && !t.slash
                    && !t.untyped
                    && !t.behind
                {
                    s.prompt_owed = Some(now_ms());
                }
            });
            if !delegated {
                self.end_turn(id, "completed", json!({}), true).await;
            }
        }
        // Not left to the select below: an aborted hook could win it, and
        // the answer is here already (the waiter went with it).
        if late {
            let answer = rx.await.ok().flatten();
            self.withdraw_ended(id, question, answer.as_ref());
            return answer;
        }
        let watch = async {
            match &call {
                Some(call) => self.answered_in_terminal(id, call.tool, call.input).await,
                None => std::future::pending().await,
            }
        };
        let result = async {
            match &call {
                Some(call) => self.ended_without_hook(id, call, since).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            answer = &mut rx => answer.ok().flatten(),
            _ = abort.wait() => {
                if self.settle(id, question, None) {
                    // Escape drops the hook: the person stopped the turn (contract §6).
                    let reason = if self.stopped_lately(id) {
                        WITHDRAW_TURN_STOPPED
                    } else {
                        WITHDRAW_HOOK_GONE
                    };
                    self.withdraw_card(id, question, reason, None);
                }
                None
            }
            detail = watch => {
                if self.settle(id, question, None) {
                    tracing::info!(%question, ?detail, "permission answered in the terminal");
                    self.withdraw_card(id, question, WITHDRAW_IN_TERMINAL, detail);
                    self.wake_after_terminal(id);
                    return None;
                }
                // Answered in the Chat at the same moment: that answer counts.
                rx.await.ok().flatten()
            }
            end = result => {
                if self.settle(id, question, None) {
                    tracing::info!(%question, ?end, "the call a card asked about ended without its answer");
                    self.with(id, |s| s.asked.retain(|a| a.question != question));
                    // A stop from before the card was another turn's.
                    let stopped = self.stopped_lately(id)
                        && self.with(id, |s| s.stopped_ms >= since) == Some(true);
                    let (reason, detail) = match end {
                        Ended::Ran => (WITHDRAW_IN_TERMINAL, Some("allowed")),
                        _ if stopped => (WITHDRAW_TURN_STOPPED, None),
                        Ended::Refused => (WITHDRAW_IN_TERMINAL, Some("denied")),
                        Ended::ByClaude => (WITHDRAW_HOOK_GONE, None),
                    };
                    self.withdraw_card(id, question, reason, detail);
                    // Unless its turn is over too (a card picked up late).
                    if !stopped && !self.idle_in_transcript(id) {
                        let why = if end == Ended::ByClaude {
                            ENDED_BY_CLAUDE
                        } else {
                            ANSWERED_IN_TERMINAL
                        };
                        self.wake_after_card(id, why);
                    }
                    return None;
                }
                rx.await.ok().flatten()
            }
        }
    }

    /// Whether the card `question` may open: any card but a terminal one,
    /// and a terminal one while the tick still holds it for its dialog.
    fn terminal_card_wanted(&self, id: &str, question: &str) -> bool {
        !is_terminal_card(question)
            || self.with(id, |s| {
                s.term_card.as_ref().is_some_and(|(q, _)| q == question)
            }) == Some(true)
    }

    /// Whether the person stopped a turn of this conversation in the last
    /// [`STOP_DROPS_HOOK_MS`].
    pub fn stopped_lately(&self, id: &str) -> bool {
        self.with(id, |s| {
            s.stopped_ms > 0 && now_ms().saturating_sub(s.stopped_ms) < STOP_DROPS_HOOK_MS
        }) == Some(true)
    }

    /// Claude Code goes on after an answer given in its terminal: a turn
    /// follows it when none runs (the asking turn ended when the card opened).
    pub fn wake_after_terminal(self: &Arc<Self>, id: &str) {
        self.wake_after_card(id, ANSWERED_IN_TERMINAL);
    }

    fn wake_after_card(self: &Arc<Self>, id: &str, why: &'static str) {
        if self.with(id, |s| s.turn.is_none()) == Some(true) {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move { me.wake(&id, why).await });
        }
    }

    /// A message sent while a card waits is the card's answer: through
    /// `harness::ask::answer`, which settles the card and hands the answer to
    /// `<ns>::harness::answer` (and so to the hook).
    pub async fn answer_by_message(self: &Arc<Self>, id: &str, message: &Value) {
        let before = self.with(id, |s| s.stopped_ms).unwrap_or(0);
        let open: Vec<(String, Value)> = self
            .with(id, |s| {
                s.asks
                    .iter()
                    .map(|(q, p)| (q.clone(), p.request.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if open.is_empty() {
            return;
        }
        let in_tree = self.open_cards_in_tree(id).await;
        let (question, request) = match (open.as_slice(), &in_tree) {
            ([one], Some(tree)) if tree.len() <= 1 => one.clone(),
            // A message does not say which card it answers: "Allow once"
            // meant for one would land on another, also on one the harness
            // could not list. Every card stays open.
            (_, tree) => {
                let notice = match tree {
                    Some(tree) => {
                        tracing::info!(session = %id, open = tree.len().max(open.len()), "a message cannot answer one of several cards; leaving them open");
                        SEVERAL_OPEN
                    }
                    None => UNLISTED_OPEN,
                };
                self.notice(id, notice).await;
                // Claude Code still waits in its hooks; the cards' answers go on.
                self.end_turn(id, "completed", json!({}), true).await;
                return;
            }
        };
        // Picks read from the person's words; what was attached (or could
        // not be) reaches Claude Code in the free text, and the person in a notice.
        let stopped = || self.stopped_since(id, before);
        let text = crate::cli::turns::unless(stopped, self.message_text(id, message)).await;
        // The Stop that ended the message's turn dropped the card's hook too.
        let Some(text) = text else {
            return;
        };
        let answers = Value::Array(crate::cli::ask::answers_with_attachments(
            &request,
            &text.words,
            &text.attached,
        ));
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
        let delivered = match sent {
            Ok(entry) if !delivered(&entry) => {
                tracing::warn!(%question, "the card's answer was not delivered; answering the hook directly");
                false
            }
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "harness::ask::answer failed; answering the hook directly");
                self.withdraw_card(
                    id,
                    &question,
                    "other",
                    Some("The Chat could not record the answer."),
                );
                false
            }
        };
        // `settle` finds the hook only while it still waits, so an answer the
        // callback did hand over is not given twice.
        if !delivered {
            self.settle(
                id,
                &question,
                Some(CardAnswer {
                    answers,
                    answer_text: Some(text.prompt),
                    ..Default::default()
                }),
            );
        }
    }

    /// [`Self::on_answer_since`], for an answer that arrives now.
    #[cfg(test)]
    pub async fn on_answer(self: &Arc<Self>, payload: Value) -> Value {
        self.on_answer_since(payload, now_ms()).await
    }

    /// `<ns>::harness::answer`, arrived at `since`. Just after a start the
    /// hook may be on its way back for its card, so an answer without a waiter
    /// waits a moment. One no hook comes for is not delivered, and the person
    /// is told.
    pub async fn on_answer_since(self: &Arc<Self>, payload: Value, since: u64) -> Value {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let question = payload["question_id"].as_str().unwrap_or_default();
        let answer = CardAnswer {
            answers: if payload["answers"].is_null() {
                json!([])
            } else {
                payload["answers"].clone()
            },
            answer_text: payload["answer_text"].as_str().map(str::to_string),
            dismissed: payload["dismissed"] == true,
            by: payload["by"]["user"]
                .as_str()
                .or_else(|| payload["by"]["channel"].as_str())
                .map(str::to_string),
            ..Default::default()
        };
        if question.starts_with(crate::cli::held::MSG_PREFIX) {
            return self.on_held_answer(&id, question, &payload, answer.by);
        }
        let until = (now_ms() + ANSWER_WAITS_MS).min(since + ANSWER_BY_MS);
        let dismissed = answer.dismissed;
        let lost = nobody_waited(question, answer.answer_text.as_deref());
        if !self.settle_or_wait(&id, question, answer, until).await {
            if is_hook_card(question) && !dismissed {
                tracing::info!(session = %id, %question, "an answer found no hook waiting for it");
                self.notice(&id, &lost).await;
            }
            return json!({ "delivered": false });
        }
        // Answered on the card itself (the web), with no turn running: Claude
        // Code goes on in a turn of its own.
        if self.with(&id, |s| s.turn.is_none()) == Some(true) {
            let me = self.clone();
            tokio::spawn(async move { me.wake(&id, "Answer sent from the card.").await });
        }
        json!({ "delivered": true })
    }

    /// A hook event from one of this worker's background sessions.
    pub async fn on_hook(self: &Arc<Self>, event: Value, abort: Abort) -> Option<Value> {
        let hook = event["hook_event_name"].as_str();
        // A prompt and every tool call (the gate) wait for this answer: the
        // conversations are loaded before the hook socket opens, and that
        // is all they need. The other hooks wait for the resume below.
        let gate = event[crate::cli::hooks::GATE] == true;
        // Of a conversation with limits, whatever the worker knows of it.
        let unanswered = || {
            let limited = gate && event[crate::cli::hooks::LIMITED] == true;
            crate::cli::limited::unanswered(&event).filter(|_| limited)
        };
        let Some(claude) = event["session_id"].as_str() else {
            return unanswered();
        };
        // A session no conversation has (its state lost) that the gate's
        // file names is not a copy on its way, whose id nothing has named
        // yet: no hook adopts it, and the gate answers from the file.
        if !self
            .world()
            .sessions
            .values()
            .any(|s| s.parent.is_none() && s.claude_session_id.as_deref() == Some(claude))
            && let Some(answer) = self.gate_saved(&event)
        {
            return answer.filter(|_| gate).or_else(unanswered);
        }
        let Some(id) = self.conversation_of_claude(claude, event["cwd"].as_str()) else {
            return unanswered();
        };
        if gate {
            // A Stop, and not known to be for the turn that calls: the
            // transcript may say so. Off this answer, which has its deadline
            // to meet: what the read writes to the Chat may take longer.
            let unsure = self.with(&id, |s| {
                let owed = s.stop_owed.as_ref();
                owed.is_some_and(|owed| owed.is_for(&event) != Some(true))
            });
            if unsure == Some(true) {
                let (me, id) = (self.clone(), id.clone());
                let read = tokio::spawn(async move { me.catch_up(&id).await });
                let _ = tokio::time::timeout(STOP_READ, read).await;
            }
            let answer = self.gate(&id, &event);
            return self.limits_gate(&id, &event, answer).await;
        }
        // In flight from its arrival: a resumed worker does not withdraw the
        // card a hook comes back for.
        let _flight = matches!(hook, Some("PermissionRequest" | "PreToolUse"))
            .then(|| InFlight::new(self, &id));
        if hook != Some("UserPromptSubmit") {
            self.wait_resumed().await;
        }
        self.with(&id, |s| s.last_activity = now_ms());
        let tool = event["tool_name"].as_str();
        match (hook, tool) {
            (Some("UserPromptSubmit"), _) => {
                // Another turn of Claude Code's own begins.
                self.with(&id, |s| match event["prompt_id"].as_str() {
                    Some(prompt) => crate::cli::message::prompt_began(s, prompt, now_ms()),
                    None => s.stop_owed = None,
                });
                let prompt = event["prompt"].as_str().unwrap_or_default();
                self.prompt_submitted(&id, prompt);
                let notes = self.bg_stop_notes(&id, prompt);
                let notes: Vec<_> = notes
                    .into_iter()
                    .chain(self.take_said(&id, prompt))
                    .collect();
                (!notes.is_empty()).then(|| {
                    json!({ "hookSpecificOutput": {
                        "hookEventName": "UserPromptSubmit",
                        "additionalContext": notes.join("\n"),
                    } })
                })
            }
            (Some("PreToolUse"), Some("AskUserQuestion")) => {
                self.ask_questions(&id, &event, abort).await
            }
            (Some("PermissionRequest"), Some(t)) if t != "AskUserQuestion" => {
                self.ask_permission(&id, &event, abort).await
            }
            _ => None,
        }
    }

    /// AskUserQuestion: the questions as a card; the answer goes back as the tool's `answers`.
    async fn ask_questions(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: Abort,
    ) -> Option<Value> {
        let input = if event["tool_input"].is_object() {
            event["tool_input"].clone()
        } else {
            json!({})
        };
        let card = crate::cli::ask::question_card(&input["questions"])?;
        let question = card_id(
            "cc_q",
            event["tool_use_id"]
                .as_str()
                .or_else(|| event[crate::cli::hooks::REQUEST_ID].as_str()),
        );
        let answer = self
            .open_card(id, &question, card.request.clone(), abort)
            .await?;
        if answer.cancelled || answer.dismissed {
            let reason = if answer.cancelled {
                "The turn ended before the person answered."
            } else {
                "The person dismissed the question in the Chat without answering."
            };
            return Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                },
            }));
        }
        let answers =
            crate::cli::ask::claude_answers(&input["questions"], &card, &card_answer_json(&answer));
        tracing::info!(count = answers.len(), "question card answered in the Chat");
        let mut updated = input.clone();
        updated["answers"] = Value::Object(answers);
        Some(json!({
            "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "allow", "updatedInput": updated },
        }))
    }

    /// Where the conversation `id` asks: what a permission card measures against.
    pub fn place(&self, id: &str) -> Place {
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        Place {
            cwd,
            home: crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned()),
            host: host_name(),
            dirs: self.added_dirs(id),
            others_content: self.config.others_content.clone(),
        }
    }

    /// `{session_id, name}` of the sub-agent `agent` (a hook's `agent_id`).
    fn subagent_of(&self, agent: &str) -> Option<Value> {
        let child = self.world().by_agent.get(agent).cloned()?;
        let name = self
            .with(&child, |s| s.title.clone())
            .flatten()
            .unwrap_or_else(|| "Sub-agent".into());
        Some(json!({ "session_id": child, "name": name }))
    }

    /// A permission the terminal would ask for (contract §1, §4): allowed at
    /// once by a conversation rule the ledger holds (D13), else a v2
    /// security card whose answer is the hook's decision.
    async fn ask_permission(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: Abort,
    ) -> Option<Value> {
        let mut req = Request::from_event(event, now_ms());
        if let Some(agent) = event["agent_id"].as_str() {
            req.subagent = self.subagent_of(agent);
        }
        let tool = req.tool.clone();
        let file = req
            .input
            .get("file_path")
            .or_else(|| req.input.get("notebook_path"))
            .and_then(Value::as_str);
        // A call of iii's in a conversation with limits: "always" is the
        // harness's to offer and to keep, not a rule of Claude Code's.
        let limits = self.limits_of_card(id, event).await;
        if let Some(limits) = &limits {
            req.suggestions.clear();
            req.here = Some(limits["choice"].clone()).filter(Value::is_object);
        }
        if limits.is_none()
            && let Some((text, mut entries)) = self.rearm_rule(id, &req.suggestions, &tool, file)
        {
            entries.extend(self.undo_entries(id));
            tracing::info!(%tool, rule = %text, "allowed by a conversation rule, armed again");
            return Some(permission::hook_output(&Decision::AllowOnce, &entries));
        }
        let perm = permission::object(&req, &self.place(id));
        let plain = perm["plain"].as_str().unwrap_or(&tool).to_string();
        let request = permission::card(&perm);
        let question = card_id(
            "cc_p",
            req.tool_use_id.as_deref().or(req.request_id.as_deref()),
        );
        self.note_asked(id, &question, &tool, &req.input, &plain);
        let answer = self
            .open_card_watching(
                id,
                &question,
                request.clone(),
                abort,
                Some(Call {
                    tool: &tool,
                    input: &req.input,
                    id: req.tool_use_id.as_deref(),
                    agent: event["agent_id"].as_str(),
                }),
            )
            .await?;
        let decision = if answer.cancelled {
            Decision::Cancelled {
                stopped: answer.stopped,
            }
        } else {
            revalidate(
                permission::decide(&request, &card_answer_json(&answer)),
                &req.suggestions,
            )
        };
        if let Some(limits) = &limits
            && !answer.cancelled
            && permission::chose_here(&request, &card_answer_json(&answer))
        {
            self.allow_here(id, limits).await;
        }
        if !answer.cancelled {
            self.record_rule(id, &decision, answer.by.as_deref(), &question, &tool);
            // Claude Code may not take it from the hook (`permit.rs`): the
            // dialog shown now, before the hook answers, is the card's.
            self.note_answered(id, &question, &decision);
            let raised = self.raised_dialog(id, &tool, &req.input);
            let (me, id, question, tool, plain, decision) = (
                self.clone(),
                id.to_string(),
                question.clone(),
                tool.clone(),
                plain.clone(),
                decision.clone(),
            );
            tokio::spawn(async move {
                me.relay_permission(&id, &question, &tool, &plain, decision, raised)
                    .await
            });
        }
        let extra = if decision.allows() {
            self.undo_entries(id)
        } else {
            Vec::new()
        };
        let output = permission::hook_output(&decision, &extra);
        tracing::info!(%tool, decision = %output["hookSpecificOutput"]["decision"]["behavior"], choice = %decision.choice(), "permission answered in the Chat");
        Some(output)
    }
}

/// Counts a session's PermissionRequest hook (or relay) in flight while it lives.
pub struct InFlight {
    worker: Arc<Worker>,
    id: String,
}

impl InFlight {
    pub fn new(worker: &Arc<Worker>, id: &str) -> Self {
        worker.with(id, |s| s.hooks_in_flight += 1);
        Self {
            worker: worker.clone(),
            id: id.to_string(),
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.worker.with(&self.id, |s| {
            s.hooks_in_flight = s.hooks_in_flight.saturating_sub(1)
        });
    }
}

/// An Always choice whose entries are no longer all among the request's
/// suggestions (a card answered for another request) allows once
/// (contract §4).
fn revalidate(decision: Decision, suggestions: &[Value]) -> Decision {
    if let Decision::Always { updates, .. } = &decision {
        let offered: Vec<String> = suggestions.iter().map(permission::canonical).collect();
        if !updates
            .iter()
            .all(|u| offered.contains(&permission::canonical(u)))
        {
            tracing::info!(
                "an Always choice no longer matches the request's suggestions: allowed once"
            );
            return Decision::AllowOnce;
        }
    }
    decision
}

/// The engine computer's host name.
pub fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most `buf.len()` bytes into `buf`.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    let name = if ok {
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else {
        String::new()
    };
    if name.is_empty() {
        "this computer".into()
    } else {
        name
    }
}

/// The card's `function_result.details`: the harness's AskResponse, with
/// the card's v2 object (`permission`, `trust`, `terminal` or `held_message`) when an older
/// harness dropped it (permission-requests D10, §1.6).
pub fn merged_details(details: &Value, request: &Value) -> Value {
    let mut out = details.clone();
    if let Some(map) = out.as_object_mut() {
        for key in ["permission", "trust", "terminal", "held_message"] {
            if !request[key].is_null() && map.get(key).is_none_or(Value::is_null) {
                map.insert(key.into(), request[key].clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_ids_keep_only_safe_characters() {
        assert_eq!(card_id("cc_q", Some("toolu_01:AB/c")), "cc_q_toolu_01ABc");
        assert!(card_id("cc_p", None).starts_with("cc_p_"));
    }

    // Prevents: two terminal cards for one dialog after a restart (the old
    // one nobody watches; seen live on tier 2), or a hook's card withdrawn
    // while its hook asks again.
    #[test]
    fn only_cards_nobody_waits_for_are_stale() {
        let list = json!({ "entries": [
            { "question_id": "cc_term_4a4279", "state": "open" },
            { "question_id": "cc_trust_af6122", "state": "open" },
            { "question_id": "cc_trust_old", "state": "answered" },
            { "question_id": "cc_p_toolu_1", "state": "open" },
            { "question_id": "cc_q_toolu_2", "state": "open" },
            { "question_id": "cc_q_term_7b1c", "state": "open" },
        ] });
        assert_eq!(
            stale_cards(&list),
            vec!["cc_term_4a4279", "cc_trust_af6122", "cc_q_term_7b1c"]
        );
        // Once a dialog waits with no hook in flight, the hook cards have none.
        assert_eq!(orphan_cards(&list), vec!["cc_p_toolu_1", "cc_q_toolu_2"]);
    }

    #[test]
    fn an_answer_the_harness_could_not_hand_over_is_not_delivered() {
        assert!(delivered(
            &json!({ "state": "answered", "outcome": "answered" })
        ));
        assert!(!delivered(
            &json!({ "state": "answered", "outcome": "not_delivered" })
        ));
    }

    use std::path::Path;
    use std::time::Duration;

    use crate::cli::permission::{ALWAYS_PROJECT, ALWAYS_SESSION, DENY};
    use crate::cli::sess::{Sess, Turn};
    use crate::cli::worker::tests_support;

    // Prevents: a new app finding no `permission` in the transcript on an
    // older harness that drops it from its answer (D10), or the harness's
    // own copy overwritten.
    #[test]
    fn the_transcript_card_carries_the_v2_object() {
        let request = json!({ "questions": [], "permission": { "v": 2, "kind": "shell" } });
        let merged = merged_details(
            &json!({ "status": "awaiting_answer", "question_id": "cc_p_1" }),
            &request,
        );
        assert_eq!(merged["permission"]["kind"], "shell");
        assert_eq!(merged["status"], "awaiting_answer");
        let kept = merged_details(
            &json!({ "permission": { "v": 2, "kind": "edit" } }),
            &request,
        );
        assert_eq!(kept["permission"]["kind"], "edit");
        assert!(
            merged_details(&json!({}), &json!({ "questions": [] }))
                .get("trust")
                .is_none()
        );
    }

    // Prevents: an Always answer for another request (a card answered after
    // a restart) sending entries Claude Code did not suggest (contract §4).
    #[test]
    fn an_always_choice_is_checked_against_the_request() {
        let rule = json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" });
        let always = Decision::Always {
            scope: "session".into(),
            label: ALWAYS_SESSION.into(),
            updates: vec![rule.clone()],
            text: "Bash(npm test *)".into(),
            plain: String::new(),
        };
        let mut suggested = rule.clone();
        suggested["destination"] = json!("localSettings");
        assert_eq!(revalidate(always.clone(), &[suggested]), always);
        assert_eq!(revalidate(always, &[]), Decision::AllowOnce);
    }

    /// A worker following `c1` (Claude session `u1`) in `<root>/acme-web`,
    /// with a turn running, its engine calls recorded.
    fn worker(root: &Path) -> Arc<Worker> {
        let w = tests_support::worker(&root.join("state"));
        let cwd = root.join("acme-web");
        std::fs::create_dir_all(&cwd).unwrap();
        let mut s = Sess::new("c1", &cwd.to_string_lossy());
        s.claude_session_id = Some("u1".into());
        s.started = true;
        s.turn = Some(Turn::new("t1", now_ms()));
        w.world().sessions.insert("c1".into(), s);
        w.mark_resumed();
        tests_support::record_calls(&w);
        w
    }

    /// The recorded Bash request, from Claude session `u1` in `cwd`.
    fn bash_event(cwd: &str, request_id: &str) -> Value {
        let file = format!(
            "{}/tests/fixtures/permission/bash.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut event: Value =
            serde_json::from_str::<Value>(&std::fs::read_to_string(file).unwrap()).unwrap()["hook"]
                .clone();
        event["session_id"] = json!("u1");
        event["cwd"] = json!(cwd);
        event[crate::cli::hooks::REQUEST_ID] = json!(request_id);
        event
    }

    fn calls_to(w: &Worker, function: &str) -> Vec<Value> {
        tests_support::calls(w)
            .into_iter()
            .filter(|(f, _)| f == function)
            .map(|(_, p)| p)
            .collect()
    }

    /// Runs the hook for `event` until its card waits.
    async fn asked(w: &Arc<Worker>, event: Value) -> tokio::task::JoinHandle<Option<Value>> {
        asked_with(w, event, Abort::default()).await
    }

    /// [`asked`], with an abort the test fires.
    async fn asked_with(
        w: &Arc<Worker>,
        event: Value,
        abort: Abort,
    ) -> tokio::task::JoinHandle<Option<Value>> {
        let hook = {
            let w = w.clone();
            tokio::spawn(async move { w.on_hook(event, abort).await })
        };
        for _ in 0..100 {
            if w.with("c1", |s| !s.asks.is_empty()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
        hook
    }

    // Prevents: a v2 card's choice landing as another decision in Claude
    // Code (contract §4), its rule not recorded, or its relay left
    // `applying`.
    #[tokio::test]
    async fn a_permission_card_answered_always_in_the_project() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        let opened = calls_to(&w, "harness::ask::open");
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0]["question_id"], "cc_p_r1");
        let request = &opened[0]["request"];
        assert_eq!(request["permission"]["plain"], "Run npm test in acme-web");
        assert_eq!(
            request["questions"][0]["options"][2]["label"],
            ALWAYS_PROJECT
        );
        let answer = w
            .on_answer(json!({
                "session_id": "c1", "question_id": "cc_p_r1",
                "answers": [{ "header": "Permission", "choice": ALWAYS_PROJECT }],
                "dismissed": false, "by": { "channel": "chat", "user": "Pixel · 3f2a" },
            }))
            .await;
        assert_eq!(answer, json!({ "delivered": true }));
        let output = hook.await.unwrap().unwrap();
        assert_eq!(
            output["hookSpecificOutput"]["decision"],
            json!({ "behavior": "allow", "updatedPermissions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "localSettings" }] })
        );
        // The transcript's card carries the object (D10).
        let until = now_ms() + 2_000;
        loop {
            let card = calls_to(&w, "session::append")
                .into_iter()
                .find(|p| p["entry_id"] == "e_t1_cc_p_r1");
            if let Some(card) = card {
                assert_eq!(card["message"]["details"]["permission"]["kind"], "shell");
                break;
            }
            assert!(now_ms() < until, "no transcript card");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Who and when, beside the settings file Claude Code writes.
        let records =
            crate::cli::rules::load(&crate::cli::rules::project_file(&w.config.state_dir, &cwd));
        assert_eq!(records.rules[0].text, "Bash(npm test *)");
        assert_eq!(records.rules[0].by.as_deref(), Some("Pixel · 3f2a"));
        // No pane: Claude Code took it from the hook.
        let until = now_ms() + 2_000;
        while calls_to(&w, "harness::ask::relay").len() < 2 && now_ms() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let relays: Vec<(Value, Value)> = calls_to(&w, "harness::ask::relay")
            .into_iter()
            .map(|p| (p["state"].clone(), p["choice"].clone()))
            .collect();
        assert_eq!(
            relays,
            [
                (json!("applying"), json!(ALWAYS_PROJECT)),
                (json!("applied"), json!(ALWAYS_PROJECT)),
            ]
        );
    }

    // Prevents: a conversation rule asking again after a restart, a resume
    // or a copy (P10): the next request it covers is allowed with no card.
    #[tokio::test]
    async fn a_conversation_rule_is_armed_again_with_no_card() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.on_answer(json!({
            "session_id": "c1", "question_id": "cc_p_r1",
            "answers": [{ "choice": ALWAYS_SESSION }],
        }))
        .await;
        let first = hook.await.unwrap().unwrap();
        assert_eq!(
            first["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["destination"],
            "session"
        );
        // Claude Code restarted: it asks again, and the ledger answers.
        let again = w
            .on_hook(bash_event(&cwd, "r2"), Abort::default())
            .await
            .unwrap();
        assert_eq!(
            again["hookSpecificOutput"]["decision"],
            json!({ "behavior": "allow", "updatedPermissions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" }] })
        );
        assert_eq!(
            calls_to(&w, "harness::ask::open").len(),
            1,
            "no second card"
        );
    }

    // Prevents: a deny's note lost, or Stop while the card waits letting
    // Claude Code go on (contract §4: deny with interrupt).
    #[tokio::test]
    async fn a_deny_carries_the_note_and_stop_interrupts() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.on_answer(json!({
            "session_id": "c1", "question_id": "cc_p_r1",
            "answers": [{ "choice": DENY, "other": "Run only the billing tests" }],
        }))
        .await;
        let denied = hook.await.unwrap().unwrap();
        assert_eq!(
            denied["hookSpecificOutput"]["decision"],
            json!({ "behavior": "deny", "message": "Run only the billing tests", "interrupt": false })
        );

        w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
        let hook = asked(&w, bash_event(&cwd, "r3")).await;
        // The card's turn ended when it opened; the person stops the next.
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        w.end_turn("c1", "cancelled", json!({}), false).await;
        let stopped = hook.await.unwrap().unwrap();
        assert_eq!(
            stopped["hookSpecificOutput"]["decision"],
            json!({ "behavior": "deny", "message": crate::cli::permission::STOPPED, "interrupt": true })
        );
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert!(
            withdrawn
                .iter()
                .any(|p| p["question_id"] == "cc_p_r3" && p["reason"] == "turn_stopped"),
            "{withdrawn:?}"
        );
    }

    // Prevents: a finished turn announced with a question still open, as the
    // harness counts the open cards when the end is reported.
    #[tokio::test]
    async fn a_turns_end_is_reported_after_its_cards_are_withdrawn() {
        use crate::cli::worker::tests_support::{calls, reply};
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        // A card of this turn that a previous worker opened.
        reply(
            &w,
            "harness::ask::list",
            |_| json!({ "entries": [{ "question_id": "cc_p_old", "turn_id": "t3", "state": "open" }] }),
        );
        // Answered a little later: the report waits for the answers, not
        // only for the withdrawals to be sent.
        reply(
            &w,
            "harness::ask::withdraw",
            |_| json!({ "__wait_ms": 100 }),
        );
        w.end_turn("c1", "completed", json!({}), false).await;
        let order: Vec<String> = (calls(&w).into_iter())
            .filter_map(|(function, p)| match function.as_str() {
                "harness::ask::withdraw#answered" => p["question_id"].as_str().map(str::to_string),
                "harness::turn::report" if p["turn_id"] == "t3" => Some("report".into()),
                _ => None,
            })
            .collect();
        assert_eq!(
            order.last().map(String::as_str),
            Some("report"),
            "{order:?}"
        );
        let mut withdrawn = order[..order.len() - 1].to_vec();
        withdrawn.sort();
        assert_eq!(withdrawn, ["cc_p_old", "cc_p_r1"]);
    }

    // Prevents: a message to the conversation taken as a no to what its
    // sub-agent asks, and lost to Claude Code.
    #[tokio::test]
    async fn a_message_is_no_answer_to_a_sub_agents_card_unless_it_chooses() {
        for (by_sub_agent, waits) in [(true, true), (false, false)] {
            let root = tempfile::tempdir().unwrap();
            let w = worker(root.path());
            let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
            let mut event = bash_event(&cwd, "r1");
            if by_sub_agent {
                event["agent_id"] = json!("a1");
            }
            let hook = asked(&w, event).await;
            let behind = |text: &str| {
                let message = json!({ "role": "user", "content": text });
                w.with("c1", |s| waits_behind(&s.asks, &message)).unwrap()
            };
            assert_eq!(behind("Now write the changelog"), waits);
            assert_eq!(behind("Note: Permission is granted"), waits);
            for answer in [
                "Permission: Allow once",
                "deny",
                "Permission: only run the billing tests",
            ] {
                assert!(!behind(answer), "{answer}");
            }
            hook.abort();
        }
    }

    // Prevents: a message that waits for a sub-agent's card with nothing in
    // the chat that says so.
    #[tokio::test]
    async fn a_message_that_waits_for_a_sub_agents_card_says_why() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut event = bash_event(&cwd, "r1");
        event["agent_id"] = json!("a1");
        let hook = asked(&w, event).await;
        w.with("c1", |s| s.turn = None);
        w.on_turn(json!({
            "session_id": "c1", "turn_id": "t2", "user_entry_id": "e2",
            "message": { "role": "user", "content": "Now write the changelog" },
        }))
        .await;
        for _ in 0..100 {
            if w.with("c1", |s| s.turn.is_none()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(tests_support::notices(&w), [BEHIND_SUB_AGENT]);
        assert_eq!(
            w.with("c1", |s| (s.asks.len(), s.behind.len())),
            Some((1, 1))
        );
        assert!(calls_to(&w, "harness::ask::answer").is_empty());
        hook.abort();
    }

    // Prevents: what a sub-agent in the background asks refused, and the
    // sub-agent stopped, because the conversation's own turn finished just
    // then. A Stop, and a turn that failed, still take it along.
    #[tokio::test]
    async fn a_finished_turn_leaves_a_sub_agents_card_open() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut event = bash_event(&cwd, "r1");
        event["agent_id"] = json!("a1");
        let hook = asked(&w, event).await;
        // The harness lists it with the turn it opened in.
        tests_support::reply(
            &w,
            "harness::ask::list",
            |_| json!({ "entries": [{ "question_id": "cc_p_r1", "turn_id": "t3", "state": "open" }] }),
        );
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        w.end_turn("c1", "completed", json!({}), false).await;
        assert!(
            tests_support::turn_reports(&w)
                .iter()
                .any(|(turn, status)| turn == "t3" && status == "completed")
        );
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
        assert!(!hook.is_finished());

        w.with("c1", |s| s.turn = Some(Turn::new("t4", now_ms())));
        w.end_turn("c1", "cancelled", json!({}), false).await;
        let refused = hook.await.unwrap().unwrap();
        assert_eq!(
            refused["hookSpecificOutput"]["decision"]["behavior"],
            "deny"
        );
        assert!(!calls_to(&w, "harness::ask::withdraw").is_empty());
    }

    // Prevents: an agent told that its sub-agent finished while a card of
    // that sub-agent's waits, after which it takes no other task.
    #[tokio::test]
    async fn the_end_of_an_agents_sub_agent_leaves_no_card() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.with("c1", |s| s.delegated = true);
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut event = bash_event(&cwd, "r1");
        event["agent_id"] = json!("a1");
        let hook = asked(&w, event).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        assert!(hook.await.unwrap().is_some());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(0));
    }

    // Prevents: one withdrawal the harness is slow to answer using up the
    // wait of the turn's other cards, holding the turn's end past it, or
    // being dropped once the end went out.
    #[tokio::test]
    async fn a_slow_withdrawal_holds_neither_the_other_cards_nor_the_end() {
        use crate::cli::worker::tests_support::reply;
        use std::sync::Mutex;
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        // The harness still lists the turn's own card beside an older one.
        reply(&w, "harness::ask::list", |_| {
            json!({ "entries": [
                { "question_id": "cc_p_r1", "turn_id": "t3", "state": "open" },
                { "question_id": "cc_p_old", "turn_id": "t3", "state": "open" },
            ] })
        });
        let asked_for = Arc::new(Mutex::new(Vec::new()));
        let at_report = Arc::new(Mutex::new(None));
        let done = asked_for.clone();
        // Answered well after the 3 s the end waits.
        reply(&w, "harness::ask::withdraw", move |p| {
            done.lock().unwrap().push(p["question_id"].clone());
            let wait = if p["question_id"] == "cc_p_r1" {
                4_500
            } else {
                0
            };
            json!({ "__wait_ms": wait })
        });
        let (done, seen) = (asked_for.clone(), at_report.clone());
        reply(&w, "harness::turn::report", move |p| {
            if p["turn_id"] == "t3" {
                *seen.lock().unwrap() = Some(done.lock().unwrap().clone());
            }
            json!({})
        });
        let slow_answered = || {
            (calls_to(&w, "harness::ask::withdraw#answered").iter())
                .any(|p| p["question_id"] == "cc_p_r1")
        };
        w.end_turn("c1", "completed", json!({}), false).await;
        assert!(!slow_answered(), "the end waited for the slow card");
        // The own card is asked for again while the harness lists it: a
        // withdrawal that ran ahead of its card's opening has a second try.
        assert_eq!(
            *at_report.lock().unwrap(),
            Some(vec![json!("cc_p_r1"), json!("cc_p_r1"), json!("cc_p_old")])
        );
        // The slow withdrawal goes on behind the end.
        for _ in 0..80 {
            if slow_answered() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            slow_answered(),
            "the slow withdrawal was dropped with the wait"
        );
    }

    // Prevents: a card left open with nobody to answer it when its turn ends
    // while the card is still opening: the end's withdrawal reaches the
    // harness before the card does. Also when the open's answer is lost, and
    // with the reason the end gave.
    #[tokio::test]
    async fn a_card_that_opens_after_its_turn_ended_is_withdrawn() {
        use crate::cli::worker::tests_support::reply;
        let ends = [
            ("cancelled", json!({}), WITHDRAW_TURN_STOPPED),
            (
                "failed",
                json!({ "error_kind": "agent_exited" }),
                WITHDRAW_HOOK_GONE,
            ),
        ];
        for (status, extra, reason) in ends {
            for opened in [
                json!({ "__wait_ms": 600 }),
                json!({ "__wait_ms": 600, "__error": "timed out" }),
            ] {
                let root = tempfile::tempdir().unwrap();
                let w = worker(root.path());
                let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
                let answer = opened.clone();
                reply(&w, "harness::ask::open", move |_| answer.clone());
                let abort = Abort::default();
                let hook = asked_with(&w, bash_event(&cwd, "r1"), abort.clone()).await;
                w.end_turn("c1", status, extra.clone(), false).await;
                let at_end = calls_to(&w, "harness::ask::withdraw").len();
                // What ended the turn drops Claude Code's hook as well.
                abort.fire();
                hook.await.unwrap();
                let withdrawn = calls_to(&w, "harness::ask::withdraw");
                assert_eq!(
                    (at_end, withdrawn.len()),
                    (1, 2),
                    "{status} {opened}: {withdrawn:?}"
                );
                for call in &withdrawn {
                    assert_eq!(call["question_id"], "cc_p_r1");
                    assert_eq!(call["reason"], reason, "{status} {opened}");
                }
            }
        }
    }

    // Prevents: a turn that never ends because the harness refused to list
    // or withdraw its cards.
    #[tokio::test]
    async fn a_turn_ends_when_its_cards_cannot_be_withdrawn() {
        use crate::cli::worker::tests_support::{reply, turn_reports};
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        for function in ["harness::ask::list", "harness::ask::withdraw"] {
            reply(&w, function, |_| json!({ "__error": "refused" }));
        }
        w.end_turn("c1", "completed", json!({}), false).await;
        let reports = turn_reports(&w);
        assert!(
            reports.contains(&("t3".into(), "completed".into())),
            "{reports:?}"
        );
    }

    // Prevents: the Chat's message shown twice, with a second turn, when
    // Claude Code's permission hook beats its transcript: the card ends the
    // asking turn before the prompt's line is read (seen live on tier 2).
    #[tokio::test]
    async fn a_prompt_read_after_its_card_opened_is_the_chats() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        for _ in 0..100 {
            if w.with("c1", |s| s.turn.is_none()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(w.with("c1", |s| s.prompt_owed.is_some()).unwrap());
        let line = |uuid: &str, text: &str| json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } });
        w.on_user("c1", &line("p1", "run the tests")).await;
        assert!(calls_to(&w, "harness::send").is_empty());
        // One prompt only: the next one was typed in the terminal.
        w.on_user("c1", &line("p2", "and the linter")).await;
        let sent = calls_to(&w, "harness::send");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["message"], "and the linter");
    }

    // Prevents: a prompt typed in the terminal long after a card ended its
    // turn being taken for the Chat's own (and never reaching the Chat).
    #[tokio::test]
    async fn an_owed_prompt_expires() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let line = |uuid: &str, text: &str| json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } });
        let stale = now_ms() - crate::cli::sess::PROMPT_OWED_MS - 1;
        w.with("c1", |s| {
            s.turn = None;
            s.prompt_owed = Some(stale);
        });
        w.on_user("c1", &line("p1", "typed much later")).await;
        assert_eq!(w.with("c1", |s| s.prompt_owed), Some(None));
        let sent = calls_to(&w, "harness::send");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["message"], "typed much later");
        // Fresh, it is the Chat's.
        w.with("c1", |s| s.prompt_owed = Some(now_ms()));
        w.on_user("c1", &line("p2", "the chat's")).await;
        assert_eq!(calls_to(&w, "harness::send").len(), 1);
    }

    // Prevents: "Permission: Allow once" sent as a message (an app on a
    // harness without ask::answer) for the oldest card landing on the newest
    // one: with several open, a message answers none and says so (A1 review).
    #[tokio::test]
    async fn a_message_answers_a_card_only_when_it_is_the_only_one() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let first = asked(&w, bash_event(&cwd, "r1")).await;
        w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
        let second = {
            let (w, event) = (w.clone(), bash_event(&cwd, "r2"));
            tokio::spawn(async move { w.on_hook(event, Abort::default()).await })
        };
        for _ in 0..100 {
            if w.with("c1", |s| s.asks.len()) == Some(2) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(2));
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        let message = json!({ "role": "user", "content": "Permission: Allow once" });
        w.answer_by_message("c1", &message).await;
        assert!(calls_to(&w, "harness::ask::answer").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(2));
        assert!(tests_support::notices(&w).iter().any(|n| n == SEVERAL_OPEN));
        // The message's turn does not stay working.
        assert!(
            tests_support::turn_reports(&w)
                .iter()
                .any(|(t, status)| t == "t3" && status == "completed")
        );
        // One card left: the message answers it, the one it can only mean.
        w.on_answer(json!({
            "session_id": "c1", "question_id": "cc_p_r2",
            "answers": [{ "header": "Permission", "choice": DENY }], "dismissed": false,
        }))
        .await;
        second.await.unwrap();
        w.with("c1", |s| s.turn = Some(Turn::new("t4", now_ms())));
        w.answer_by_message("c1", &message).await;
        let answered = calls_to(&w, "harness::ask::answer");
        assert_eq!(answered.len(), 1, "{answered:?}");
        assert_eq!(answered[0]["question_id"], "cc_p_r1");
        first.abort();
    }

    // Prevents: a message answering this worker's one card while the
    // harness shows another open card in the conversation (an earlier
    // worker's, a sub-agent's): "Allow once" meant for that one would land
    // here.
    #[tokio::test]
    async fn a_message_counts_the_cards_the_harness_shows() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut child = Sess::new("c1_sub", &cwd);
        child.parent = Some("c1".into());
        w.world().sessions.insert("c1_sub".into(), child);
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        tests_support::reply(&w, "harness::ask::list", |p| {
            if p["session_id"] == "c1_sub" {
                json!({ "entries": [{ "question_id": "cc_q_sub", "state": "open" }] })
            } else {
                json!({ "entries": [{ "question_id": "cc_p_r1", "state": "open" }] })
            }
        });
        w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
        let message = json!({ "role": "user", "content": "Permission: Allow once" });
        w.answer_by_message("c1", &message).await;
        assert!(calls_to(&w, "harness::ask::answer").is_empty());
        assert!(tests_support::notices(&w).iter().any(|n| n == SEVERAL_OPEN));
        let lists = calls_to(&w, "harness::ask::list");
        assert!(
            lists.iter().any(|p| p["session_id"] == "c1_sub"),
            "{lists:?}"
        );
        // Only this card open anywhere: the message answers it.
        tests_support::reply(
            &w,
            "harness::ask::list",
            |_| json!({ "entries": [{ "question_id": "cc_p_r1", "state": "open" }] }),
        );
        w.with("c1", |s| s.turn = Some(Turn::new("t3", now_ms())));
        w.answer_by_message("c1", &message).await;
        assert_eq!(calls_to(&w, "harness::ask::answer").len(), 1);
        hook.abort();
    }

    // Prevents: a message answering this worker's one card while the
    // harness could not list a sub-agent's cards: "Allow once" meant for a
    // card it would have shown landing here (PR #2225 review).
    #[tokio::test]
    async fn a_message_answers_no_card_when_the_cards_cannot_be_listed() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut child = Sess::new("c1_sub", &cwd);
        child.parent = Some("c1".into());
        w.world().sessions.insert("c1_sub".into(), child);
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        tests_support::reply(&w, "harness::ask::list", |p| {
            if p["session_id"] == "c1_sub" {
                json!({ "__error": "timeout" })
            } else {
                json!({ "entries": [{ "question_id": "cc_p_r1", "state": "open" }] })
            }
        });
        w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
        let message = json!({ "role": "user", "content": "Permission: Allow once" });
        w.answer_by_message("c1", &message).await;
        assert!(calls_to(&w, "harness::ask::answer").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
        assert!(
            tests_support::notices(&w)
                .iter()
                .any(|n| n == UNLISTED_OPEN)
        );
        hook.abort();
    }

    // Prevents: an open card past the first page of `harness::ask::list`
    // (100 entries, answered ones included) missed by the counts and the
    // clean-ups (PR #2225 review).
    #[tokio::test]
    async fn the_open_cards_are_read_on_every_page() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        tests_support::reply(&w, "harness::ask::list", |p| match p["cursor"].as_str() {
            None => {
                json!({ "entries": [{ "question_id": "cc_p_a", "state": "open" }], "cursor": "c1/cc_p_a" })
            }
            Some(_) => json!({ "entries": [{ "question_id": "cc_term_b", "state": "open" }] }),
        });
        let open = w.open_asks("c1").await.unwrap();
        let ids: Vec<&str> = open["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["question_id"].as_str())
            .collect();
        assert_eq!(ids, ["cc_p_a", "cc_term_b"]);
        let asked = calls_to(&w, "harness::ask::list");
        assert_eq!(asked[0]["state"], "open");
        assert_eq!(asked[1]["cursor"], "c1/cc_p_a");
        assert!(w.withdraw_stale_cards("c1").await);
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["question_id"], "cc_term_b");
        // A page that never ends is not all there is.
        tests_support::reply(&w, "harness::ask::list", |p| {
            let n = p["cursor"].as_str().map_or(0, |c| c.len());
            json!({ "entries": [], "cursor": "x".repeat(n + 1) })
        });
        assert!(w.open_asks("c1").await.is_err());
    }

    // Prevents: a terminal card opened for a dialog that closed while its
    // card was being set up (the tick let go of it and found no waiter to
    // settle): the card stayed open with nothing behind it (PR #2225 review).
    #[tokio::test]
    async fn a_terminal_card_opens_only_while_its_dialog_waits() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let request = crate::cli::permit::terminal_card("dialog", None, "Do you want to proceed?");
        let answer = w
            .open_card("c1", "cc_term_gone", request, Abort::default())
            .await;
        assert!(answer.is_none());
        assert!(calls_to(&w, "harness::ask::open").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(0));
    }

    // Prevents: a card opened while a launch waits for Claude Code's prompt
    // (a terminal card for a dialog in the way) ending the turn whose
    // message is not typed yet with the message lost, or a prompt typed in
    // the terminal soon after taken for it (PR #2225 review).
    #[tokio::test]
    async fn a_card_during_a_launch_keeps_the_message_of_its_turn() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.with("c1", |s| {
            let mut turn = Turn::new("t1", now_ms());
            turn.untyped = true;
            s.turn = Some(turn);
            s.unsent = Some(json!({ "role": "user", "content": "go on" }));
            s.ready_wait = true;
            s.term_card = Some(("cc_term_l".into(), "Do you want to proceed?".into()));
        });
        let card = {
            let w = w.clone();
            let request =
                crate::cli::permit::terminal_card("dialog", None, "Do you want to proceed?");
            tokio::spawn(async move {
                w.open_card("c1", "cc_term_l", request, Abort::default())
                    .await
            })
        };
        for _ in 0..100 {
            if !calls_to(&w, "harness::ask::open").is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(calls_to(&w, "harness::ask::open").len(), 1);
        assert_eq!(w.with("c1", |s| s.turn_id()), Some(None));
        assert_eq!(
            w.with("c1", |s| s.behind[0].message["content"].clone()),
            Some(json!("go on"))
        );
        assert_eq!(w.with("c1", |s| s.prompt_owed), Some(None));
        card.abort();
        // A hook card ends the turn, but a message never typed is owed
        // nothing: a prompt typed in the terminal is the person's own.
        w.with("c1", |s| {
            s.ready_wait = false;
            s.asks.clear();
            s.behind.clear();
            let mut turn = Turn::new("t2", now_ms());
            turn.untyped = true;
            s.turn = Some(turn);
        });
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        for _ in 0..100 {
            if w.with("c1", |s| s.turn.is_none()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.with("c1", |s| s.turn.is_none()), Some(true));
        assert_eq!(w.with("c1", |s| s.prompt_owed), Some(None));
    }

    // Prevents: a message sent while a launch waits on a card taken as the
    // card's answer (an ordinary message consumed, or bound to whichever
    // card is open by then) (PR #2225 review): it waits in the queue, and
    // the card keeps waiting for its own answer.
    #[tokio::test]
    async fn a_message_during_a_launch_on_a_card_waits_in_the_queue() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.mark_resumed();
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let _hook = asked(&w, bash_event(&cwd, "r1")).await;
        w.with("c1", |s| {
            let mut turn = Turn::new("t1", now_ms());
            turn.untyped = true;
            s.turn = Some(turn);
            s.ready_wait = true;
        });
        let taken = w
            .on_steer(json!({
                "session_id": "c1", "turn_id": "t1", "user_entry_id": "e1",
                "message": { "role": "user", "content": "Please summarize the changes" },
            }))
            .await;
        assert_eq!(taken["accepted"], false, "{taken}");
        assert!(
            taken["reason"].as_str().unwrap().contains("card"),
            "{taken}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(calls_to(&w, "harness::ask::answer").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
        assert_eq!(w.with("c1", |s| s.turn_id()), Some(Some("t1".into())));
    }

    // Prevents: an agent's sub-agent ending its turn when a permission card
    // opens, as the person's own conversation does for the apps' answer by
    // message. The harness then told the agent that the sub-agent had
    // finished while it only waited on the person, and started the agent's
    // queued message, which the sub-agent refused (only the person answers
    // its cards), failing that turn for good. The card's answer goes on in
    // the turn that asked, which Claude Code ends with its work.
    #[tokio::test]
    async fn a_card_in_an_agents_sub_agent_keeps_the_turn_that_asked() {
        for delegated in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let w = worker(root.path());
            w.with("c1", |s| {
                s.delegated = delegated;
                if let Some(turn) = s.turn.as_mut() {
                    turn.prompt_seen = true;
                }
            });
            let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
            let hook = asked(&w, bash_event(&cwd, "r1")).await;
            // The card is in the transcript: the asking turn's end, if any,
            // comes right after.
            let until = now_ms() + 2_000;
            while !calls_to(&w, "session::append")
                .iter()
                .any(|p| p["entry_id"] == "e_t1_cc_p_r1")
            {
                assert!(
                    now_ms() < until,
                    "no transcript card (delegated: {delegated})"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let until = now_ms() + 2_000;
            while !delegated && w.with("c1", |s| s.turn.is_some()) == Some(true) {
                assert!(now_ms() < until, "the person's turn did not end");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            if delegated {
                assert_eq!(w.with("c1", |s| s.turn_id()), Some(Some("t1".into())));
                assert!(tests_support::turn_reports(&w).is_empty());
            } else {
                assert_eq!(w.with("c1", |s| s.turn.is_none()), Some(true));
                assert_eq!(
                    tests_support::turn_reports(&w),
                    [("t1".to_string(), "completed".to_string())]
                );
                hook.abort();
                continue;
            }
            let answer = w
                .on_answer(json!({
                    "session_id": "c1", "question_id": "cc_p_r1",
                    "answers": [{ "header": "Permission", "choice": crate::cli::permission::ALLOW_ONCE }],
                    "dismissed": false, "by": { "channel": "chat", "user": "Pixel · 3f2a" },
                }))
                .await;
            assert_eq!(answer, json!({ "delivered": true }));
            let output = hook.await.unwrap().unwrap();
            assert_eq!(
                output["hookSpecificOutput"]["decision"]["behavior"],
                "allow"
            );
            // Claude Code goes on in the turn that asked: none of its own.
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(w.with("c1", |s| s.turn_id()), Some(Some("t1".into())));
            assert!(tests_support::turn_reports(&w).is_empty());
        }
    }

    // Prevents: a permission asked for while another card waits getting none:
    // with no turn running, none can be opened for it (the waiting card holds
    // back its wake), and its hook gave up after 15 seconds, leaving Claude
    // Code's dialog in the terminal (two sub-agents, 2026-12-24).
    #[tokio::test]
    async fn a_card_opens_while_another_waits_and_no_turn_runs() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        tests_support::reply(
            &w,
            "harness::status",
            |_| json!({ "status": "completed", "turn_id": "t1" }),
        );
        let first = asked(&w, bash_event(&cwd, "r1")).await;
        // The turn that asked ended with its card.
        for _ in 0..100 {
            if w.with("c1", |s| s.turn.is_none()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.with("c1", |s| s.turn.is_none()), Some(true));
        let second = {
            let (w, event) = (w.clone(), bash_event(&cwd, "r2"));
            tokio::spawn(async move { w.on_hook(event, Abort::default()).await })
        };
        let end = now_ms() + 3_000;
        while calls_to(&w, "harness::ask::open").len() < 2 {
            assert!(now_ms() < end, "no card for the second");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let opened: Vec<(Value, Value)> = calls_to(&w, "harness::ask::open")
            .into_iter()
            .map(|p| (p["question_id"].clone(), p["turn_id"].clone()))
            .collect();
        assert_eq!(
            opened,
            [
                (json!("cc_p_r1"), json!("t1")),
                (json!("cc_p_r2"), json!("t1"))
            ]
        );
        // No turn opened for it, and both wait.
        assert!(calls_to(&w, "harness::send").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(2));
        first.abort();
        second.abort();
    }

    // Prevents: a resumed worker leaving open for good a hook card whose
    // hook never came back (Claude Code exited with it), or withdrawing one
    // whose hook did come back or is about to (D116).
    #[tokio::test]
    async fn a_resumed_worker_withdraws_hook_cards_nobody_waits_on() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        let list = json!({ "entries": [
            { "question_id": "cc_p_r1", "state": "open" },
            { "question_id": "cc_p_gone", "state": "open" },
            { "question_id": "cc_q_gone", "state": "open" },
            { "question_id": "cc_trust_x", "state": "open" },
        ] });
        let reply = list.clone();
        tests_support::reply(&w, "harness::ask::list", move |_| reply.clone());
        // The card r1's hook is in flight: nothing goes while it is.
        w.withdraw_orphan_hook_cards("c1").await;
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());
        hook.abort();
        for _ in 0..100 {
            if w.with("c1", |s| s.hooks_in_flight) == Some(0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // A hook arriving during the list call keeps every card.
        let w2 = Arc::downgrade(&w);
        let reply = list.clone();
        tests_support::reply(&w, "harness::ask::list", move |_| {
            if let Some(w) = w2.upgrade() {
                w.with("c1", |s| s.hooks_in_flight += 1);
            }
            reply.clone()
        });
        w.withdraw_orphan_hook_cards("c1").await;
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());
        w.with("c1", |s| s.hooks_in_flight = 0);
        // No hook: the cards no waiter holds go, hook_gone; r1 still has its
        // waiter here, and trust cards are not hook cards.
        w.with("c1", |s| s.asks.retain(|(q, _)| q == "cc_p_r1"));
        let reply = list.clone();
        tests_support::reply(&w, "harness::ask::list", move |_| reply.clone());
        w.withdraw_orphan_hook_cards("c1").await;
        let withdrawn: Vec<(String, String)> = calls_to(&w, "harness::ask::withdraw")
            .iter()
            .map(|p| {
                (
                    p["question_id"].as_str().unwrap().to_string(),
                    p["reason"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            withdrawn,
            [
                ("cc_p_gone".to_string(), "hook_gone".to_string()),
                ("cc_q_gone".to_string(), "hook_gone".to_string())
            ]
        );
    }

    // Prevents: an answer given right after a restart, before the hook is back
    // for its card, that Claude Code never gets.
    #[tokio::test]
    async fn an_answer_that_is_there_before_its_hook_reaches_it() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        // As after a restart: no turn runs, and the harness, which took the
        // answer first, lists the card no more and opens no other for it.
        w.with("c1", |s| s.turn = None);
        tests_support::reply(&w, "harness::ask::list", |_| json!({ "entries": [] }));
        tests_support::reply(
            &w,
            "harness::ask::open",
            |_| json!({ "__error": "ask.question_closed" }),
        );
        let answer = {
            let w = w.clone();
            tokio::spawn(async move {
                w.on_answer(json!({
                    "session_id": "c1", "question_id": "cc_p_r1",
                    "answers": [{ "header": "Permission", "choice": DENY }], "dismissed": false,
                }))
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!answer.is_finished());
        let hook = w
            .on_hook(bash_event(&cwd, "r1"), Abort::default())
            .await
            .unwrap();
        assert_eq!(
            hook["hookSpecificOutput"]["decision"]["behavior"], "deny",
            "{hook}"
        );
        assert_eq!(answer.await.unwrap()["delivered"], true);
        assert!(tests_support::notices(&w).is_empty());
        assert!(calls_to(&w, "harness::ask::open").is_empty());
        assert_eq!(w.with("c1", |s| s.early_answers.len()), Some(0));
    }

    // Prevents: an answer lost without a word when Claude Code went away with
    // its question and the card is not withdrawn yet.
    #[tokio::test]
    async fn an_answer_no_hook_comes_for_says_so_in_the_chat() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let answer = |question: &str, dismissed: bool| {
            json!({
                "session_id": "c1", "question_id": question, "answers": [],
                "answer_text": "Color: Blue", "dismissed": dismissed,
            })
        };
        let given = w.on_answer(answer("cc_q_gone", false)).await;
        assert_eq!(given["delivered"], false);
        // What was answered stays there to send again; a permission does not.
        let said = tests_support::notices(&w);
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with(NOBODY_WAITED), "{said:?}");
        assert!(said[0].ends_with("as a message:\nColor: Blue"), "{said:?}");
        w.on_answer(answer("cc_p_gone", false)).await;
        assert_eq!(tests_support::notices(&w)[1..], [NOBODY_WAITED]);
        let sign_in = nobody_waited("cc_q_gone", Some("Next: Please run /login"));
        assert_eq!(sign_in, NOBODY_WAITED);
        assert_eq!(w.with("c1", |s| s.early_answers.len()), Some(0));
        for told in [answer("cc_q_gone", true), answer("cc_trust_x", false)] {
            assert_eq!(w.on_answer(told).await["delivered"], false);
        }
        assert_eq!(tests_support::notices(&w).len(), 2);
    }

    // Prevents: a card withdrawn without a reason when Claude Code's hook
    // went away (hook_gone, §6.2).
    #[tokio::test]
    async fn a_hook_that_went_away_withdraws_its_card() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let abort = Abort::default();
        let hook = {
            let (w, abort) = (w.clone(), abort.clone());
            let event = bash_event(&cwd, "r1");
            tokio::spawn(async move { w.on_hook(event, abort).await })
        };
        for _ in 0..100 {
            if w.with("c1", |s| !s.asks.is_empty()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        abort.fire();
        assert_eq!(hook.await.unwrap(), None);
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["reason"], "hook_gone");
    }

    // Prevents: a card withdrawn as hook_gone when the person pressed Stop
    // (Escape closes Claude Code's dialog and drops its hook before the turn
    // ends; seen live on tier 2): that is turn_stopped (§6.2).
    #[tokio::test]
    async fn a_hook_dropped_by_a_stop_withdraws_as_turn_stopped() {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let abort = Abort::default();
        let hook = {
            let (w, abort) = (w.clone(), abort.clone());
            let event = bash_event(&cwd, "r1");
            tokio::spawn(async move { w.on_hook(event, abort).await })
        };
        for _ in 0..100 {
            if w.with("c1", |s| !s.asks.is_empty()) == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The card's turn ended when it opened; the person stops the next one.
        w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
        let cancelling = w
            .on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
            .await;
        assert_eq!(cancelling["cancelling"], true);
        abort.fire();
        assert_eq!(hook.await.unwrap(), None);
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["reason"], "turn_stopped");
    }

    /// A line of Claude Code's transcript written now: the call `call` of Bash.
    fn call_line(call: &str, command: &str) -> Value {
        json!({
            "type": "assistant", "uuid": format!("u-{call}"), "timestamp": iso(now_ms()),
            "message": { "id": format!("m-{call}"), "role": "assistant", "stop_reason": "tool_use", "content": [
                { "type": "tool_use", "id": call, "name": "Bash", "input": { "command": command, "description": "Run the tests" } },
            ] },
        })
    }

    /// The result of `call`, as Claude Code 2.1.357 writes one: refused by
    /// itself when `denial` names how, else what the command gave.
    fn result_line(call: &str, denial: Option<&str>) -> Value {
        let text = match denial {
            Some("user-rejected") => "The user doesn't want to proceed with this tool use.",
            Some(_) => {
                "Permission for this command was denied by a built-in Claude Code safety check, not by the user."
            }
            None => "ok",
        };
        let mut line = json!({
            "type": "user", "uuid": format!("r-{call}"), "timestamp": iso(now_ms()),
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": call, "content": text, "is_error": denial.is_some() },
            ] },
        });
        if let Some(kind) = denial {
            line["toolDenialKind"] = json!(kind);
        }
        line
    }

    fn iso(ms: u64) -> String {
        let at = time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).unwrap();
        format!(
            "{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute(),
            at.second(),
            ms % 1000
        )
    }

    fn write_lines(file: &Path, lines: &[Value]) {
        use std::io::Write;
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap();
        for line in lines {
            writeln!(f, "{line}").unwrap();
        }
    }

    /// [`worker`], its transcript in a file of its own.
    fn worker_with_transcript(root: &Path) -> (Arc<Worker>, std::path::PathBuf) {
        let w = worker(root);
        let file = root.join("u1.jsonl");
        std::fs::write(&file, "").unwrap();
        w.with("c1", |s| s.file = Some(file.clone()));
        (w, file)
    }

    async fn ended(hook: tokio::task::JoinHandle<Option<Value>>) -> Option<Value> {
        tokio::time::timeout(Duration::from_secs(5), hook)
            .await
            .expect("the hook is let go")
            .unwrap()
    }

    async fn turns_opened(w: &Worker) -> usize {
        for _ in 0..50 {
            if !calls_to(w, "harness::send").is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        calls_to(w, "harness::send").len()
    }

    // Prevents: a card nobody can answer any more left open after Claude
    // Code refused the call by itself (its safety check asks for 2 minutes,
    // also in bypass mode, and leaves the hook running), with the
    // conversation reading done while Claude Code goes on.
    #[tokio::test]
    async fn a_card_goes_when_claude_code_refuses_its_call_by_itself() {
        let root = tempfile::tempdir().unwrap();
        let (w, file) = worker_with_transcript(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        write_lines(&file, &[call_line("toolu_1", "npm test")]);
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        assert_eq!(w.with("c1", |s| s.turn.is_none()), Some(true));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());

        write_lines(&file, &[result_line("toolu_1", Some("permission-rule"))]);
        assert_eq!(ended(hook).await, None);
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
        assert_eq!(withdrawn[0]["question_id"], "cc_p_r1");
        assert_eq!(withdrawn[0]["reason"], "hook_gone");
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(0));
        assert_eq!(turns_opened(&w).await, 1, "Claude Code goes on in a turn");
    }

    // Prevents: a call that ran, or that the person refused in the terminal,
    // read as one Claude Code stopped asking about.
    #[tokio::test]
    async fn a_card_whose_call_ended_says_who_answered() {
        for (denial, detail) in [(None, "allowed"), (Some("user-rejected"), "denied")] {
            let root = tempfile::tempdir().unwrap();
            let (w, file) = worker_with_transcript(root.path());
            let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
            write_lines(&file, &[call_line("toolu_1", "npm test")]);
            let hook = asked(&w, bash_event(&cwd, "r1")).await;
            write_lines(&file, &[result_line("toolu_1", denial)]);
            assert_eq!(ended(hook).await, None);
            let withdrawn = calls_to(&w, "harness::ask::withdraw");
            assert_eq!(withdrawn[0]["reason"], "answered_in_terminal");
            assert_eq!(withdrawn[0]["detail"], detail);
        }
    }

    // Prevents: another call's result taking the card: one of the same
    // command from before it asked, one beside it, one of a sub-agent.
    #[tokio::test]
    async fn another_calls_result_leaves_the_card() {
        let root = tempfile::tempdir().unwrap();
        let (w, file) = worker_with_transcript(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        write_lines(
            &file,
            &[
                call_line("toolu_0", "npm test"),
                result_line("toolu_0", None),
            ],
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        write_lines(
            &file,
            &[
                call_line("toolu_1", "npm test"),
                call_line("toolu_2", "npm test"),
                call_line("toolu_3", "npm run lint"),
                result_line("toolu_3", None),
                // One of two equal calls: which one the card is about is not known.
                result_line("toolu_2", None),
            ],
        );
        let mut child = Sess::new("c1-sub", &cwd);
        child.parent = Some("c1".into());
        child.agent_id = Some("a1".into());
        let sub = root.path().join("u1/subagents/agent-a1.jsonl");
        child.file = Some(sub.clone());
        w.world().sessions.insert("c1-sub".into(), child);
        w.world().by_agent.insert("a1".into(), "c1-sub".into());
        write_lines(
            &sub,
            &[
                call_line("toolu_9", "npm test"),
                result_line("toolu_9", Some("permission-rule")),
            ],
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());
        assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));

        write_lines(&file, &[result_line("toolu_1", Some("permission-rule"))]);
        assert_eq!(ended(hook).await, None);
        assert_eq!(calls_to(&w, "harness::ask::withdraw").len(), 1);
    }

    // Prevents: a card a restarted worker picks up left open, its call having
    // ended between the hook's arrival and the harness taking the card.
    #[tokio::test]
    async fn a_card_picked_up_again_knows_its_calls_early_result() {
        let root = tempfile::tempdir().unwrap();
        let (w, file) = worker_with_transcript(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let asked_ms = now_ms() - 1_000;
        tests_support::reply(&w, "harness::ask::list", move |_| {
            json!({ "entries": [{ "session_id": "c1", "question_id": "cc_p_r1", "turn_id": "t0",
                "state": "open", "deliver_to": PROVIDER, "asked_at": asked_ms + 60_000,
                "permission": { "asked_ms": asked_ms } }] })
        });
        write_lines(
            &file,
            &[
                call_line("toolu_1", "npm test"),
                result_line("toolu_1", Some("permission-rule")),
            ],
        );
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        assert_eq!(ended(hook).await, None);
        assert_eq!(
            calls_to(&w, "harness::ask::withdraw")[0]["reason"],
            "hook_gone"
        );
    }

    // Prevents: a stop of the turn before read as this card's, its
    // conversation left with no turn.
    #[tokio::test]
    async fn an_earlier_stop_is_not_the_cards() {
        let root = tempfile::tempdir().unwrap();
        let (w, file) = worker_with_transcript(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        w.with("c1", |s| s.stopped_ms = now_ms() - 1_000);
        write_lines(&file, &[call_line("toolu_1", "npm test")]);
        let hook = asked(&w, bash_event(&cwd, "r1")).await;
        write_lines(&file, &[result_line("toolu_1", Some("user-rejected"))]);
        assert_eq!(ended(hook).await, None);
        let withdrawn = calls_to(&w, "harness::ask::withdraw");
        assert_eq!(withdrawn[0]["reason"], "answered_in_terminal");
        assert_eq!(turns_opened(&w).await, 1);
    }

    // Prevents: a sub-agent's card left open: its call is in the
    // sub-agent's own transcript.
    #[tokio::test]
    async fn a_sub_agents_card_goes_with_its_own_call() {
        let root = tempfile::tempdir().unwrap();
        let (w, file) = worker_with_transcript(root.path());
        let cwd = w.with("c1", |s| s.cwd.clone()).unwrap();
        let mut child = Sess::new("c1-sub", &cwd);
        child.parent = Some("c1".into());
        child.agent_id = Some("a1".into());
        let sub = root.path().join("u1/subagents/agent-a1.jsonl");
        child.file = Some(sub.clone());
        w.world().sessions.insert("c1-sub".into(), child);
        w.world().by_agent.insert("a1".into(), "c1-sub".into());
        write_lines(&sub, &[call_line("toolu_9", "npm test")]);
        write_lines(&file, &[call_line("toolu_1", "npm test")]);
        let mut event = bash_event(&cwd, "r1");
        event["agent_id"] = json!("a1");
        let hook = asked(&w, event).await;
        write_lines(&file, &[result_line("toolu_1", None)]);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(calls_to(&w, "harness::ask::withdraw").is_empty());

        write_lines(&sub, &[result_line("toolu_9", Some("permission-rule"))]);
        assert_eq!(ended(hook).await, None);
        assert_eq!(
            calls_to(&w, "harness::ask::withdraw")[0]["reason"],
            "hook_gone"
        );
    }
}
