//! A loopback engine: it keeps the configuration and answers what a test
//! says.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

/// What the engine answers, and what it was asked.
pub struct Bus {
    pub configuration: Mutex<Value>,
    /// Answers by function; a function that is not here does not exist.
    answers: Mutex<HashMap<String, Value>>,
    asked: Mutex<Vec<(String, Value)>>,
}

impl Bus {
    pub fn answer(&self, function_id: &str, answer: Value) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(function_id.to_string(), answer);
    }

    pub fn asked(&self, function_id: &str) -> Vec<Value> {
        let asked = self.asked.lock().unwrap();
        let of = asked.iter().filter(|(id, _)| id == function_id);
        of.map(|(_, payload)| payload.clone()).collect()
    }

    fn reply(&self, function_id: &str, data: &Value) -> Result<Value, Value> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((function_id.to_string(), data.clone()));
        let mut configuration = self.configuration.lock().unwrap();
        match function_id {
            "configuration::get" => Ok(json!({ "value": *configuration })),
            "configuration::set" => {
                *configuration = data["value"].clone();
                Ok(json!({ "ok": true }))
            }
            _ => {
                let answers = self.answers.lock().unwrap();
                let answer = answers.get(function_id).cloned();
                answer.ok_or_else(|| json!({ "code": "function_not_found", "message": "nobody" }))
            }
        }
    }

    /// Starts it, and answers its address.
    pub async fn start(configuration: Value) -> (Arc<Self>, String) {
        let bus = Arc::new(Self {
            configuration: Mutex::new(configuration),
            answers: Mutex::default(),
            asked: Mutex::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(bus.clone().serve(listener));
        (bus, url)
    }

    async fn serve(self: Arc<Self>, listener: TcpListener) {
        while let Ok((tcp, _)) = listener.accept().await {
            let bus = self.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                let hello = json!({ "type": "workerregistered", "worker_id": "voice-test" });
                let _ = ws.send(WsMessage::Text(hello.to_string().into())).await;
                while let Some(Ok(message)) = ws.next().await {
                    let WsMessage::Text(text) = message else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                    if frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                        continue;
                    }
                    let function_id = frame["function_id"].as_str().unwrap_or_default();
                    let mut answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": function_id,
                    });
                    match bus.reply(function_id, &frame["data"]) {
                        Ok(result) => answer["result"] = result,
                        Err(error) => answer["error"] = error,
                    }
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
            });
        }
    }
}
