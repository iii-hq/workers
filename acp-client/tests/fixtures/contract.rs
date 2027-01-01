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
    // Earlier chat text precedes the message. The file listing follows it.
    params["prompt"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter_map(|block| block["text"].as_str())
        .find(|text| !text.starts_with("Attached files:\n"))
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
    // A turn can keep the current effort without sending a set request.
    pub(super) fn contract_options(&self, method: &str, params: &Value, result: &Value) {
        let session = result["sessionId"]
            .as_str()
            .or_else(|| params["sessionId"].as_str());
        let Some(session) = session else { return };
        let effort = |option: &Value| {
            matches!(
                option["configId"]
                    .as_str()
                    .or_else(|| option["id"].as_str()),
                Some("thought_level" | "reasoning_effort")
            )
        };
        let current = result["configOptions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| effort(option))
            .and_then(|option| option["currentValue"].as_str());
        let selected = (method == "session/set_config_option" && effort(params))
            .then(|| params["value"].as_str())
            .flatten();
        if let Some(value) = current.or(selected) {
            self.contract_efforts
                .lock()
                .unwrap()
                .insert(session.into(), value.into());
        }
    }

    pub(super) fn contract_delivery(&self, params: &Value) {
        note("received", text(params));
        let session = params["sessionId"].as_str().expect("an ACP session id");
        note("native", session);
        let blocks = params["prompt"].as_array().expect("ACP prompt blocks");
        let words: Vec<_> = blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect();
        note("prompt", &words.join("\n"));
        for block in blocks {
            if block["type"] == "image"
                && block["mimeType"] == "image/png"
                && let Some(data) = block["data"].as_str()
            {
                note("image/png", data);
            }
        }
        if let Some(level) = self.contract_efforts.lock().unwrap().get(session) {
            note("effort", level);
        }
    }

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
