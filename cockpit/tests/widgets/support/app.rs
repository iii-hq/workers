//! The iii app, as far as a widget goes: it opens one, runs its script in the
//! SDK's test host (`crates/widget-compiler/tests/node/screen.mjs`), and keeps the rules that every
//! host of the README's wire contract does.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::protocol::Capture;
use iii_sdk::{
    CallRequest, IIIClient, Observed, ObserverHandle, ObserverOptions, RegisterFunction, Source,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as Turn, oneshot};

/// How long after a touch a call of the script is the person's.
const TOUCH: Duration = Duration::from_secs(5);

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    let call = CallRequest {
        timeout_ms: Some(30_000),
        ..CallRequest::new(function_id, payload)
    };
    iii.call(call).await
}

pub struct App {
    iii: Arc<IIIClient>,
    pub widget_id: String,
    pass: Mutex<String>,
    touched: Mutex<Option<(String, Instant)>>,
    input: Turn<ChildStdin>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    observers: Turn<HashMap<u64, ObserverHandle>>,
    ids: AtomicU64,
    /// What the person says to each question, and the cards they saw.
    pub yes: Mutex<bool>,
    pub cards: Mutex<Vec<Value>>,
    /// What `widget::call` answered, in order.
    pub answers: Mutex<Vec<Value>>,
    _node: Child,
    _script: tempfile::TempDir,
}

