use crate::{
    Outcome::*,
    Step, Suite, Verdict,
    chat::{Turn, messages},
    evidence::for_turn,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::fs;
use tokio::time::{Duration, sleep, timeout};

mod features;
mod joined;
mod lifecycle;
mod takeover;

impl Suite<'_> {
    // Only the stand-in knows whether it actually received a message.
    fn receipt(&self, t: &Turn) -> Result<Vec<Value>> {
        let path = self.stack.dir.path().join("receipts.jsonl");
        if !path.exists() {
            return Ok(vec![]);
        }
        let mut rows = vec![];
        for line in fs::read_to_string(path)?
            .split_inclusive('\n')
            .filter(|s| s.ends_with('\n'))
        {
            let row: Value = serde_json::from_str(line)?;
            if row["session"] == t.session {
                rows.push(row)
            }
        }
        Ok(rows)
    }

    async fn wait_receipt(&self, t: &Turn, key: &str) -> Result<()> {
        timeout(Duration::from_secs(5), async {
            loop {
                if self
                    .receipt(t)?
                    .iter()
                    .any(|v| v["event"] == key && for_turn(v, &t.id))
                {
                    return Ok(());
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .with_context(|| format!("stand-in did not record {key}"))?
    }

    pub async fn reply(&self, s: &Step, late: bool) -> Verdict {
        if s.expect.is_empty() {
            return Ok((Open, "add the expected reply"));
        }
        let t = self.send(None, &s.say).await?;
        self.end(&t, "completed", 1).await?;
        let rows = if late {
            let before = self.rows(&t).await?;
            fs::write(self.stack.dir.path().join("emit-late"), b"")?;
            self.wait_receipt(&t, "late").await?;
            s.quiet().await;
            // It may follow as a message of its own. What was there stays as
            // it was, and no turn begins.
            ensure!(
                self.rows(&t).await?.starts_with(&before),
                "late output changed the finished chat"
            );
            ensure!(
                self.stack.ends(&t.session).len() == 1
                    && self.status(&t).await?["status"] != "running",
                "late output started a turn"
            );
            before
        } else {
            self.stable(&t, s, 1).await?
        };
        ensure!(
            messages(&rows, "user") == [s.say.as_str()],
            "expected one copy of the user message"
        );
        ensure!(
            messages(&rows, "assistant").len() == 1,
            "expected one reply and no writes after the end"
        );
        self.reply_row(&rows, &t.id, &s.expect)?;
        Ok((
            Pass,
            if late {
                "Late output left the reply alone."
            } else {
                "One message, one reply, one end."
            },
        ))
    }

    pub async fn failed_start(&self, s: &Step) -> Verdict {
        let t = self.send(None, &s.say).await?;
        let end = self.end(&t, "failed", 1).await?;
        let rows = self.stable(&t, s, 1).await?;
        self.calls.failed_start(&t, &end, &rows)?;
        Ok((Pass, "The chat showed the failed start."))
    }

    pub async fn stop(&self, s: &Step, reply: Option<&Step>, early: bool) -> Verdict {
        let t = self.send(None, &s.say).await?;
        if early {
            self.wait_receipt(&t, "starting").await?
        }
        self.cancel(&t).await?;
        self.stable(&t, s, 1).await?;
        if early {
            self.wait_receipt(&t, "closed").await?;
            let rows = self.receipt(&t)?;
            self.calls.cancelled(&t, &s.say)?;
            ensure!(
                !rows.iter().any(|v| v["event"] == "received"),
                "the agent got a message after Stop"
            );
            return Ok((
                Pass,
                "Stopped before startup with one report and no delivery.",
            ));
        }
        let Some(next) = reply.filter(|r| !r.say.is_empty() && !r.expect.is_empty()) else {
            return Ok((Open, "script a reply to try after Stop"));
        };
        let again = self.send(Some(&t.session), &next.say).await?;
        ensure!(again.id != t.id, "Stop left the old turn running");
        self.end(&again, "completed", 1).await?;
        self.reply_row(&self.stable(&again, s, 2).await?, &again.id, &next.expect)?;
        Ok((
            Pass,
            "The worker stopped in time and the next message worked.",
        ))
    }

    pub async fn pair(&self, name: &str, s: &Step) -> Verdict {
        if s.next.is_empty() || s.expect.is_empty() {
            return Ok((Open, "add the next message and the expected reply"));
        }
        let race = name == "race";
        let t = self.send(None, &s.say).await?;
        if name == "steer" && s.ready {
            self.wait_receipt(&t, "ready").await?;
        }
        if race {
            self.wait_receipt(&t, "finishing").await?
        }
        ensure!(
            self.status(&t).await?["status"] == "running",
            "the first turn must still be working"
        );
        let send = self.send(Some(&t.session), &s.next);
        let next = if race {
            let release = async { fs::write(self.stack.dir.path().join("finish"), b"") };
            let (result, release) = tokio::join!(biased; send, release);
            release?;
            result?
        } else {
            send.await?
        };
        ensure!(
            !(next.queued && next.merged),
            "the message both joined and queued"
        );
        if !race {
            if name == "steer" && self.features.steer {
                ensure!(
                    next.merged,
                    "the agent offered steering but the message did not join"
                )
            } else {
                ensure!(next.queued, "the second message did not wait")
            }
        }
        if next.merged {
            ensure!(next.id == t.id, "the message joined a different turn")
        }
        let count = if next.merged { 1 } else { 2 };
        let last = self.end(&t, "completed", count).await?;
        let rows = self.stable(&t, s, count).await?;
        ensure!(
            messages(&rows, "user") == [s.say.as_str(), s.next.as_str()],
            "a message went missing, repeated or arrived out of order"
        );
        if race && next.merged {
            if s.then.is_empty() {
                return Ok((Open, "add the expected second reply in then"));
            }
            for (row, expect) in joined::replies(&rows, &t.id)?.zip(s) {
                self.finished_reply(row, expect)?;
            }
        } else {
            let replies = messages(&rows, "assistant").len();
            ensure!(replies == count, "expected {count} replies, got {replies}");
            self.reply_row(&rows, &t.id, &s.expect)?;
        }
        if !next.merged {
            let last_id = last["turn_id"].as_str().context("missing second turn id")?;
            let order: Vec<_> = rows
                .iter()
                .filter_map(|r| r["message"]["role"].as_str())
                .filter(|r| matches!(*r, "user" | "assistant"))
                .collect();
            ensure!(
                order == ["user", "assistant", "user", "assistant"],
                "the second message did not wait for the first reply"
            );
            ensure!(
                last_id != t.id
                    && self
                        .stack
                        .ends(&t.session)
                        .iter()
                        .any(|e| e["turn_id"] == t.id && e["status"] == "completed"),
                "the first turn did not finish once before the next"
            );
            if s.then.is_empty() {
                return Ok((Open, "add the expected second reply in then"));
            }
            self.reply_row(&rows, last_id, &s.then)?;
        }
        if s.receipts {
            self.wait_receipt(&t, "closed").await?;
            ensure!(
                s.say != s.next,
                "use two distinct messages to check delivery"
            );
            let last_id = last["turn_id"].as_str().context("missing last turn id")?;
            self.calls
                .pair(&t, &s.say, &s.next, last_id, &self.receipt(&t)?)?;
        } else if next.merged {
            return Ok((
                Open,
                "the message joined but the agent must confirm one delivery",
            ));
        }
        if name == "steer" && !self.features.steer {
            return Ok((Miss, "New messages wait in the queue."));
        }
        Ok((
            Pass,
            if next.merged {
                "The message joined once."
            } else {
                "The next message ran once in a new turn."
            },
        ))
    }
}
