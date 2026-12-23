//! What the tests share: a worker on a folder of its own, with the workers it
//! talks to made up, and the golden files.
#![allow(dead_code)]

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_canvas::agent::{Account, Agents, Conversation, Harness};
use iii_canvas::config::Config;
use iii_canvas::error::{Refusal, Res, codes, refuse};
use iii_canvas::folder::model::Agent;
use iii_canvas::functions::{Book, answer, every};
use iii_canvas::page::fetch::Fetch;
use iii_canvas::pictures::{Browser, Render, Rendered};
use iii_canvas::worker::{Keeper, Others, Worker};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The workers around this one, as a test wants them.
#[derive(Default)]
pub struct Around {
    /// Every page the browser was asked to draw.
    pub drawn: Mutex<Vec<Render>>,
    /// Why it draws none.
    pub no_browser: Mutex<Option<Refusal>>,
    pub fetched: Mutex<Vec<String>>,
    /// Conversations that hear, by canvas.
    pub heard: Mutex<Vec<(String, String)>>,
    pub left: Mutex<Vec<String>>,
    pub saved: Mutex<Vec<Config>>,
}

pub struct Fake(pub Arc<Around>);

#[async_trait::async_trait]
impl Browser for Fake {
    async fn render(&self, page: Render) -> Res<Rendered> {
        if let Some(refusal) = self.0.no_browser.lock().unwrap().clone() {
            return Err(refusal);
        }
        let scale = page.scale.unwrap_or(1.0);
        let side = |points: f64| (points * scale).round() as u32;
        let clip = page.clip;
        let width = side(clip.map_or(f64::from(page.width), |clip| clip.w));
        let height = side(clip.map_or(f64::from(page.height), |clip| clip.h));
        self.0.drawn.lock().unwrap().push(page);
        Ok(Rendered {
            data: STANDARD.encode(png(width, height)),
            width,
            height,
            ..Rendered::default()
        })
    }
}

#[async_trait::async_trait]
impl Fetch for Fake {
    async fn get(&self, address: &str, _: usize) -> Res<Vec<u8>> {
        self.0.fetched.lock().unwrap().push(address.to_string());
        Ok(match address.contains("/css") {
            true => b"@font-face { font-family: Inter; src: url(https://fonts.gstatic.com/s/inter/a.woff2) format('woff2'); }".to_vec(),
            false => b"wOF2".to_vec(),
        })
    }
}

#[async_trait::async_trait]
impl Agents for Fake {
    async fn listen(&self, canvas_id: &str, session_id: &str) -> Res<Agent> {
        if session_id == "s-closed" {
            return Err(refuse(codes::NOT_FOUND, "this conversation isn't open"));
        }
        let heard = (canvas_id.to_string(), session_id.to_string());
        self.0.heard.lock().unwrap().push(heard);
        Ok(Agent {
            session_id: session_id.to_string(),
            harness: Some("claude-code".to_string()),
            title: Some("The checkout".to_string()),
            observer_id: Some(format!("o-{session_id}")),
        })
    }
    async fn leave(&self, agent: &Agent) {
        self.0.left.lock().unwrap().push(agent.session_id.clone());
    }
    async fn harnesses(&self) -> Res<Vec<Harness>> {
        Ok(vec![Harness {
            id: "claude-code".to_string(),
            name: "Claude Code".to_string(),
            trouble: None,
            accounts: vec![Account {
                id: "a-1".to_string(),
                name: "Studio".to_string(),
                default: true,
            }],
        }])
    }
    async fn conversations(&self) -> Res<Vec<Conversation>> {
        let talk = |id: &str, title: &str| Conversation {
            session_id: id.to_string(),
            title: title.to_string(),
            harness: "claude-code".to_string(),
            ..Conversation::default()
        };
        Ok(vec![talk("s-1", "The checkout"), talk("s-2", "Café menu")])
    }
}

#[async_trait::async_trait]
impl Keeper for Fake {
    async fn save(&self, settings: &Config) -> Res<()> {
        self.0.saved.lock().unwrap().push(settings.clone());
        Ok(())
    }
}

type Served = Pin<Box<dyn Future<Output = Res<Value>> + Send>>;
type Handler = Box<dyn Fn(Value) -> Served + Send + Sync>;

struct Table {
    worker: Arc<Worker>,
    handlers: HashMap<&'static str, Handler>,
}