impl App {
    /// Opens the widget and draws it. `None` on a machine without Node, which
    /// CI has.
    pub async fn open(iii: &Arc<IIIClient>, widget_id: &str) -> Option<Arc<Self>> {
        let opened = call(
            iii,
            "cockpit::widgets::open",
            json!({ "widget_id": widget_id }),
        )
        .await;
        let opened = opened.unwrap();
        let bundle = json!({ "path": opened["bundle"]["path"] });
        let bundle = call(iii, "widget::native-ui", bundle).await.unwrap();
        let script = bundle["content"].as_str().unwrap();
        // The app runs no script but the one whose hash it was told.
        let hash = hex::encode(Sha256::digest(script));
        assert_eq!(opened["bundle"]["hash"], json!(hash));

        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("widget.js");
        std::fs::write(&file, script).unwrap();
        let node = Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../crates/widget-compiler/tests/node/screen.mjs"
            ))
            .arg(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut node = match node {
            Ok(node) => node,
            Err(error) if std::env::var_os("CI").is_none() => {
                eprintln!("skipped, for there is no Node here: {error}");
                return None;
            }
            Err(error) => panic!("Node is in CI: {error}"),
        };
        let output = node.stdout.take().unwrap();
        let app = Arc::new(Self {
            iii: iii.clone(),
            widget_id: widget_id.to_string(),
            pass: Mutex::new(opened["pass"].as_str().unwrap().to_string()),
            touched: Mutex::default(),
            input: Turn::new(node.stdin.take().unwrap()),
            waiting: Mutex::default(),
            observers: Turn::default(),
            ids: AtomicU64::new(1),
            yes: Mutex::new(true),
            cards: Mutex::default(),
            answers: Mutex::default(),
            _node: node,
            _script: folder,
        });
        let listening = app.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(output).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                listening.heard(&serde_json::from_str(&line).unwrap()).await;
            }
            // Nobody answers any more.
            listening.waiting.lock().unwrap().clear();
        });
        app.run("mount", json!([])).await;
        Some(app)
    }

    /// Tells the screen to do something, and waits for what came of it.
    async fn run(&self, run: &str, args: Value) -> Value {
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let (done, answer) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, done);
        let line = json!({ "id": id, "run": run, "args": args }).to_string() + "\n";
        self.input
            .lock()
            .await
            .write_all(line.as_bytes())
            .await
            .unwrap();
        let answer = answer.await.expect("the screen answers");
        answer.unwrap_or_else(|error| panic!("{run}: {error}"))
    }

    async fn heard(self: &Arc<Self>, line: &Value) {
        if let Some(id) = line["done"].as_u64() {
            let waiting = self.waiting.lock().unwrap().remove(&id).unwrap();
            let _ = waiting.send(match line["error"].as_str() {
                Some(error) => Err(error.to_string()),
                None => Ok(line["value"].clone()),
            });
        } else if let Some(of) = line["call"].as_u64() {
            let (app, asked) = (self.clone(), line["payload"].clone());
            tokio::spawn(async move {
                let answer = app.broker(&asked).await;
                app.answers.lock().unwrap().push(answer.clone());
                app.run("answer", json!([of, answer])).await;
            });
        } else if let Some(sub) = line["on"].as_u64() {
            self.observe(sub, &line["args"]).await;
        } else if let Some(sub) = line["off"].as_u64()
            && let Some(observer) = self.observers.lock().await.remove(&sub)
        {
            observer.dispose().await.unwrap();
        }
    }

    /// A call of the script. Of what it wrote, only `fn` and `payload` go on:
    /// the pass, the touch and the person's yes are the app's own.
    async fn broker(&self, asked: &Value) -> Value {
        let touched = self.touched.lock().unwrap().clone();
        let tap = touched.filter(|(_, at)| at.elapsed() < TOUCH);
        let mut request = json!({
            "pass": *self.pass.lock().unwrap(),
            "fn": asked["fn"],
            "payload": asked["payload"],
        });
        if let Some((tap, _)) = tap {
            request["tap"] = json!(tap);
        }
        let mut answer = self.ask(&request).await;
        if answer["code"] == "pass_gone" {
            let open = json!({ "widget_id": self.widget_id });
            let opened = call(&self.iii, "cockpit::widgets::open", open)
                .await
                .unwrap();
            request["pass"] = opened["pass"].clone();
            *self.pass.lock().unwrap() = opened["pass"].as_str().unwrap().to_string();
            answer = self.ask(&request).await;
        }
        if answer["outcome"] != "asks" {
            return answer;
        }
        // The question is read from the harness and drawn by the app, and the
        // answer goes from the app to the harness. This worker has no
        // part in it.
        let ask = json!({ "ask_id": answer["ask_id"] });
        let asked = call(&self.iii, "harness::outside::asked", ask)
            .await
            .unwrap();
        self.cards.lock().unwrap().push(asked["card"].clone());
        let yes = *self.yes.lock().unwrap();
        let said = json!({ "ask_id": answer["ask_id"], "allow": yes });
        call(&self.iii, "harness::outside::answer", said)
            .await
            .unwrap();
        if !yes {
            return json!({ "outcome": "refused", "code": "said_no", "message": "You said no." });
        }
        request["yes"] = answer["ask_id"].clone();
        self.ask(&request).await
    }

    async fn ask(&self, request: &Value) -> Value {
        let answer = call(&self.iii, "widget::call", request.clone()).await;
        answer.unwrap_or_else(|error| {
            json!({ "outcome": "refused", "code": "gate_away", "message": error.to_string() })
        })
    }

    async fn observe(self: &Arc<Self>, sub: u64, asked: &Value) {
        let args = json!({
            "pass": *self.pass.lock().unwrap(),
            "fn": asked["fn"],
            "args": asked["args"],
            "filters": asked["filters"],
        });
        // Its events come one after the other, as the engine sends them.
        let target = format!("test-app::on-feed-{}-{sub}", self.widget_id);
        let app = self.clone();
        let deliver = move |observed: Observed| {
            let app = app.clone();
            async move {
                app.run("event", json!([observed.output])).await;
                Ok::<_, Error>(json!({}))
            }
        };
        self.iii
            .register_function(target.as_str(), RegisterFunction::new_async(deliver));
        let source = Source::function("widget::feed")
            .args(args)
            .capture([Capture::Output]);
        let observer = self
            .iii
            .observe_with(source, &target, ObserverOptions::default());
        self.observers.lock().await.insert(sub, observer);
    }

    /// The observers the script asked for are there, or why one isn't.
    pub async fn observes(&self) -> Result<(), Error> {
        for observer in self.observers.lock().await.values() {
            observer.ready().await?;
        }
        Ok(())
    }

    /// The person touches a button.
    pub async fn press(&self, text: &str) {
        let tap = format!("tap-{}", self.ids.fetch_add(1, Ordering::Relaxed));
        *self.touched.lock().unwrap() = Some((tap, Instant::now()));
        self.run("press", json!([text])).await;
    }

    pub async fn errors(&self) -> Value {
        self.run("errors", json!([])).await
    }

    /// What it drew that no widget draws: an app stops the script there.
    pub async fn wrong(&self) -> Value {
        self.run("wrong", json!([])).await
    }

    /// Every text on the screen, in order.
    pub async fn texts(&self) -> Vec<String> {
        fn read(node: &Value, texts: &mut Vec<String>) {
            if let Some(text) = node["props"]["text"].as_str() {
                texts.push(text.to_string());
            }
            let slots = node["slots"].as_object().into_iter().flatten();
            for node in slots.flat_map(|(_, nodes)| nodes.as_array().unwrap()) {
                read(node, texts);
            }
        }
        let mut texts = Vec::new();
        read(&self.run("tree", json!([])).await, &mut texts);
        texts
    }

    /// Waits until `text` is on the screen.
    #[track_caller]
    pub fn shows(&self, text: &str) -> impl Future<Output = ()> {
        let from = std::panic::Location::caller();
        async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let texts = self.texts().await;
                if texts.iter().any(|one| one.contains(text)) {
                    return;
                }
                let errors = self.errors().await;
                let answers = self.answers.lock().unwrap().clone();
                assert!(
                    Instant::now() < deadline,
                    "{from}: {text:?} isn't in {texts:?}; errors {errors}; answers {answers:?}"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}
