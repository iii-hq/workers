use crate::{Outcome::*, Step, Suite, Verdict, chat::Turn};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::fs;
use tokio::time::{Duration, timeout};

impl Suite<'_> {
    pub(super) fn nth_receipt(&self, t: &Turn, event: &str, count: usize) -> Result<String> {
        let rows: Vec<_> = self
            .receipt(t)?
            .into_iter()
            .filter(|r| r["event"] == event)
            .collect();
        ensure!(
            rows.len() == count && crate::evidence::for_turn(&rows[count - 1], &t.id),
            "expected {event} receipt {count} for this turn"
        );
        Ok(rows[count - 1]["text"]
            .as_str()
            .filter(|v| !v.is_empty())
            .context("missing receipt text")?
            .into())
    }

    pub(crate) async fn restart(&mut self, s: &Step) -> Verdict {
        if s.next.is_empty() || s.expect.is_empty() {
            return Ok((Open, "give a follow-up message and reply"));
        }
        let old = self.send(None, &s.say).await?;
        self.wait_receipt(&old, "ready").await?;
        let native = if s.resume {
            Some(self.nth_receipt(&old, "native", 1)?)
        } else {
            None
        };
        let before = self.rows(&old).await?;
        ensure!(
            self.status(&old).await?["status"] == "running",
            "the worker must still be running at interruption"
        );
        self.relaunch().await?;
        self.end(&old, "failed", 1).await?;
        let after = self.stable(&old, s, 1).await?;
        ensure!(before == after, "recovery wrote into the interrupted turn");
        let next = self.send(Some(&old.session), &s.next).await?;
        ensure!(
            next.id != old.id,
            "the next message reused the interrupted turn"
        );
        self.end(&next, "completed", 1).await?;
        let rows = self.stable(&next, s, 2).await?;
        ensure!(
            rows.starts_with(&after)
                && !rows[after.len()..]
                    .iter()
                    .any(|r| r["origin"]["turn_id"] == old.id),
            "a late write changed the interrupted turn"
        );
        self.reply_row(&rows, &next.id, &s.expect)?;
        let reports: Vec<_> = self
            .calls
            .reports(&old)
            .into_iter()
            .filter(|r| r["turn_id"] == old.id)
            .collect();
        ensure!(
            reports.len() == 1
                && reports[0]["status"] == "failed"
                && reports[0]["error_kind"] == "worker_restarted",
            "expected one interruption report from the restarted worker"
        );
        if let Some(native) = native {
            ensure!(
                self.nth_receipt(&next, "native", 2)? == native,
                "the worker lost the agent session on restart"
            )
        }
        Ok((
            Pass,
            "The worker reported the interruption once and continued the chat.",
        ))
    }

    async fn release(&self, t: &Turn) -> Result<Value> {
        timeout(
            Duration::from_secs(15),
            self.rpc(
                &format!("{}::harness::release", self.id),
                json!({"session_id":t.session}),
            ),
        )
        .await
        .context("the agent did not release the chat in time")?
    }

    pub(crate) async fn hand_over(&self, s: &Step) -> Verdict {
        if s.next.is_empty() {
            return Ok((Open, "give the next message after release"));
        }
        let t = self.send(None, &s.say).await?;
        self.wait_receipt(&t, "ready").await?;
        let native = self.nth_receipt(&t, "native", 1)?;
        ensure!(
            self.status(&t).await?["status"] == "running",
            "the busy check needs a running turn"
        );
        let busy = self.release(&t).await?;
        fs::write(self.stack.dir.path().join("finish-release"), b"")?;
        ensure!(
            busy["status"] == "busy" && busy["reason"] == "turn",
            "the worker released a running chat"
        );
        self.end(&t, "completed", 1).await?;
        self.wait_receipt(&t, "closed").await?;
        for _ in 0..2 {
            ensure!(
                self.release(&t).await?["status"] == "released",
                "releasing the idle chat twice must be safe"
            );
        }
        let next = self.send(Some(&t.session), &s.next).await?;
        self.end(&next, "completed", 1).await?;
        self.stable(&next, s, 2).await?;
        ensure!(
            self.nth_receipt(&next, "native", 2)? != native,
            "the worker reopened the released agent session"
        );
        Ok((
            Pass,
            "A busy chat stayed put. Releasing twice left a fresh agent session.",
        ))
    }

    pub(crate) async fn chat_key(&self, s: &Step) -> Verdict {
        let t = self.send(None, &s.say).await?;
        self.wait_receipt(&t, "ready").await?;
        let request = json!({"session_id":t.session,"turn_id":t.id,"digest":"b".repeat(64)});
        let other = self.rpc("harness::chat-key::register", request).await;
        let check = self
            .rpc("harness::chat-key::check", json!({"digest":"a".repeat(64)}))
            .await;
        fs::write(self.stack.dir.path().join("finish-key"), b"")?;
        self.end(&t, "completed", 1).await?;
        let owned = check.context("the turn connection did not register the chat key")?;
        ensure!(
            owned["session_id"] == t.session && owned["turn_id"] == t.id,
            "the wrong chat got the key"
        );
        let err = other
            .err()
            .context("another connection registered the chat key")?;
        ensure!(
            format!("{err:#}").contains("chat_key.not_owner"),
            "the other connection did not get an ownership refusal"
        );
        Ok((
            Pass,
            "Only the connection running this agent could register the chat key.",
        ))
    }
}
