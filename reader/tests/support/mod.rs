//! Stand-ins for the workers the reader calls.
// Each test file uses its part of them.
#![allow(dead_code)]
pub mod live;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;
use iii_helpers::observability::get_baggage_entry;
use iii_sdk::Error;
use reader::calls::Caller;
use reader::config::{Live, Settings};
use reader::read::{FETCH, PDF};
use reader::worker::Reader;
use serde_json::{Value, json};

/// The entry by which web knows the reader's own requests (`web/src/page_reader.rs`, `BAGGAGE_KEY`).
pub const BAGGAGE_KEY: &str = "iii.web.page_reader";

pub const PAGE: &str = "https://example.org/page";

type Answer = Result<Value, Error>;
type Act = Box<dyn Fn(&Value) -> Answer + Send + Sync>;

pub struct Call {
    pub function: &'static str,
    pub payload: Value,
    pub baggage: Option<String>,
}

/// A function nobody added is one the engine doesn't find.
#[derive(Default)]
pub struct Workers {
    acts: HashMap<&'static str, (Duration, Act)>,
    calls: Mutex<Vec<Call>>,
}

impl Workers {
    pub fn with(
        self,
        function: &'static str,
        act: impl Fn(&Value) -> Answer + Send + Sync + 'static,
    ) -> Self {
        self.slow(function, 0, act)
    }

    /// Answers after `seconds`.
    pub fn slow(
        mut self,
        function: &'static str,
        seconds: u64,
        act: impl Fn(&Value) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let time = Duration::from_secs(seconds);
        self.acts.insert(function, (time, Box::new(act)));
        self
    }

    pub fn count(&self, function: &str) -> usize {
        self.seen(|call| (call.function == function).then_some(()))
            .len()
    }

    pub fn payloads(&self, function: &str) -> Vec<Value> {
        self.seen(|call| (call.function == function).then(|| call.payload.clone()))
    }

    pub fn seen<T>(&self, of: impl Fn(&Call) -> Option<T>) -> Vec<T> {
        self.calls.lock().unwrap().iter().filter_map(of).collect()
    }

    /// The reader over these workers.
    pub fn reader(self, settings: Value) -> (Arc<Reader>, Arc<Self>) {
        let live = Arc::new(Live::default());
        live.set(Settings::parse(&settings).unwrap());
        let workers = Arc::new(self);
        (Reader::new(workers.clone(), live), workers)
    }
}

impl Caller for Workers {
    fn call<'a>(
        &'a self,
        function: &'static str,
        payload: Value,
        _timeout_ms: u64,
    ) -> BoxFuture<'a, Answer> {
        Box::pin(async move {
            // Read here, where the SDK reads it for the wire.
            let baggage = get_baggage_entry(BAGGAGE_KEY);
            self.calls.lock().unwrap().push(Call {
                function,
                payload: payload.clone(),
                baggage,
            });
            let Some((time, act)) = self.acts.get(function) else {
                return Err(remote("function_not_found"));
            };
            tokio::time::sleep(*time).await;
            act(&payload)
        })
    }
}

/// An error of another worker, with a message that must not get any further.
pub fn remote(code: &str) -> Error {
    Error::Remote {
        code: code.to_owned(),
        message: format!("SECRET message about {PAGE}"),
        stacktrace: None,
    }
}

/// A site behind web, answering as `web::fetch` does with `response_format: base64`.
pub fn site(content_type: &str, file: &[u8]) -> impl Fn(&Value) -> Answer + Send + Sync + use<> {
    let (content_type, file) = (content_type.to_owned(), file.to_vec());
    move |asked| {
        assert_eq!(asked["response_format"], "base64");
        let most = usize::try_from(asked["max_bytes"].as_u64().unwrap()).unwrap();
        let sent = &file[..file.len().min(most)];
        Ok(json!({
            "ok": true, "status": 200, "status_text": "OK",
            "headers": { "content-type": content_type },
            "body": BASE64.encode(sent), "response_format": "base64",
            "bytes_truncated": sent.len() < file.len(),
        }))
    }
}

/// The site answers this status.
pub fn status(status: u16) -> impl Fn(&Value) -> Answer + Send + Sync + use<> {
    move |asked| {
        let mut answer = site("text/html", b"<p>no</p>")(asked)?;
        answer["status"] = json!(status);
        Ok(answer)
    }
}

/// What `pdf` and `document` answer for a file with this text.
pub fn converts_to(markdown: &str) -> impl Fn(&Value) -> Answer + Send + Sync + use<> {
    let markdown = markdown.to_owned();
    move |asked| {
        assert_eq!(asked["max_chars"], 0, "the whole text");
        assert!(asked["bytes_base64"].is_string() && asked.get("path").is_none());
        Ok(json!({ "body": { "text": markdown, "truncated": false }, "elapsed_ms": 3 }))
    }
}

/// A link to a PDF with this text.
pub fn pdf(markdown: &str) -> Workers {
    Workers::default()
        .with(FETCH, site("application/pdf", b"%PDF-1.7"))
        .with(PDF, converts_to(markdown))
}

/// What web asks, with `more` on top.
pub fn asked(more: Value) -> Value {
    let mut request = json!({
        "url": PAGE, "format": "markdown", "method": "GET", "timeout_ms": 20_000, "max_bytes": 4096,
    });
    request
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    request
}

/// The reader's answer as it goes over the wire.
pub async fn ask(reader: &Reader, more: Value) -> Value {
    serde_json::to_value(reader.web_fetch(asked(more)).await).unwrap()
}
