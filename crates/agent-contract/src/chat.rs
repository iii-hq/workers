use crate::{Step, Suite, runtime::call};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

pub(super) struct Turn {
    pub session: String,
    pub id: String,
    pub merged: bool,
    pub queued: bool,
}

pub(super) fn text(row: &Value) -> String {
    row["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["text"].as_str())
        .collect()
}

pub(super) fn messages(rows: &[Value], role: &str) -> Vec<String> {
    rows.iter()
        .filter(|r| r["message"]["role"] == role)
        .map(text)
        .collect()
}

impl Step {
    pub async fn quiet(&self) {
        sleep(Duration::from_millis(self.quiet_ms.unwrap_or(600).max(100))).await;
    }
}

impl Suite<'_> {
    pub async fn rpc(&self, id: &str, data: Value) -> Result<Value> {
        call(&self.stack.client, id, data).await
    }

    pub async fn send(&self, session: Option<&str>, message: &str) -> Result<Turn> {
        let mut req = json!({"message":message,"harness":self.id});
        if let Some(session) = session {
            req["session_id"] = json!(session)
        }
        let turn = self.send_request(req).await?;
        ensure!(
            session.is_none_or(|s| s == turn.session),
            "the next message went to another chat"
        );
        Ok(turn)
    }

    pub async fn send_request(&self, req: Value) -> Result<Turn> {
        let sent = self.rpc("harness::send", req).await?;
        ensure!(
            sent["accepted"] == true,
            "the chat did not accept the message"
        );
        let turn = Turn {
            session: sent["session_id"]
                .as_str()
                .context("missing chat id")?
                .into(),
            id: sent["turn_id"].as_str().context("missing turn id")?.into(),
            merged: sent["merged"] == true,
            queued: sent["queued"] == true,
        };
        Ok(turn)
    }

    pub async fn rows(&self, t: &Turn) -> Result<Vec<Value>> {
        let data = self
            .rpc(
                "session::messages",
                json!({"session_id":t.session,"include_custom":true}),
            )
            .await?;
        ensure!(
            data["next_cursor"].is_null(),
            "too many rows for a small example"
        );
        data["messages"]
            .as_array()
            .cloned()
            .context("no transcript")
    }

    pub async fn status(&self, t: &Turn) -> Result<Value> {
        self.rpc(
            "harness::status",
            json!({"session_id":t.session,"verbose":true}),
        )
        .await
    }

    pub async fn end(&self, t: &Turn, expected: &str, count: usize) -> Result<Value> {
        let (event, _) = self.terminal(t, count).await?;
        if expected == "completed" && event["status"] == "failed" {
            anyhow::bail!(
                "the turn failed. Accept the start within 10 seconds and report completion"
            )
        }
        ensure!(
            event["status"] == expected,
            "expected {expected}, got {}",
            event["status"]
        );
        Ok(event)
    }

    pub(super) async fn terminal(&self, t: &Turn, count: usize) -> Result<(Value, Value)> {
        let event = timeout(Duration::from_secs(18), async {
            loop {
                let events = self.stack.ends(&t.session);
                if events.len() >= count
                    && let Some(last) = events.into_iter().find(|v| {
                        v["terminal"] == true
                            && (if count > 1 {
                                v["turn_id"] != t.id
                            } else {
                                v["turn_id"] == t.id
                            })
                    })
                {
                    return last;
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .context("no end arrived. Report the end of the turn")?;
        let status = self.status(t).await?;
        ensure!(
            status["status"] == event["status"] && status["turn_id"] == event["turn_id"],
            "the chat status disagrees with the end"
        );
        ensure!(
            !status["queued"].as_array().is_some_and(|q| !q.is_empty()),
            "a message is still in the queue"
        );
        Ok((event, status))
    }

    pub async fn stable(&self, t: &Turn, step: &Step, expected_ends: usize) -> Result<Vec<Value>> {
        let before = self.rows(t).await?;
        step.quiet().await;
        let after = self.rows(t).await?;
        ensure!(before == after, "the worker wrote after the end");
        ensure!(
            self.stack.ends(&t.session).len() == expected_ends,
            "the chat ended more than once"
        );
        Ok(after)
    }

    pub fn reply_row(&self, rows: &[Value], turn: &str, expect: &str) -> Result<()> {
        let mut answers = rows
            .iter()
            .filter(|r| r["message"]["role"] == "assistant" && r["origin"]["turn_id"] == turn);
        let row = answers.next().context("missing reply or wrong turn id")?;
        ensure!(
            answers.next().is_none(),
            "more than one reply for this turn"
        );
        self.finished_reply(row, expect)
    }

    pub(super) fn finished_reply(&self, row: &Value, expect: &str) -> Result<()> {
        ensure!(
            row["message"]["agent"] == self.id,
            "the reply needs the agent id"
        );
        ensure!(
            row["message"]["stop_reason"] == "end" && row["message"]["streaming"] != true,
            "the reply did not finish normally"
        );
        ensure!(text(row) == expect, "the reply differs from the script");
        Ok(())
    }

    pub async fn cancel(&self, t: &Turn) -> Result<()> {
        let start = tokio::time::Instant::now();
        let limit = Duration::from_secs(15);
        timeout(limit, async {
            let stop = self
                .rpc(
                    "harness::stop",
                    json!({"session_id":t.session,"turn_id":t.id}),
                )
                .await?;
            ensure!(
                stop["stopping"] == true,
                "Stop did not reach a running turn"
            );
            self.end(t, "cancelled", 1).await?;
            ensure!(
                start.elapsed() < limit,
                "the worker must report cancelled before the 15 second deadline"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("the worker must report cancelled before the 15 second deadline")??;
        Ok(())
    }
}
