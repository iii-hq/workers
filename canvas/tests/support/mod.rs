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
use iii_canvas::agent::{Account, Agents, Conversation, Harness, New, Seen};
use iii_canvas::config::Config;
use iii_canvas::error::{Refusal, Res, codes, refuse};
use iii_canvas::folder::model::Agent;
use iii_canvas::folder::watched::Talk;
use iii_canvas::functions::{Book, answer, every};
use iii_canvas::page::fetch::Fetch;
use iii_canvas::pictures::{Browser, Render, Rendered, UNMEASURED};
use iii_canvas::ready::{Ready, State};
use iii_canvas::worker::{Keeper, Others, Worker};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

/// The workers around this one, as a test wants them.
#[derive(Default)]
pub struct Around {
    /// Every page the browser was asked to draw.
    pub drawn: Mutex<Vec<Render>>,
    /// It draws one for each permit, when there is one of these.
    pub permits: Mutex<Option<Arc<Semaphore>>>,
    /// Why it draws none.
    pub no_browser: Mutex<Option<Refusal>>,
    /// What its pages have wrong with them, as the script says it.
    pub found: Mutex<Vec<Value>>,
    /// What it would only remark on.
    pub remarks: Mutex<Vec<String>>,
    /// Pages that contain this can't be measured.
    pub unmeasured: Mutex<Option<&'static str>>,
    /// The folder of the conversation `s-held`.
    pub folder: Mutex<Option<PathBuf>>,
    pub fetched: Mutex<Vec<String>>,
    /// What the browser says of itself, asked again and again. The last one stays.
    pub coming: Mutex<Vec<Ready>>,
    pub installs: Mutex<usize>,
    /// Conversations that hear, by canvas.
    pub heard: Mutex<Vec<(String, String)>>,
    pub left: Mutex<Vec<String>>,
    /// What each conversation does. One that isn't here is gone.
    pub talks: Mutex<HashMap<String, Talk>>,
    /// Nobody can tell what any does.
    pub deaf: Mutex<bool>,
    /// What was said to whom, with its key; and what was only noted.
    pub said: Mutex<Vec<(String, String, String)>>,
    pub noted: Mutex<Vec<(String, String)>>,
    pub begun: Mutex<Vec<(New, String)>>,
    /// What each beginning was known by.
    pub keys: Mutex<Vec<String>>,
    /// What happened to conversations, in order.
    pub order: Mutex<Vec<String>>,
    pub saved: Mutex<Vec<Value>>,
}

impl Around {
    fn does(&self, what: String) {
        self.order.lock().unwrap().push(what);
    }

    /// A conversation does this from now on.
    pub fn talk(&self, session_id: &str, talk: Talk) {
        self.talks
            .lock()
            .unwrap()
            .insert(session_id.to_string(), talk);
    }
}

pub struct Fake(pub Arc<Around>);

