use crate::{
    Outcome::*,
    Step, Suite, Verdict,
    chat::{Turn, text},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

mod picture;

const LEVELS: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];

fn plan_row<'a>(rows: &'a [Value], turn: &str) -> Option<&'a Value> {
    let call = rows
        .iter()
        .filter(|r| r["origin"]["turn_id"] == turn)
        .filter_map(|r| r["message"]["content"].as_array())
        .flatten()
        .find(|b| b["type"] == "function_call" && b["function_id"] == "agent::plan")?;
    rows.iter().find(|r| {
        r["message"]["role"] == "function_result"
            && r["message"]["function_id"] == "agent::plan"
            && r["message"]["function_call_id"] == call["id"]
            && r["origin"]["turn_id"] == turn
    })
}

impl Suite<'_> {
    pub(crate) fn events(&self, t: &Turn, name: &str) -> Result<Vec<Value>> {
        Ok(self
            .receipt(t)?
            .into_iter()
            .filter(|v| v["event"] == name && (v["turn"].is_null() || v["turn"] == t.id))
            .collect())
    }

    pub(crate) async fn plan(&self, s: &Step) -> Verdict {
        if s.expect.is_empty() {
            return Ok((Open, "name the step to follow"));
        }
        let t = self.send(None, &s.say).await?;
        let active = format!("[>] {}", s.expect);
        let first = timeout(Duration::from_secs(10), async {
            loop {
                let rows = self.rows(&t).await?;
                if let Some(r) = plan_row(&rows, &t.id)
                    && text(r).lines().any(|l| l == active)
                {
                    ensure!(
                        text(r).lines().any(|l| l.starts_with("[ ] ")),
                        "the next plan step is missing"
                    );
                    return Ok::<_, anyhow::Error>(r["entry_id"].clone());
                }
                ensure!(
                    self.stack.ends(&t.session).is_empty(),
                    "the plan never showed the running step"
                );
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .context("no plan appeared")??;
        std::fs::write(self.stack.dir.path().join("plan-seen"), b"")?;
        self.end(&t, "completed", 1).await?;
        let rows = self.rows(&t).await?;
        let last = plan_row(&rows, &t.id).context("the plan disappeared")?;
        let done = format!("[x] {}", s.expect);
        ensure!(
            last["entry_id"] == first && text(last).lines().any(|l| l == done),
            "the plan step did not finish on the same card"
        );
        Ok((
            Pass,
            "The chat showed the plan and updated its running step.",
        ))
    }

    pub(crate) async fn usage(&self, s: &Step) -> Verdict {
        let (Some(readings), Some(reset)) = (s.readings, s.resets_at_ms) else {
            return Ok((Open, "give two readings and the reset time"));
        };
        if s.next.is_empty() || s.then.is_empty() {
            return Ok((
                Open,
                "add a second reading and a message that hits the limit",
            ));
        }
        let mut chat = None;
        for (i, ([used, size], say)) in readings.into_iter().zip([&s.say, &s.next]).enumerate() {
            let t = self.send(chat.as_deref(), say).await?;
            self.end(&t, "completed", 1).await?;
            let meter = &self.status(&t).await?["context"];
            ensure!(
                meter["turn_id"] == t.id && meter["total"] == used && meter["usable"] == size,
                "the chat showed the wrong token count or window"
            );
            s.quiet().await;
            let progress = self.calls.readings(&t);
            ensure!(
                progress.len() == 1 && progress[0]["used"] == used && progress[0]["size"] == size,
                "expected one reading for this turn"
            );
            ensure!(
                self.calls
                    .reports(&t)
                    .iter()
                    .any(|r| r["turn_id"] == t.id && r["context"] == progress[0]),
                "the final report lost the last context reading"
            );
            ensure!(
                self.stack.ends(&t.session).len() == i + 1,
                "the meter ended a turn twice"
            );
            chat = Some(t.session);
        }
        let t = self.send(chat.as_deref(), &s.then).await?;
        self.end(&t, "failed", 1).await?;
        let failure = &self.status(&t).await?["failure"];
        ensure!(
            failure["code"] == "llm.usage_limit" && failure["details"]["usage_limit"] == true,
            "the chat did not report a usage limit"
        );
        ensure!(
            failure["details"]["resets_at_ms"] == reset,
            "the usage limit lost its reset time"
        );
        Ok((
            Pass,
            "Each turn had one reading and the limit showed its reset time.",
        ))
    }

    async fn failure_text(&self, t: &Turn, expected: &str) -> Result<()> {
        self.end(t, "failed", 1).await?;
        let status = self.status(t).await?;
        let rows = self.rows(t).await?;
        let shown = rows
            .iter()
            .filter(|r| r["message"]["role"] == "assistant")
            .map(text)
            .chain(
                ["stop_reason", "result_error"]
                    .into_iter()
                    .filter_map(|k| status[k].as_str().map(str::to_owned)),
            );
        let mut words = shown.map(|v| v.to_lowercase());
        ensure!(
            words.any(|line| line.contains(&expected.to_lowercase())),
            "the failure did not explain {expected}"
        );
        Ok(())
    }

    pub(crate) async fn effort(&self, s: &Step) -> Verdict {
        let list = self
            .rpc("harness::harnesses::models", json!({"harness":self.id}))
            .await?;
        let mut count = 0;
        let mut negative = false;
        for m in list["models"].as_array().context("no model list")? {
            let mut levels = Vec::new();
            for row in m["reasoning_efforts"].as_array().into_iter().flatten() {
                let level = row["effort"].as_str().context("missing effort name")?;
                ensure!(LEVELS.contains(&level), "unknown advertised effort {level}");
                levels.push(level);
            }
            if m["supports_thinking_off"] == true && !levels.contains(&"off") {
                levels.push("off")
            }
            if levels.is_empty() {
                continue;
            }
            let request = |level: &str| json!({"harness":self.id,"message":s.say,"provider":m["provider"],"model":m["id"],"options":{"thinking_level":level}});
            for level in &levels {
                let t = self.send_request(request(level)).await?;
                self.end(&t, "completed", 1).await?;
                if s.receipts {
                    let hits = self.events(&t, "effort")?;
                    ensure!(
                        hits.len() == 1 && hits[0]["text"] == *level,
                        "the stand-in got the wrong effort for {} at {level}",
                        m["id"]
                    );
                }
                count += 1;
            }
            if !negative && let Some(other) = LEVELS.into_iter().find(|v| !levels.contains(v)) {
                let t = self.send_request(request(other)).await?;
                self.failure_text(
                    &t,
                    if s.expect.is_empty() {
                        other
                    } else {
                        &s.expect
                    },
                )
                .await?;
                negative = true;
            }
        }
        ensure!(count > 0, "effort was offered without any levels");
        if !negative {
            return Ok((
                Open,
                "all supported levels were advertised, so none could be refused",
            ));
        }
        if !s.receipts {
            return Ok((Open, "the stand-in must confirm which effort it used"));
        }
        Ok((
            Pass,
            "Every offered effort arrived and the missing choice was explained.",
        ))
    }
}
