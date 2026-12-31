//! The one message to a conversation whose turn is over when a page is free that
//! a person kept its agent from (`Holds::owed`). An agent in a turn hears by what
//! it calls. A call that names no conversation, and whose tab names none, is of an
//! agent that nobody can write to.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use super::Sessions;
use crate::caller::MAX_PARENTS;
use crate::holder::{Free, words};

/// Called when a conversation that is waited for rests.
const TURN_OVER_FN: &str = "browser::on-turn-over";

/// From the end of a hold until its agents are looked at. An answer that is on
/// its way arrives, and an observer of the agent's own has begun its turn.
const GRACE: Duration = Duration::from_secs(2);
/// A turn whose end was not heard is looked at again after this long.
const AGAIN: Duration = Duration::from_secs(60);
/// The harness answers a send once the turn has begun.
const SEND_MS: u64 = 30_000;
const ASK_MS: u64 = 10_000;
/// An observer that takes longer is left to become active by itself.
const PATIENCE: Duration = Duration::from_secs(5);

/// Which conversation rests is not read: the harness is asked about each that is
/// waited for.
#[derive(Debug, Deserialize, JsonSchema)]
struct TurnOverInput {}

#[derive(Debug, Serialize, JsonSchema)]
struct TurnOverOutput {
    ok: bool,
}

/// What a conversation does, and those above it that a sub-agent is part of.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    /// All of it rests: this one gets the message, which is the agent's own or
    /// that of the agent that began it.
    Over(String),
    /// This one goes on.
    Runs(String),
    /// Nobody is to be written to: a person stopped it or archived it, or it is not
    /// known.
    Stopped,
}

/// `ask`: calls a function of another worker.
async fn turn_of<F: Future<Output = Result<Value, Error>>>(
    conversation: &str,
    ask: impl Fn(&'static str, Value) -> F,
) -> Result<Turn, Error> {
    let mut id = conversation.to_string();
    let mut to = None;
    for _ in 0..MAX_PARENTS {
        let whose = json!({ "session_id": id });
        if to.is_none() {
            let status = ask("harness::status", whose.clone()).await?;
            match status["status"].as_str() {
                Some("completed" | "failed") => {}
                Some("running" | "awaiting_functions") => return Ok(Turn::Runs(id)),
                _ => return Ok(Turn::Stopped),
            }
        }
        let session = ask("session::get", whose).await?;
        let metadata = &session["meta"]["metadata"];
        // Whoever archives a chat is done with it, and with all below it.
        if metadata["archived_at"].is_number() {
            return Ok(Turn::Stopped);
        }
        let above = |key: &str| metadata[key].as_str().filter(|id| !id.is_empty());
        // A sub-agent that is written to answers nobody.
        if let Some(parent) = above("parent_session_id") {
            id = parent.to_string();
            continue;
        }
        // A side chat is its own to write to, whatever its chat does.
        let to = to.get_or_insert(id);
        match above("side_chat_of") {
            Some(chat) => id = chat.to_string(),
            None => return Ok(Turn::Over(to.clone())),
        }
    }
    Ok(Turn::Stopped)
}

/// When the harness is asked again about those who have not heard yet.
struct Again {
    changed: watch::Receiver<()>,
    turns: watch::Receiver<()>,
    /// If nobody says until then that a turn is over.
    at: Instant,
}

impl Again {
    fn new(changed: &watch::Sender<()>, turns: &watch::Sender<()>) -> Self {
        Self {
            changed: changed.subscribe(),
            turns: turns.subscribe(),
            at: Instant::now() + AGAIN,
        }
    }

    /// False: something changed, of these or of others, and `at` stays.
    async fn is_due(&mut self) -> bool {
        tokio::select! {
            _ = self.changed.changed() => false,
            _ = self.turns.changed() => true,
            () = tokio::time::sleep_until(self.at) => true,
        }
    }
}

/// The conversations whose rest is listened for.
struct Rests<'a> {
    sessions: &'a Sessions,
    observers: Vec<(String, ObserverHandle)>,
}

impl Rests<'_> {
    /// True when it was not listened for until now: it may rest already.
    async fn listen(&mut self, conversation: &str) -> bool {
        if self.observers.iter().any(|(id, _)| id == conversation) {
            return false;
        }
        let rests = json!({
            "input.session_id": { "$eq": conversation },
            "input.status": { "$ne": "working" },
        });
        let source = Source::function("session::on-status-changed").filters(rests);
        let observer = self.sessions.iii.observe(source, TURN_OVER_FN);
        let _ = tokio::time::timeout(PATIENCE, observer.ready()).await;
        self.observers.push((conversation.to_string(), observer));
        true
    }

    async fn end(self) {
        for (_, observer) in self.observers {
            let _ = observer.dispose().await;
        }
    }
}

