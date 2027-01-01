use super::{Input, Runs, message};
use anyhow::{Context, Result};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::mpsc::UnboundedReceiver,
    time::{Duration, sleep},
};

pub(super) async fn call(client: &IIIClient, id: &str, data: Value) -> Result<Value> {
    Ok(client
        .call(CallRequest {
            function_id: id.into(),
            payload: data,
            action: None,
            timeout_ms: Some(10_000),
        })
        .await?)
}

pub(super) fn note(req: &Value, event: &str, text: &str) -> Result<()> {
    let row = json!({"session":req["session_id"],"turn":req["turn_id"],"event":event,"text":text,"status":text});
    OpenOptions::new()
        .create(true)
        .append(true)
        .open("receipts.jsonl")?
        .write_all(format!("{row}\n").as_bytes())?;
    Ok(())
}

pub(super) async fn append(
    client: &IIIClient,
    req: &Value,
    text: &str,
    suffix: &str,
) -> Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    call(client,"session::append",json!({
        "session_id":req["session_id"],"entry_id":format!("e_{}_{suffix}",req["turn_id"].as_str().unwrap()),
        "origin":{"turn_id":req["turn_id"]},
        "message":{"role":"assistant","agent":"pine","provider":"pine","model":"pine","stop_reason":"end",
            "timestamp":now,"content":[{"type":"text","text":text}]}
    })).await?;
    Ok(())
}

async fn card(client: &IIIClient, req: &Value, id: &str) -> Result<()> {
    let mut request = json!({"questions":[{"header":"Pick","question":"Which one?","options":[{"label":"Blue"},{"label":"Red"}]}]});
    if message(req) == "Permission" {
        request["permission"] = json!({"title":"Continue?"});
        request["questions"][0]["options"] = json!([{"label":"Yes"},{"label":"No"}]);
    }
    call(
        client,
        "harness::ask::open",
        json!({"session_id":req["session_id"],"turn_id":req["turn_id"],
        "question_id":id,"request":request}),
    )
    .await?;
    Ok(())
}

pub(super) async fn run(
    client: &IIIClient,
    req: &Value,
    mut rx: UnboundedReceiver<Input>,
    runs: &Runs,
    fault: &str,
) -> Result<()> {
    let say = message(req);
    let id = req["turn_id"].as_str().context("turn id")?;
    if super::lifecycle::run(client, req, runs, fault).await? {
        return Ok(());
    }
    if super::features::run(client, req, runs, fault).await? {
        return Ok(());
    }
    if say == "Cold start" {
        note(req, "starting", "")?
    } else {
        note(req, "received", say)?
    }
    let mut pending = Vec::new();
    if matches!(say, "Ask" | "Twice" | "Close" | "Permission") {
        for key in ["a", "b"]
            .into_iter()
            .take(if say == "Twice" { 2 } else { 1 })
        {
            card(client, req, key).await?;
            pending.push(key);
        }
    }
    let mut cancelled = false;
    let reply = match say {
        "Wait" => {
            sleep(Duration::from_millis(1000)).await;
            "ready".into()
        }
        "Finish" => {
            note(req, "finishing", "")?;
            while !Path::new("finish").exists() {
                sleep(Duration::from_millis(5)).await
            }
            "ready".into()
        }
        "Close" => {
            sleep(Duration::from_millis(900)).await;
            "closed".into()
        }
        "Listen" | "Cold start" | "Take your time" | "Ask" | "Twice" | "Permission" => {
            let mut answers = vec![];
            loop {
                let event = rx.recv().await.context("turn ended")?;
                let data = &event.data;
                match event.action.as_str() {
                    "cancel" => {
                        let _ = event.taken.send(());
                        cancelled = true;
                        break String::new();
                    }
                    "steer" => {
                        note(req, "received", message(data))?;
                        let _ = event.taken.send(());
                        break message(data).to_owned();
                    }
                    "answer" => {
                        if !pending.iter().any(|key| data["question_id"] == *key) {
                            continue;
                        }
                        pending.retain(|key| data["question_id"] != *key);
                        answers.push(if data["dismissed"] == true {
                            "dismissed".to_string()
                        } else {
                            data["answers"][0]["choice"]
                                .as_str()
                                .context("choice")?
                                .to_string()
                        });
                        let _ = event.taken.send(());
                        if pending.is_empty() {
                            break answers.join(" ");
                        }
                    }
                    _ => {}
                }
            }
        }
        "More" => "More".into(),
        _ => "hello".into(),
    };
    for key in pending {
        call(
            client,
            "harness::ask::withdraw",
            json!({"session_id":req["session_id"],"question_id":key}),
        )
        .await?;
    }
    if !cancelled {
        output(client, req, runs, &reply, "answer", fault).await?
    }
    runs.lock().unwrap().remove(id);
    if fault == "no-report" {
        return Ok(());
    }
    let status = if cancelled { "cancelled" } else { "completed" };
    note(req, "report", status)?;
    call(
        client,
        "harness::turn::report",
        json!({"session_id":req["session_id"],"turn_id":id,"kind":"completed","status":status}),
    )
    .await?;
    if fault == "writes-after-end" || say == "Late output" {
        if say == "Late output" {
            while !Path::new("emit-late").exists() {
                sleep(Duration::from_millis(10)).await
            }
        } else {
            sleep(Duration::from_millis(250)).await;
        }
        output(client, req, runs, "late", "late", fault).await?;
        note(req, "late", "late")?;
    }
    note(req, "closed", "")?;
    Ok(())
}

async fn output(
    client: &IIIClient,
    req: &Value,
    runs: &Runs,
    text: &str,
    suffix: &str,
    fault: &str,
) -> Result<()> {
    let live = runs
        .lock()
        .unwrap()
        .contains_key(req["turn_id"].as_str().context("turn id")?);
    if live || fault == "writes-after-end" {
        append(client, req, text, suffix).await?
    }
    Ok(())
}
