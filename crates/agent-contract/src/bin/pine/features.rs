use super::{
    Runs,
    agent::{append, call, note},
    message,
};
use anyhow::{Context, Result};
use iii_sdk::IIIClient;
use serde_json::{Value, json};
use tokio::time::{Duration, sleep};

pub(super) fn models() -> Value {
    json!({"providers":[{"id":"pine","default_model":"oak"}],"models":[
        {"provider":"pine","id":"oak","supports_vision":true,"supports_thinking":true,
        "supports_thinking_off":true,"reasoning_efforts":[{"effort":"low"},{"effort":"high"}]}
    ]})
}

async fn plan(client: &IIIClient, r: &Value, fault: &str) -> Result<()> {
    let id = r["turn_id"].as_str().context("missing turn")?;
    let name = format!("plan_{id}");
    let entry = format!("e_{id}_steps");
    let send = |entry: &str, msg: Value| json!({"entry_id":entry,"session_id":r["session_id"],"origin":{"turn_id":id},"message":msg});
    call(client,"session::append",send(&format!("e_{id}_plan"),json!({
        "role":"assistant","timestamp":1,"agent":"pine","provider":"pine","model":"oak","stop_reason":"function_call",
        "content":[{"type":"function_call","id":name,"function_id":"agent::plan","arguments":{"kind":"plan","title":"Plan"}}]
    }))).await?;
    call(client,"session::append",send(&entry,json!({
        "role":"function_result","timestamp":2,"function_id":"agent::plan","function_call_id":name,"is_error":false,
        "content":[{"type":"text","text":"Plan: 0 of 2 done\n[>] Read\n[ ] Test"}]
    }))).await?;
    while !std::path::Path::new("plan-seen").exists() {
        sleep(Duration::from_millis(20)).await;
    }
    if fault != "frozen-plan" {
        call(
            client,
            "session::update-message",
            json!({"session_id":r["session_id"],"origin":{"turn_id":id},"entry_id":entry,
            "content":[{"type":"text","text":"Plan: 1 of 2 done\n[x] Read\n[>] Test"}]}),
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn run(client: &IIIClient, r: &Value, runs: &Runs, fault: &str) -> Result<bool> {
    let mut report = json!({"session_id":r["session_id"],"turn_id":r["turn_id"],"kind":"completed","status":"completed"});
    let mut error = None;
    match message(r) {
        "Make a plan" => plan(client, r, fault).await?,
        "Measure" | "Measure again" => {
            let used = if message(r) == "Measure" { 10 } else { 20 };
            report["context"] = json!({"used":used,"size":100});
            for _ in 0..if fault == "double-meter" { 2 } else { 1 } {
                let progress = json!({"session_id":r["session_id"],"turn_id":r["turn_id"],"kind":"progress","context":report["context"]});
                call(client, "harness::turn::report", progress).await?;
            }
        }
        "Quota" => {
            report["failure"] =
                json!({"code":"llm.usage_limit","retryable":false,"details":{"usage_limit":true}});
            if fault != "lost-reset" {
                report["failure"]["details"]["resets_at_ms"] = json!(4102444800000_u64)
            }
            error = Some("Usage limit reached");
        }
        "Think" => {
            let level = r["thinking_level"].as_str().context("no effort")?;
            if matches!(level, "off" | "low" | "high") {
                note(
                    r,
                    "effort",
                    if fault == "wrong-effort" {
                        "medium"
                    } else {
                        level
                    },
                )?;
            } else {
                error = Some("This effort is unavailable")
            }
        }
        "Look" => {
            let block = &r["message"]["content"][1];
            if block["type"] == "file" {
                let file = call(
                    client,
                    "session::get-attachment",
                    json!({"session_id":r["session_id"],"attachment_id":block["attachment_id"]}),
                )
                .await?;
                if file.is_null() {
                    error = Some("Could not read missing.txt")
                }
            } else if fault != "lost-picture" {
                note(
                    r,
                    block["mime"].as_str().context("missing format")?,
                    block["data"].as_str().context("missing bytes")?,
                )?;
            }
        }
        _ => return Ok(false),
    }
    if let Some(reason) = error {
        report["status"] = json!("failed");
        report["reason"] = json!(reason);
    }
    append(client, r, error.unwrap_or("done"), "answer").await?;
    runs.lock()
        .unwrap()
        .remove(r["turn_id"].as_str().context("missing turn")?);
    call(client, "harness::turn::report", report).await?;
    Ok(true)
}
