//! A pick reads the gate's answer. A move reads it and then takes it at release.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Asks, Mode, NeedsYes, Rights, call, is_gone, read_mode};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;
use crate::functions::switch::refused;
use crate::handoff::SWITCH_FAILED_ENTRY;
use crate::types::message::AgentMessage;

const CONFIRMED_MOVE: &str = "approval::confirmed-move";
pub(in crate::functions) const GATE_STOPPED: &str =
    "approval-gate isn't running. Start it, then move the chat.";

#[derive(Clone, Copy)]
pub(in crate::functions) enum Timing<'a> {
    Now,
    Pick,
    /// The id of the question the pick shows, if any.
    Send(Option<&'a str>),
}

impl Timing<'_> {
    pub(in crate::functions) fn valid_for_ms(self) -> i64 {
        match self {
            Self::Now => 10 * 60 * 1000,
            Self::Pick | Self::Send(_) => 24 * 60 * 60 * 1000,
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    question_id: String,
    sentence: String,
    mode: String,
    confirmed_at: i64,
    until: i64,
}

impl Answer {
    fn matches(&self, question: &NeedsYes, now: i64) -> bool {
        self.question_id == question.id
            && self.sentence == question.sentence
            && self.mode == question.mode
            && self.confirmed_at > 0
            && self.confirmed_at <= now
            && now.saturating_sub(self.confirmed_at) <= question.valid_for_ms
            && now < self.until
    }
}

impl Rights {
    /// An agent can say more at release than it says when asked again.
    /// The last failed move names the question, never the answer.
    async fn recall_release(&mut self, deps: &Deps) -> Result<(), HarnessError> {
        if self.from == III
            || !matches!(self.mode, Mode::Auto | Mode::Full)
            || self.asks == Asks::More
            || (self.follows && self.asks != Asks::AtRelease)
        {
            return Ok(());
        }
        let Some(entry) = deps.session().await.last_entry(&self.session_id).await? else {
            return Ok(());
        };
        let message = &entry["message"];
        let details = &message["details"];
        if message["custom_type"] == SWITCH_FAILED_ENTRY
            && details["from"] == self.from
            && details["to"] == self.to
        {
            self.recall(details["question_id"].as_str());
        }
        Ok(())
    }

    async fn answer(&self, deps: &Deps, end: bool) -> Result<Option<Answer>, HarnessError> {
        let ids = (
            self.session_id.as_str(),
            self.from.as_str(),
            self.to.as_str(),
        );
        let unread = || {
            refused(
                "confirmation_unread",
                "approval-gate didn't answer. Try moving the chat again in a moment.".into(),
                None,
                ids,
            )
        };
        let mut payload = json!({"session_id": self.session_id, "to": self.to});
        if end {
            payload["end"] = json!(true);
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        match call(deps, CONFIRMED_MOVE, payload, timeout).await {
            Ok(Value::Object(fields)) if fields.is_empty() => Ok(None),
            Ok(reply @ Value::Object(_)) => serde_json::from_value(reply)
                .map(Some)
                .map_err(|_| unread()),
            Err(error) if is_gone(&error) => match read_mode(deps, &self.session_id).await {
                Ok(Mode::GateStopped | Mode::NoGate) => {
                    Err(refused("mode_unread", GATE_STOPPED.into(), None, ids))
                }
                Ok(_) => Err(refused(
                    "confirmation_unavailable",
                    "Update approval-gate, then move the chat.".into(),
                    None,
                    ids,
                )),
                Err(_) => Err(unread()),
            },
            Ok(_) | Err(_) => Err(unread()),
        }
    }

    pub(in crate::functions) async fn awaiting(
        &mut self,
        deps: &Deps,
        timing: Timing<'_>,
    ) -> Result<Option<NeedsYes>, HarnessError> {
        if self.mode == Mode::GateStopped {
            return Err(refused(
                "mode_unread",
                GATE_STOPPED.into(),
                None,
                (&self.session_id, &self.from, &self.to),
            ));
        }
        if let Timing::Send(shown) = timing {
            self.recall(shown);
        }
        self.recall_release(deps).await?;
        if self.question().is_none() {
            return Ok(None);
        }
        let answer = self.answer(deps, false).await?;
        if let Some(answer) = &answer {
            self.recall(Some(&answer.question_id));
        }
        Ok(self
            .question()
            .filter(|q| !answer.is_some_and(|a| a.matches(q, AgentMessage::now_ms()))))
    }

    /// The answer taken here counts only for this question, even if release
    /// brings up another one.
    pub(in crate::functions) async fn take(
        &self,
        deps: &Deps,
    ) -> Result<Option<NeedsYes>, HarnessError> {
        let Some(question) = self.question() else {
            return Ok(None);
        };
        let answer = self.answer(deps, true).await?;
        Ok(answer
            .filter(|a| a.matches(&question, AgentMessage::now_ms()))
            .map(|_| question))
    }
}
