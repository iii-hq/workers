//! Optional steps selected by the text delivered to a contract fixture.

use super::{Agent, append};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("the runner gives each run a home"))
}

pub(super) fn text(params: &Value) -> &str {
    params["prompt"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find_map(|block| block["text"].as_str())
        .unwrap_or_default()
}

pub(super) fn note(event: &str, text: &str) {
    let session = std::env::var("III_SESSION_ID").expect("a prompt belongs to a chat");
    append(
        home().join("receipts.jsonl").to_str().unwrap(),
        &json!({"session":session,"event":event,"text":text}),
    );
}

pub(super) fn wait(file: &str) {
    let path = home().join(file);
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the runner did not create {file}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Agent {
    pub(super) fn contract_questions(&self, session: &Value, step: &Value) {
        if let Some(open) = step.get("open") {
            drop(self.send_question(session, open));
        }
        let Some(questions) = step["questions"].as_array() else {
            return;
        };
        // Send both before reading either answer. Reply in request order.
        let pending: Vec<_> = questions
            .iter()
            .map(|q| self.send_question(session, q))
            .collect();
        let mut words = Vec::new();
        for answer in pending {
            let response = answer.recv().expect("the card was answered");
            let result = &response["result"];
            let word = match result["action"].as_str() {
                Some("accept") => result["content"]["colour"].as_str().unwrap_or("missing"),
                Some("decline") => "dismissed",
                _ => "cancelled",
            };
            words.push(word.to_owned());
        }
        let text = words.join(" ");
        self.send_update(
            session,
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
        );
    }
}