impl Book for Table {
    fn function<Req, Resp, Fut>(
        &mut self,
        id: &'static str,
        _: &'static str,
        _: &'static str,
        serve: fn(Arc<Worker>, Req) -> Fut,
    ) where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static,
    {
        let worker = self.worker.clone();
        let handler = move |payload| -> Served { Box::pin(answer(worker.clone(), serve, payload)) };
        self.handlers.insert(id, Box::new(handler));
    }
}

/// A canvas worker as its callers see it, without an engine.
pub struct Desk {
    pub folder: tempfile::TempDir,
    pub around: Arc<Around>,
    pub worker: Arc<Worker>,
    table: Table,
}

pub fn desk() -> Desk {
    desk_with(|_| {})
}

pub fn desk_with(set: impl FnOnce(&mut Config)) -> Desk {
    let folder = tempfile::tempdir().unwrap();
    let mut settings = Config {
        data_dir: folder.path().join("canvas").display().to_string(),
        ..Config::default()
    };
    set(&mut settings);
    let around = Arc::new(Around::default());
    let others = Others {
        fetch: Arc::new(Fake(around.clone())),
        browser: Arc::new(Fake(around.clone())),
        agents: Arc::new(Fake(around.clone())),
        keeper: Arc::new(Fake(around.clone())),
    };
    let worker = Worker::new(settings, others).unwrap();
    let mut table = Table {
        worker: worker.clone(),
        handlers: HashMap::new(),
    };
    every(&mut table);
    Desk {
        folder,
        around,
        worker,
        table,
    }
}

impl Desk {
    pub async fn try_call(&self, function: &str, payload: Value) -> Res<Value> {
        let handler = self.table.handlers.get(function);
        handler.unwrap_or_else(|| panic!("no {function}"))(payload).await
    }

    pub async fn call(&self, function: &str, payload: Value) -> Value {
        let answer = self.try_call(function, payload.clone()).await;
        answer.unwrap_or_else(|refusal| panic!("{function} {payload}: {refusal}"))
    }

    pub async fn refused(&self, function: &str, payload: Value) -> Refusal {
        match self.try_call(function, payload.clone()).await {
            Ok(answer) => panic!("{function} {payload} answered {answer}"),
            Err(refusal) => refusal,
        }
    }

    /// A canvas drawn by the conversation `s-1`, and its id.
    pub async fn canvas(&self) -> String {
        let made = self
            .call(
                "canvas::create",
                json!({ "title": "Checkout", "session_id": "s-1" }),
            )
            .await;
        made["canvas_id"].as_str().unwrap().to_string()
    }

    pub async fn draw(&self, canvas: &str, board: &str, html: &str) -> Value {
        let payload =
            json!({ "canvas_id": canvas, "board": board, "html": html, "session_id": "s-1" });
        self.call("canvas::board::write", payload).await
    }

    pub async fn get(&self, canvas: &str) -> Value {
        self.call("canvas::get", json!({ "canvas_id": canvas }))
            .await
    }

    /// Everything a `file` of an answer names, put together from its parts.
    pub async fn fetch(&self, file: &Value) -> Res<(Vec<u8>, String)> {
        assert_eq!(file["fn"], "canvas::file");
        let mut bytes = Vec::new();
        loop {
            let mut payload = file["payload"].clone();
            payload["offset"] = json!(bytes.len());
            payload["length"] = json!(50_000);
            let part = self.try_call("canvas::file", payload).await?;
            bytes.extend(STANDARD.decode(part["data"].as_str().unwrap()).unwrap());
            if bytes.len() as u64 >= part["size"].as_u64().unwrap() {
                return Ok((bytes, part["mime"].as_str().unwrap().to_string()));
            }
        }
    }
}

/// A PNG as far as anybody here looks at one.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

pub fn golden_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Compares `actual` with `tests/golden/<rel>`; `UPDATE_GOLDENS=1` rewrites it.
pub fn check_golden(rel: &str, actual: &str) -> Result<(), String> {
    let path = golden_root().join(rel);
    if std::env::var("UPDATE_GOLDENS").is_ok_and(|v| v == "1") {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        return std::fs::write(&path, actual).map_err(|e| e.to_string());
    }
    let expected = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "golden {} unreadable ({e}). Run `UPDATE_GOLDENS=1 cargo test` and review the diff.",
            path.display()
        )
    })?;
    if expected == actual {
        return Ok(());
    }
    let line = expected
        .lines()
        .zip(actual.lines())
        .position(|(e, a)| e != a)
        .unwrap_or(0)
        + 1;
    Err(format!(
        "golden mismatch: {rel} (first divergence at line {line}). Run `UPDATE_GOLDENS=1 cargo test`, review and commit."
    ))
}
