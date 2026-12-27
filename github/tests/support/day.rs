//! The real `github` binary over `demo-gh.py`, called as anybody on the bus
//! calls it.

#![allow(dead_code)]

use serde_json::{Value, json};

#[path = "loopback.rs"]
mod loopback;
use loopback::{Engine, Worker, worker};

/// A worker over a day of acme, whose state lies in a file.
pub struct Day {
    engine: std::sync::Arc<Engine>,
    folder: tempfile::TempDir,
    _worker: Worker,
}

impl Day {
    /// The state is there once something was read.
    pub async fn new() -> Self {
        let engine = Engine::start().await;
        let folder = tempfile::tempdir().unwrap();
        let worker = worker(&engine, folder.path(), json!({}), &[]);
        let day = Self {
            engine,
            folder,
            _worker: worker,
        };
        day.item(482).await;
        day
    }

    pub async fn call(&self, function: &str, data: Value) -> Value {
        self.engine.call(function, data).await
    }

    /// The code and the words of the error it ends with. A function that says
    /// the code in its words too has them without it here.
    pub async fn refused(&self, function: &str, data: Value) -> (String, String) {
        let (code, words) = self.error(function, data).await;
        let plain = words.strip_prefix(&format!("{code}: "));
        let plain = plain.unwrap_or(&words).to_string();
        (code, plain)
    }

    /// The same as it comes over the bus.
    pub async fn error(&self, function: &str, data: Value) -> (String, String) {
        let error = match self.engine.ask(function, data).await {
            Ok(answer) => panic!("{function} did it: {answer}"),
            Err(error) => error,
        };
        let words = |key: &str| error[key].as_str().unwrap_or_default().to_string();
        (words("code"), words("message"))
    }

    pub async fn item(&self, number: u64) -> Value {
        self.call("github::item", on(number, json!({}))).await
    }

    pub fn state(&self) -> Value {
        let text = std::fs::read_to_string(self.folder.path().join("day.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Something changes on GitHub by itself.
    pub fn change_state(&self, with: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        with(&mut state);
        std::fs::write(self.folder.path().join("day.json"), state.to_string()).unwrap();
    }

    /// The same, in one item.
    pub fn change(&self, number: u64, more: Value) {
        self.change_state(|state| {
            let items = state["items"].as_array_mut().unwrap();
            let item = items.iter_mut().find(|i| i["number"] == number).unwrap();
            let more = more.as_object().unwrap().clone();
            item.as_object_mut().unwrap().extend(more);
        });
    }

    /// The gh runs with this word in them.
    pub fn runs(&self, word: &str) -> usize {
        let state = self.state();
        let all = state["calls"].as_array().unwrap();
        let has = |run: &&Value| run.as_array().unwrap().iter().any(|a| a == word);
        all.iter().filter(has).count()
    }
}

/// A call about acme/shop.
pub fn on(number: u64, more: Value) -> Value {
    let mut call = json!({ "repo": "acme/shop", "number": number });
    let more = more.as_object().unwrap().clone();
    call.as_object_mut().unwrap().extend(more);
    call
}
