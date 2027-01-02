//! The model's HTTP server, the only part that is made up: it does on demand
//! what a real model won't.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// The router's built-in order asks this one first.
pub const FIRST: &str = "gpt-6-luna";
/// The provider's default model, so the next one.
pub const SECOND: &str = "gpt-6.1-terra";

/// A word of every text, to find it where it must not be.
pub const MARKER: &str = "heronwater";

// A text that says one of these gets that answer.
pub const FIRST_AT_ITS_LIMIT: &str = "the first model is at its limit";
pub const ALL_AT_THEIR_LIMIT: &str = "every model is at its limit";
pub const FIRST_CUT_OFF: &str = "the first model is cut off";
pub const REFUSED: &str = "no model wants this";
pub const SHOWS_THE_GOAL: &str = "cargo test: 41 passed, 0 failed";
/// The first model gets this text and never answers.
pub const FIRST_STALLS: &str = "the first model stalls";

pub struct Model {
    /// The provider's `api_url`.
    pub url: String,
    asked: Arc<Mutex<Vec<Value>>>,
    /// How many completions were hung up on before they had an answer.
    hung_up: Arc<AtomicUsize>,
}

impl Model {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = listener.local_addr().expect("its address");
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let seen = asked.clone();
        let hung_up: Arc<AtomicUsize> = Arc::default();
        let gone = hung_up.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, gone) = (seen.clone(), gone.clone());
                std::thread::spawn(move || serve(stream, &seen, &gone));
            }
        });
        Self {
            url: format!("http://{address}/v1/chat/completions"),
            asked,
            hung_up,
        }
    }

    /// The requests since the last time.
    pub fn asked(&self) -> Vec<Value> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    pub fn hung_up(&self) -> usize {
        self.hung_up.load(Ordering::SeqCst)
    }
}

fn serve(
    mut stream: TcpStream,
    asked: &Mutex<Vec<Value>>,
    hung_up: &AtomicUsize,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first_line = String::new();
    reader.read_line(&mut first_line)?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let (status, content_type, answer) = if first_line.starts_with("GET /v1/models ") {
        let models = [FIRST, SECOND].map(|id| json!({ "id": id, "object": "model" }));
        let list = json!({ "object": "list", "data": models });
        ("200 OK", "application/json", list.to_string())
    } else {
        let request: Value = serde_json::from_slice(&body).unwrap_or_default();
        let answer = complete(&request);
        let stalls = request["model"] == FIRST && request.to_string().contains(FIRST_STALLS);
        asked.lock().unwrap().push(request);
        if stalls {
            // Nothing more comes on this connection but its end.
            while matches!(reader.read(&mut [0]), Ok(1..)) {}
            hung_up.fetch_add(1, Ordering::SeqCst);
            return Ok(());
        }
        answer
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
        answer.len()
    )
}

fn complete(request: &Value) -> (&'static str, &'static str, String) {
    let model = request["model"].as_str().unwrap_or_default();
    let messages = request["messages"].to_string();
    let says = |words: &str| messages.contains(words);
    if says(ALL_AT_THEIR_LIMIT) || (model == FIRST && says(FIRST_AT_ITS_LIMIT)) {
        let error = json!({ "error": {
            "type": "usage_limit_reached",
            "message": "made-up limit",
            "resets_in_seconds": 3600,
        } });
        return (
            "429 Too Many Requests",
            "application/json",
            error.to_string(),
        );
    }
    let (text, finish_reason) = if says(REFUSED) {
        // A model can repeat the text in an answer nobody can use.
        (format!("I can't help with {MARKER}."), "stop")
    } else if model == FIRST && says(FIRST_CUT_OFF) {
        (r#"{"title": "Cut"#.to_string(), "length")
    } else if says("You check whether an agent") {
        let met = says(SHOWS_THE_GOAL);
        let verdict = json!({ "reason": format!("Judged by {model}"), "met": met, "asks": false });
        (verdict.to_string(), "stop")
    } else if says("<draft>") {
        (format!("<draft>Drafted by {model}</draft>"), "stop")
    } else {
        let title = json!({ "title": format!("Named by {model}") });
        (title.to_string(), "stop")
    };
    let chunks = [
        json!({ "choices": [{ "index": 0, "delta": { "content": text }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": finish_reason }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 20, "completion_tokens": 9 } }),
    ];
    let mut stream: String = chunks.map(|chunk| format!("data: {chunk}\n\n")).concat();
    stream.push_str("data: [DONE]\n\n");
    ("200 OK", "text/event-stream", stream)
}