impl Sessions {
    pub fn register_turn_over(self: &Arc<Self>) {
        let sessions = self.clone();
        self.iii.register_function(
            TURN_OVER_FN,
            RegisterFunction::new(move |_: TurnOverInput| {
                sessions.holding.turns.send_replace(());
                Ok::<_, Error>(TurnOverOutput { ok: true })
            })
            .description(
                "Internal: a conversation rests that may hear of a page a person gave back.",
            )
            .metadata(json!({ "internal": true })),
        );
    }

    /// Tell those whom this hold kept from a page that it is free, each once its
    /// turn is over. This ends when nobody is left to tell (`Holds::owed`): after
    /// ten minutes, or with the tab, or as a person or another agent has the page.
    pub(super) fn write_to_the_stopped(self: &Arc<Self>, hold: u64) {
        let sessions = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(GRACE).await;
            let holding = &sessions.holding;
            let mut again = Again::new(&holding.changed, &holding.turns);
            let mut rests = Rests {
                sessions: &sessions,
                observers: Vec::new(),
            };
            let mut seen = Vec::new();
            while let Some(free) = sessions.read_holds(|holds| holds.owed(hold)) {
                // Another tab's change is no reason to ask the harness again.
                if free != seen {
                    again.turns.borrow_and_update();
                    for free in &free {
                        sessions.write_to(hold, free, &mut rests).await;
                    }
                    again.at = Instant::now() + AGAIN;
                    seen = free;
                    continue;
                }
                if again.is_due().await {
                    seen.clear();
                }
            }
            rests.end().await;
        });
    }

    async fn write_to(&self, hold: u64, free: &Free, rests: &mut Rests<'_>) {
        let (agent, tab) = (free.conversation.as_str(), free.tab.as_str());
        if self.unseen_tab(tab) {
            return;
        }
        let ask = |function, payload| async move {
            if self.unseen_tab(tab) {
                return Ok(Value::Null);
            }
            let answer = self.ask(function, payload, ASK_MS).await;
            if self.unseen_tab(tab) {
                return Ok(Value::Null);
            }
            answer
        };
        let mut turn = turn_of(agent, ask).await;
        while let Ok(Turn::Runs(id)) = &turn
            && !self.unseen_tab(tab)
            && rests.listen(id).await
            && !self.unseen_tab(tab)
        {
            turn = turn_of(agent, ask).await;
        }
        let told = match turn {
            Ok(Turn::Runs(_)) => return,
            Ok(Turn::Over(to)) => self.send(hold, free, &to).await,
            Ok(Turn::Stopped) => {
                self.read_holds(|holds| holds.tells(hold, free, agent));
                return;
            }
            Err(error) => {
                self.read_holds(|holds| holds.tells(hold, free, agent));
                Err(error)
            }
        };
        if let Err(error) = told {
            tracing::warn!(session_id = tab, conversation = agent, %error,
                "its conversation was not told that the page is free");
        }
    }

    async fn send(&self, hold: u64, free: &Free, to: &str) -> Result<(), Error> {
        // Once at most, so it counts as told before it is.
        if self.unseen_tab(&free.tab) || !self.read_holds(|holds| holds.tells(hold, free, to)) {
            return Ok(());
        }
        // Without a key: the harness takes a send that has one for the person's
        // own, which answers a question that it asks them. So a send that gets no
        // answer isn't tried again.
        let message = json!({
            "session_id": to,
            "message": words::free(free, to != free.conversation),
            "options": { "require_existing_session": true },
        });
        self.ask("harness::send", message, SEND_MS).await?;
        tracing::info!(session_id = %free.tab, conversation = to, "told that the page is free");
        Ok(())
    }

    fn ask(
        &self,
        function: &'static str,
        payload: Value,
        timeout_ms: u64,
    ) -> impl Future<Output = Result<Value, Error>> + use<> {
        let iii = self.iii.clone();
        async move {
            let call = CallRequest {
                timeout_ms: Some(timeout_ms),
                ..CallRequest::new(function, payload)
            };
            iii.call(call).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the harness and session-manager say of each conversation.
    async fn said(conversation: &str) -> Result<Turn, Error> {
        turn_of(conversation, |function, payload| async move {
            let id = payload["session_id"].as_str().unwrap_or_default();
            let (status, metadata) = match id {
                "chat" => ("completed", Value::Null),
                "ended_badly" => ("failed", json!({ "parent_session_id": "" })),
                "side" => ("completed", json!({ "side_chat_of": "chat" })),
                "agent" => ("completed", json!({ "parent_session_id": "chat" })),
                "asks" => ("awaiting_functions", Value::Null),
                "agent_of_asks" => ("completed", json!({ "parent_session_id": "asks" })),
                "agent_at_work" => ("running", json!({ "parent_session_id": "chat" })),
                "stopped" => ("cancelled", Value::Null),
                "agent_of_stopped" => ("completed", json!({ "parent_session_id": "stopped" })),
                "archived" => ("completed", json!({ "archived_at": 1_798_000_000_000_i64 })),
                "agent_of_archived" => ("completed", json!({ "parent_session_id": "archived" })),
                "side_of_archived" => ("completed", json!({ "side_chat_of": "archived" })),
                "side_of_asks" => ("completed", json!({ "side_chat_of": "asks" })),
                "agent_of_side" => ("completed", json!({ "parent_session_id": "side" })),
                "loop" => ("completed", json!({ "parent_session_id": "loop" })),
                "side_loop" => ("completed", json!({ "side_chat_of": "side_loop" })),
                "away" => return Err(Error::NotConnected),
                _ => return Ok(Value::Null),
            };
            Ok(match function {
                "harness::status" => json!({ "session_id": id, "status": status }),
                _ => json!({ "meta": { "title": id, "metadata": metadata } }),
            })
        })
        .await
    }

    #[tokio::test]
    async fn the_conversation_that_rests_with_all_above_it_is_written_to() {
        let over = |id: &str| Turn::Over(id.to_string());
        let runs = |id: &str| Turn::Runs(id.to_string());
        for (conversation, turn) in [
            ("chat", over("chat")),
            ("ended_badly", over("ended_badly")),
            ("side", over("side")),
            ("agent", over("chat")),
            ("asks", runs("asks")),
            ("agent_of_asks", runs("asks")),
            ("agent_at_work", runs("agent_at_work")),
            ("stopped", Turn::Stopped),
            ("agent_of_stopped", Turn::Stopped),
            ("archived", Turn::Stopped),
            ("agent_of_archived", Turn::Stopped),
            ("side_of_archived", Turn::Stopped),
            ("side_of_asks", over("side_of_asks")),
            ("agent_of_side", over("side")),
            ("unknown", Turn::Stopped),
            ("loop", Turn::Stopped),
            ("side_loop", Turn::Stopped),
        ] {
            assert_eq!(said(conversation).await.unwrap(), turn, "{conversation}");
        }
        assert!(said("away").await.is_err());
    }

    // Prevents: the harness has a new word for what a turn does, and an agent is
    // written to in the middle of one, or never hears.
    #[tokio::test]
    async fn every_word_that_the_harness_has_for_a_turn_is_known() {
        let words = |file: &str, of: &str| -> Vec<String> {
            let schema = std::fs::read_to_string(file).unwrap();
            let schema: Value = serde_json::from_str(&schema).unwrap();
            let words = &schema["response_schema"]["definitions"][of]["enum"];
            serde_json::from_value(words.clone()).unwrap()
        };
        let known = [
            ("running", Turn::Runs("s_1".into())),
            ("awaiting_functions", Turn::Runs("s_1".into())),
            ("completed", Turn::Over("s_1".into())),
            ("cancelled", Turn::Stopped),
            ("failed", Turn::Over("s_1".into())),
        ];
        let status = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/tests/golden/schemas/harness.status.json"
        );
        assert_eq!(
            words(status, "TurnStatus"),
            known.each_ref().map(|(word, _)| *word)
        );
        for (word, turn) in known {
            let ask = |function, _| async move {
                Ok(match function {
                    "harness::status" => json!({ "status": word }),
                    _ => json!({ "meta": { "metadata": {} } }),
                })
            };
            assert_eq!(turn_of("s_1", ask).await.unwrap(), turn, "{word}");
        }
        // `Rests` listens for all but the one of a turn that goes on.
        let changed = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../session-manager/tests/golden/schemas/session.on-status-changed.json"
        );
        assert_eq!(
            words(changed, "SessionStatus"),
            ["idle", "working", "done", "error"]
        );
    }

    // Prevents: a turn whose end was missed is never asked about again, as people
    // take other pages and give them back.
    #[tokio::test(start_paused = true)]
    async fn the_harness_is_asked_again_in_time_whatever_changes_meanwhile() {
        let (changed, turns) = (watch::Sender::new(()), watch::Sender::new(()));
        let mut again = Again::new(&changed, &turns);
        let began = Instant::now();
        let others = async {
            loop {
                tokio::time::sleep(AGAIN * 2 / 3).await;
                changed.send_replace(());
            }
        };
        let due = async { while !again.is_due().await {} };
        tokio::select! {
            () = due => {}
            () = others => {}
            () = tokio::time::sleep(AGAIN * 10) => panic!("never"),
        }
        assert_eq!(began.elapsed(), AGAIN);
        // At once when a turn is over.
        again.at = Instant::now() + AGAIN;
        turns.send_replace(());
        assert!(again.is_due().await && began.elapsed() == AGAIN);
    }
}
