use crate::{
    Outcome::*,
    Step, Suite, Verdict,
    chat::{Turn, text},
};
use anyhow::{Context, Result, ensure};
use iii_sdk::{RegisterFunction, errors::Error};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

// The runner plays the first worker on its own connection.
const SOURCE: &str = "agent-contract";
const QUESTION: &str = "earlier-question-31";
const REPLY: &str = "earlier-reply-76";

impl Suite<'_> {
    async fn source(&self) -> Result<()> {
        for (action, reply) in [
            // Nobody is asked before a tool of the first agent runs.
            ("release", json!({"status":"released","asks":false})),
            ("turn", json!({"accepted":true})),
            (
                "describe",
                json!({"id":SOURCE,"name":"Spruce","state":"ready","follows_chat_mode":true,"capabilities":{"switch_from":true}}),
            ),
        ] {
            self.stack.client.register_function(
                format!("{SOURCE}::harness::{action}"),
                RegisterFunction::new(move |_: Value| Ok::<_, Error>(reply.clone()))
                    .metadata(json!({"internal":true})),
            );
        }
        timeout(Duration::from_secs(8), async {
            loop {
                let list = self.rpc("harness::harnesses::list", json!({})).await?;
                if list["harnesses"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|r| r["id"] == SOURCE))
                {
                    return Ok(());
                }
                sleep(Duration::from_millis(60)).await;
            }
        })
        .await
        .context("the first agent never appeared")?
    }

    async fn move_chat(&self) -> Result<Turn> {
        let old = self
            .send_request(json!({"harness":SOURCE,"message":QUESTION}))
            .await?;
        self.rpc("session::append",json!({"session_id":old.session,"entry_id":format!("e_{}_reply",old.id),
            "origin":{"turn_id":old.id},"message":{"role":"assistant","agent":SOURCE,"model":SOURCE,"provider":SOURCE,
            "stop_reason":"end","timestamp":1,"content":[{"type":"text","text":REPLY}]}})).await?;
        self.rpc("harness::turn::report",json!({"session_id":old.session,"turn_id":old.id,"kind":"completed","status":"completed"})).await?;
        self.end(&old, "completed", 1).await?;
        // On Full no agent asks less than the one before it, so the move
        // needs no confirmation. Only a person could give that.
        self.rpc(
            "approval::set-mode",
            json!({"session_id":old.session,"mode":"full"}),
        )
        .await?;
        let moved = self
            .rpc(
                "harness::switch",
                json!({"session_id":old.session,"harness":self.id}),
            )
            .await?;
        ensure!(
            moved["from"] == SOURCE && moved["to"] == self.id && moved["session_id"] == old.session,
            "the chat did not move"
        );
        Ok(old)
    }

    async fn stale_report(&self, old: &Turn, current: &Turn, s: &Step, count: usize) -> Result<()> {
        let before = self.status(current).await?;
        let rows = self.rows(current).await?;
        let result = self
            .rpc(
                "harness::turn::report",
                json!({"session_id":old.session,"turn_id":old.id,
            "kind":"completed","status":"failed","reason":"late"}),
            )
            .await?;
        ensure!(
            result["ok"] == false && result["stale"] == true,
            "a previous agent could still end the turn"
        );
        s.quiet().await;
        ensure!(
            self.status(current).await? == before
                && self.rows(current).await? == rows
                && self.stack.ends(&old.session).len() == count,
            "a late report changed the moved chat"
        );
        Ok(())
    }

    async fn receive_history(&mut self, s: &Step, slash: bool) -> Result<()> {
        let old = self.move_chat().await?;
        let mut count = 1;
        if slash {
            let command = self.send(Some(&old.session), &s.then).await?;
            self.end(&command, "completed", 1).await?;
            let prompt = self.nth_receipt(&command, "prompt", 1)?;
            ensure!(
                prompt.contains(&s.then) && !prompt.contains(QUESTION) && !prompt.contains(REPLY),
                "the slash command consumed the earlier chat"
            );
            count += 1;
            s.quiet().await;
            ensure!(
                self.calls.renders(&old.session).is_empty(),
                "history should wait until after the command"
            );
            self.relaunch().await?;
        }
        let first = self.send(Some(&old.session), &s.say).await?;
        self.end(&first, "completed", 1).await?;
        count += 1;
        let rows = self.rows(&first).await?;
        let opening = if slash { &s.then } else { &s.say };
        let cut = rows
            .iter()
            .find(|r| r["message"]["role"] == "user" && text(r) == *opening)
            .context("missing first user message after the move")?;
        s.quiet().await;
        let renders = self.calls.renders(&old.session);
        ensure!(
            renders.len() == 1,
            "the new agent did not receive the earlier chat through one render"
        );
        ensure!(
            renders[0]["input"]["before_entry_id"] == cut["entry_id"],
            "the earlier chat ended at the wrong entry"
        );
        let earlier = renders[0]["output"]["text"]
            .as_str()
            .context("the earlier chat could not be read")?;
        ensure!(
            earlier.contains(QUESTION) && earlier.contains(REPLY),
            "the first exchange is missing from the earlier chat"
        );
        let prompt = self.nth_receipt(&first, "prompt", count - 1)?;
        earlier_once(&prompt, &s.say)?;
        self.stale_report(&old, &first, s, count).await?;
        let again = self.send(Some(&old.session), &s.next).await?;
        self.end(&again, "completed", 1).await?;
        let second = self.nth_receipt(&again, "prompt", count)?;
        ensure!(
            second.contains(&s.next)
                && !second.contains(QUESTION)
                && !second.contains(REPLY)
                && self.calls.renders(&old.session).len() == 1,
            "the next turn received the earlier chat again"
        );
        let rows = self.stable(&again, s, count + 1).await?;
        ensure!(
            rows.iter().filter(|r| text(r).contains(QUESTION)).count() == 1,
            "the earlier chat was copied into the transcript"
        );
        Ok(())
    }

    pub(crate) async fn take_over(&mut self, s: &Step) -> Verdict {
        if s.next.is_empty() || !s.then.starts_with('/') {
            return Ok((Open, "give a follow-up and a slash command in then"));
        }
        self.calls.watch_history(&self.stack.client).await?;
        self.source().await?;
        self.receive_history(s, false).await?;
        self.receive_history(s, true).await?;
        Ok((
            Pass,
            "Earlier text arrived once before the message, even after a command and restart.",
        ))
    }
}