#[async_trait::async_trait]
impl Browser for Fake {
    async fn render(&self, page: Render) -> Res<Rendered> {
        if let Some(refusal) = self.0.no_browser.lock().unwrap().clone() {
            return Err(refusal);
        }
        let permits = self.0.permits.lock().unwrap().clone();
        if let Some(permits) = permits {
            permits.acquire().await.unwrap().forget();
        }
        let odd = *self.0.unmeasured.lock().unwrap();
        if page.measure.is_some() && odd.is_some_and(|odd| page.html.contains(odd)) {
            return Err(refuse(UNMEASURED, "x is not a function"));
        }
        let measured = page.measure.as_deref().map(|script| {
            // `(script)(what it is asked, its tools)`.
            let ask = &script[script.rfind(")({\"").unwrap() + 2..];
            let ask = serde_json::Deserializer::from_str(ask).into_iter().next();
            let ask: Value = ask.unwrap().unwrap();
            let points = ask["points"].as_array().unwrap().iter();
            let under = points.map(|point| {
                json!({ "selector": format!("#at-{}-{}", point[0], point[1]), "text": "Pay", "html": "<b>Pay</b>" })
            });
            let under: Vec<Value> = under.collect();
            // A page that draws itself later than its picture is taken.
            let blank = page.html.contains("setTimeout") && page.wait_ms.is_none();
            let found = match blank {
                true => vec![json!({ "what": "trouble", "detail": "the page shows nothing" })],
                false => self.0.found.lock().unwrap().clone(),
            };
            let remarks = self.0.remarks.lock().unwrap().clone();
            json!({ "found": found, "unsure": [], "remarks": remarks, "more": 0, "under": under })
        });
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
            measured,
            errors: Vec::new(),
        })
    }

    async fn readiness(&self) -> Ready {
        let mut coming = self.0.coming.lock().unwrap();
        if coming.len() > 1 {
            return coming.remove(0);
        }
        let last = coming.first().cloned();
        last.unwrap_or(Ready {
            state: State::Ready,
            ..Ready::default()
        })
    }

    async fn install(&self) -> Res<()> {
        *self.0.installs.lock().unwrap() += 1;
        Ok(())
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
        if session_id == "s-gone" {
            let gone = "there is no such conversation, or not any more: canvas::agents lists the open ones";
            return Err(refuse(codes::NOT_FOUND, gone));
        }
        if session_id == "s-closed" {
            return Err(refuse(codes::NOT_FOUND, "this conversation isn't open"));
        }
        let heard = (canvas_id.to_string(), session_id.to_string());
        self.0.heard.lock().unwrap().push(heard);
        self.0.does(format!("listen {session_id}"));
        Ok(Agent {
            session_id: session_id.to_string(),
            harness: Some("claude-code".to_string()),
            harness_name: Some("Claude Code".to_string()),
            title: Some("The checkout".to_string()),
            observer_id: Some(format!("o-{session_id}")),
        })
    }
    async fn leave(&self, agent: &Agent) {
        self.0.left.lock().unwrap().push(agent.session_id.clone());
        self.0.does(format!("leave {}", agent.session_id));
    }
    async fn look(&self, session_id: &str) -> Res<Seen> {
        if *self.0.deaf.lock().unwrap() {
            return Err(refuse(codes::OFFLINE, "session-manager didn't answer"));
        }
        let talk = self.0.talks.lock().unwrap().get(session_id).copied();
        let title = talk.map(|_| "The checkout".to_string());
        Ok(Seen {
            talk: talk.unwrap_or(Talk::Gone),
            title,
        })
    }
    async fn say(&self, session_id: &str, text: &str, key: &str) -> Res<()> {
        let said = (session_id.to_string(), text.to_string(), key.to_string());
        self.0.said.lock().unwrap().push(said);
        self.0.does(format!("say {session_id}"));
        Ok(())
    }
    async fn note(&self, session_id: &str, line: &str, _: &str) -> Res<()> {
        let noted = (session_id.to_string(), line.to_string());
        self.0.noted.lock().unwrap().push(noted);
        self.0.does(format!("note {session_id}"));
        Ok(())
    }
    async fn begin(&self, new: &New, text: &str, key: &str) -> Res<String> {
        if new.harness == "nobody" {
            return Err(refuse(codes::NOT_FOUND, "there is no harness \"nobody\""));
        }
        // As the harness: the same key is the same conversation.
        let mut keys = self.0.keys.lock().unwrap();
        if keys.contains(&key.to_string()) {
            return Ok("s-new".to_string());
        }
        keys.push(key.to_string());
        self.0
            .begun
            .lock()
            .unwrap()
            .push((new.clone(), text.to_string()));
        self.0.does("begin s-new".to_string());
        Ok("s-new".to_string())
    }
    async fn held_to(&self, session_id: &str) -> Res<Vec<PathBuf>> {
        let folder = self.0.folder.lock().unwrap().clone();
        let folder = folder.filter(|_| session_id == "s-held");
        Ok(folder.into_iter().collect())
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
    async fn save(&self, changed: &serde_json::Map<String, Value>) -> Res<()> {
        self.0.saved.lock().unwrap().push(json!(changed));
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
        let handler =
            move |payload| -> Served { Box::pin(answer(id, worker.clone(), serve, payload)) };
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
    /// Every answer is checked against what its schema promises.
    pub async fn try_call(&self, function: &str, payload: Value) -> Res<Value> {
        let handler = self.table.handlers.get(function);
        let answer = handler.unwrap_or_else(|| panic!("no {function}"))(payload).await?;
        let catalog = iii_canvas::functions::catalog();
        let spec = catalog.iter().find(|spec| spec.function_id == function);
        let schema = serde_json::to_value(&spec.unwrap().response_schema).unwrap();
        if let Err(why) = keeps(&schema, &schema, &answer) {
            panic!("{function} answers what its schema doesn't say: {why}\n{answer}");
        }
        Ok(answer)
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

/// Whether `value` is as `schema` says, as far as this worker's schemas go:
/// the types, the fields that are always there, and none that nobody named.
pub fn keeps(root: &Value, schema: &Value, value: &Value) -> Result<(), String> {
    if let Some(name) = schema["$ref"].as_str() {
        let name = name.trim_start_matches("#/definitions/");
        return keeps(root, &root["definitions"][name], value)
            .map_err(|why| format!("{name}: {why}"));
    }
    for all in schema["allOf"].as_array().into_iter().flatten() {
        keeps(root, all, value)?;
    }
    for any in ["anyOf", "oneOf"] {
        if let Some(any) = schema[any].as_array() {
            let why: Vec<String> = any
                .iter()
                .filter_map(|one| keeps(root, one, value).err())
                .collect();
            if why.len() == any.len() {
                return Err(why.join(" | "));
            }
        }
    }
    if let Some(known) = schema["enum"]
        .as_array()
        .filter(|known| !known.contains(value))
    {
        return Err(format!("{value} is none of {known:?}"));
    }
    let types = match &schema["type"] {
        Value::Array(types) => types.clone(),
        Value::Null => return Ok(()),
        one => vec![one.clone()],
    };
    let is = |name: &Value| match name.as_str().unwrap() {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        _ => value.is_null(),
    };
    if !types.iter().any(is) {
        return Err(format!("{value} is no {types:?}"));
    }
    for (at, item) in value.as_array().into_iter().flatten().enumerate() {
        keeps(root, &schema["items"], item).map_err(|why| format!("[{at}] {why}"))?;
    }
    let Some(fields) = value.as_object() else {
        return Ok(());
    };
    for name in schema["required"].as_array().into_iter().flatten() {
        if !fields.contains_key(name.as_str().unwrap()) {
            return Err(format!("{name} isn't there"));
        }
    }
    for (name, value) in fields {
        let field = &schema["properties"][name];
        if field.is_null() {
            return Err(format!("nobody said there is a {name:?}"));
        }
        keeps(root, field, value).map_err(|why| format!("{name}: {why}"))?;
    }
    Ok(())
}

/// A picture, all of one colour.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb([240, 236, 228]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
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
