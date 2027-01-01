use super::{
    Runs,
    agent::{append, call, note},
    message,
};
use anyhow::{Context, Result};
use iii_sdk::IIIClient;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tokio::time::{Duration, sleep};

// Pine runs these examples one chat at a time. Only this small record survives
// a process restart. It holds no transcript.
const FILE: &str = "pine-session.json";
fn read() -> Result<Value> {
    if !Path::new(FILE).exists() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&fs::read(FILE)?)?)
}

fn save(row: &Value) -> Result<()> {
    fs::write("pine-next.json", row.to_string())?;
    fs::rename("pine-next.json", FILE)?;
    Ok(())
}

pub(super) async fn recover(client: &IIIClient, fault: &str) -> Result<()> {
    let mut row = read()?;
    if row["interrupted"].is_string() {
        // Let the connection come up before the one recovery report.
        tokio::time::timeout(Duration::from_secs(5), async {
            while call(client, "engine::workers::list", json!({}))
                .await
                .is_err()
            {
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .context("Pine did not reconnect")?;
        let report = json!({"session_id":row["session"],"turn_id":row["interrupted"],
            "kind":"completed","status":"failed","error_kind":"worker_restarted","reason":"Pine restarted while answering."});
        for _ in 0..if fault == "repeat-report" { 2 } else { 1 } {
            call(client, "harness::turn::report", report.clone()).await?;
        }
        row["interrupted"] = Value::Null;
        save(&row)?;
    }
    Ok(())
}

pub(super) fn release(req: &Value, fault: &str) -> Value {
    let Ok(row) = read() else {
        return json!({"status":"failed"});
    };
    if row["session"] == req["session_id"] {
        if row["busy"] == true {
            return json!({"status":"busy","reason":"turn"});
        }
        if fault != "keep-session" && save(&Value::Null).is_err() {
            return json!({"status":"failed"});
        }
    }
    json!({"status":"released"})
}

async fn wait(file: &str) {
    while !Path::new(file).exists() {
        sleep(Duration::from_millis(20)).await
    }
}

async fn moved(client: &IIIClient, r: &Value, row: &mut Value, fault: &str) -> Result<()> {
    let say = message(r);
    if row["cut"].is_null() && row["sent"] != true {
        row["cut"] = r["user_entry_id"].clone();
        save(row)?;
    }
    let mut prompt = String::new();
    if !say.starts_with('/') && row["sent"] != true && fault != "skip-history" {
        let result = call(
            client,
            "harness::handoff::render",
            json!({"session_id":r["session_id"],"before_entry_id":row["cut"]}),
        )
        .await?;
        if let Some(text) = result["text"].as_str() {
            prompt.push_str(text);
            prompt.push('\n');
        }
    }
    prompt.push_str(say);
    note(r, "prompt", &prompt)?;
    if !say.starts_with('/') && fault != "repeat-history" {
        row["sent"] = json!(true);
        save(row)?;
    }
    Ok(())
}

pub(super) async fn run(client: &IIIClient, r: &Value, runs: &Runs, fault: &str) -> Result<bool> {
    let say = message(r);
    if !matches!(
        say,
        "Interrupt"
            | "Pick up"
            | "Stay busy"
            | "Return"
            | "Register key"
            | "Continue here"
            | "One more"
            | "/review"
    ) {
        return Ok(false);
    }
    let id = r["turn_id"].as_str().context("missing turn")?;
    let mut row = read()?;
    if row["session"] != r["session_id"] {
        row = json!({"session":r["session_id"],"native":format!("pine-{id}")});
        save(&row)?;
    }
    note(
        r,
        "native",
        row["native"].as_str().context("missing session")?,
    )?;
    match say {
        "Interrupt" => {
            row["interrupted"] = json!(id);
            save(&row)?;
            note(r, "ready", "")?;
            std::future::pending::<()>().await;
        }
        "Stay busy" => {
            row["busy"] = json!(true);
            save(&row)?;
            note(r, "ready", "")?;
            wait("finish-release").await;
        }
        "Register key" => {
            if fault != "no-key" {
                call(
                    client,
                    "harness::chat-key::register",
                    json!({"session_id":r["session_id"],"turn_id":id,"digest":"a".repeat(64)}),
                )
                .await?;
            }
            note(r, "ready", "")?;
            wait("finish-key").await;
        }
        "Continue here" | "One more" | "/review" => moved(client, r, &mut row, fault).await?,
        _ => {}
    }
    append(client, r, "done", "answer").await?;
    call(
        client,
        "harness::turn::report",
        json!({"session_id":r["session_id"],"turn_id":id,"kind":"completed","status":"completed"}),
    )
    .await?;
    runs.lock().unwrap().remove(id);
    if say == "Stay busy" {
        row["busy"] = json!(false);
        save(&row)?;
    }
    note(r, "closed", "")?;
    Ok(true)
}