// A terminal may change line ends and drop characters on the way, so only the
// two marked messages count, not every byte around them.
fn earlier_once(prompt: &str, say: &str) -> Result<()> {
    let once = |words: &str| {
        let mut at = prompt.match_indices(words).map(|(at, _)| at);
        at.next().filter(|_| at.next().is_none())
    };
    ensure!(
        prompt.contains(QUESTION) && prompt.contains(REPLY),
        "the new agent did not receive the earlier chat"
    );
    let order = (once(QUESTION), once(REPLY), once(say));
    ensure!(
        matches!(order, (Some(question), Some(reply), Some(new)) if question < reply && reply < new),
        "the earlier chat must arrive once before the new message"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_earlier_chat_comes_once_and_first_whatever_the_line_ends() {
        let earlier = format!("{QUESTION}\r\n{REPLY}");
        assert!(earlier_once(&format!("{earlier}\r\nGo on"), "Go on").is_ok());
        for wrong in [
            "Go on".to_owned(),
            format!("Go on\n{earlier}"),
            format!("{earlier}\n{earlier}\nGo on"),
            format!("{REPLY}\n{QUESTION}\nGo on"),
            earlier,
        ] {
            assert!(earlier_once(&wrong, "Go on").is_err(), "{wrong}");
        }
    }
}
