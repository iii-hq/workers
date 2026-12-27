//! Which providers memory's calls reach, against a scripted engine on
//! loopback: no real provider, no charge. The fixture routes as llm-router
//! does and records the provider behind every model call, so a test asserts on
//! who was called rather than on what memory meant to do.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use memory::config::WorkerConfig;
use memory::configuration::ConfigCell;
use memory::deps::Deps;
use memory::functions::call_json;
use memory::hooks::ExtractJobInput;
use serde_json::{Value, json};
use tokio::sync::RwLock;
use tokio_tungstenite::tungstenite::Message;

const BANK: &str = "private";
/// `memory::recall`'s `retrieval`.
const LEXICAL: &str = "bm25-entity";
const HYBRID: &str = "bm25-entity-semantic";
const MEMORY: &str = "The synthetic billing service listens on port 7070";

/// The last embed error and the learned models are process-wide.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Reply = Result<Value, (&'static str, String)>;

#[derive(Clone)]
struct Provider {
    id: &'static str,
    locality: &'static str,
    chat: Option<&'static str>,
    embeds: bool,
}

const ANTHROPIC: Provider = Provider {
    id: "anthropic",
    locality: "remote",
    chat: Some("claude-fixture"),
    embeds: false,
};
const OPENAI: Provider = Provider {
    id: "openai",
    locality: "remote",
    chat: Some("gpt-fixture"),
    embeds: true,
};
const SILENT: Provider = Provider {
    id: "custom",
    locality: "unknown",
    chat: Some("mystery-fixture"),
    embeds: true,
};
const LLAMACPP: Provider = Provider {
    id: "llamacpp",
    locality: "local",
    chat: Some("qwen-fixture"),
    embeds: false,
};
const LOCAL_EMBEDDER: Provider = Provider {
    id: "minilm",
    locality: "local",
    chat: None,
    embeds: true,
};

#[derive(Default)]
struct Engine {
    providers: Vec<Provider>,
    /// A router from before localities: it reports none, has no
    /// `router::embed::providers` and ignores `local_only`.
    old_router: bool,
    /// What `router::embed` fails with.
    embed_error: Option<&'static str>,
    /// Turned local-only by the first model call.
    flip: Option<ConfigCell>,
    /// What `router::complete` answers; empty is `[]`.
    reply: String,
    /// The first model call points this provider at a remote endpoint.
    moves_away: Option<&'static str>,
    /// Down: `router::route` refuses it, and no automatic pick is it.
    down: Option<&'static str>,
    /// What the router does not answer in time.
    silent: Vec<&'static str>,
    /// The workers connected beside memory; `None`: the engine can't say.
    connected: Option<Vec<&'static str>>,
    transcript: Vec<Value>,
    calls: Vec<(String, Value)>,
    /// The session's extraction cursor.
    cursor: Value,
    /// The provider behind each model call.
    reached: Vec<&'static str>,
    /// Memory's stored entry, as it is written there.
    entry: Value,
}

/// The entry with its one template expanded, as a plain read gives it.
fn expanded(entry: &Value) -> Value {
    serde_json::from_str(&entry.to_string().replace("${MEMORY_BANK}", BANK)).unwrap()
}

impl Engine {
    /// `local_only` and `retry_max` of every completion asked for.
    fn limits(&self) -> Vec<Value> {
        let asked = self.calls.iter().filter(|(id, _)| id == "router::complete");
        asked
            .map(|(_, data)| json!([data["local_only"], data["retry_max"]]))
            .collect()
    }

    /// The embedder `router::embed` reaches: the named one, else `openai`,
    /// else the first; only local ones when asked.
    fn embedder(&self, data: &Value) -> Option<Provider> {
        let local_only = data["local_only"] == true && !self.old_router;
        let can = |p: &&Provider| p.embeds && (!local_only || p.locality == "local");
        match data["provider"].as_str() {
            Some(id) => self.providers.iter().filter(can).find(|p| p.id == id),
            None => self
                .providers
                .iter()
                .filter(can)
                .min_by_key(|p| p.id != "openai"),
        }
        .cloned()
    }

    fn answer(&mut self, function: &str, data: &Value) -> Reply {
        self.calls.push((function.into(), data.clone()));
        if self.silent.contains(&function) {
            return Err(("timeout", format!("{function} took too long")));
        }
        match function {
            "engine::workers::info" if self.connected.is_some() => {
                let name = data["name"].as_str().unwrap();
                if self.connected.as_ref().unwrap().contains(&name) {
                    Ok(json!({ "worker": { "name": name, "status": "connected" } }))
                } else {
                    Err(("NOT_FOUND", format!("Worker '{name}' is not connected.")))
                }
            }
            "router::provider::list" => {
                let rows = self.providers.iter().filter(|p| p.chat.is_some()).map(|p| {
                    let mut row = json!({
                        "id": p.id, "display_name": p.id.to_uppercase(),
                        "available": self.down != Some(p.id),
                        "configured": true, "credential_env_var": null,
                        "default_model": p.chat,
                    });
                    if !self.old_router {
                        row["locality"] = json!(p.locality);
                    }
                    row
                });
                Ok(json!({ "providers": rows.collect::<Vec<_>>() }))
            }
            "router::models::list" => Ok(json!({ "models": [] })),
            "router::route" => {
                let model = data["model"].as_str().unwrap();
                let id = model.split_once("::").map_or("openai", |(p, _)| p);
                if self.down == Some(id) {
                    return Err(("router/provider_unavailable", format!("{id} is down")));
                }
                Ok(json!({ "provider": id, "candidates": [id] }))
            }
            "router::embed::providers" if !self.old_router => {
                let rows = self.providers.iter().filter(|p| p.embeds).map(|p| {
                    json!({ "id": p.id, "display_name": p.id, "registered": p.chat.is_some(),
                        "configured": true, "locality": p.locality })
                });
                let rows: Vec<_> = rows.collect();
                let automatic = self.embedder(data).map(|p| p.id);
                Ok(json!({ "providers": rows, "automatic": automatic, "waiting": [] }))
            }
            "router::embed" => {
                let Some(provider) = self.embedder(data) else {
                    return Err(("invocation_failed", "router/no_embed_provider".into()));
                };
                self.reached.push(provider.id);
                if let Some(error) = self.embed_error {
                    return Err(("invocation_failed", error.into()));
                }
                let n = data["input"].as_array().unwrap().len();
                Ok(
                    json!({ "provider": provider.id, "model": format!("{}-embed", provider.id),
                    "embeddings": vec![[1.0, 0.0]; n] }),
                )
            }
            "router::complete" => {
                let model = data["model"].as_str().unwrap();
                let id = model.split_once("::").map_or("openai", |(p, _)| p);
                let provider = self.providers.iter().find(|p| p.id == id).unwrap();
                self.reached.push(provider.id);
                if let Some(id) = self.moves_away.take() {
                    let provider = self.providers.iter_mut().find(|p| p.id == id).unwrap();
                    provider.locality = "remote";
                }
                if let Some(config) = self.flip.take() {
                    let mut config = config.try_write().unwrap();
                    *config = Arc::new(WorkerConfig {
                        local_only: true,
                        ..WorkerConfig::clone(&config)
                    });
                }
                let text = if self.reply.is_empty() {
                    "[]"
                } else {
                    &self.reply
                };
                Ok(
                    json!({ "message": { "role": "assistant", "stop_reason": "stop",
                    "content": [{ "type": "text", "text": text }] } }),
                )
            }
            "session::get" => Ok(json!({ "meta": { "session_id": data["session_id"],
                "metadata": { "memory_bank": BANK } } })),
            "session::list" => Ok(json!({ "sessions": [], "next_cursor": null })),
            "session::messages" => {
                let after = data["after_entry_id"].as_str();
                let read = after.map_or(0, |id| {
                    let at = |m: &Value| m["entry_id"] == id;
                    self.transcript.iter().position(at).unwrap() + 1
                });
                Ok(json!({ "messages": self.transcript[read..], "next_cursor": null }))
            }
            "state::get" => Ok(self.cursor.clone()),
            "state::set" => {
                self.cursor = data["value"].clone();
                Ok(json!({ "ok": true }))
            }
            "engine::queue::enqueue" => Ok(json!({ "ok": true })),
            "configuration::ensure" => Ok(json!({ "ok": true, "created": true })),
            "configuration::get" if data["raw"] == true => Ok(json!({ "value": self.entry })),
            "configuration::get" => Ok(json!({ "value": expanded(&self.entry) })),
            "configuration::set" => {
                self.entry = data["value"].clone();
                Ok(json!({ "new_value": expanded(&self.entry) }))
            }
            _ => Err(("function_not_found", format!("{function} is not here"))),
        }
    }
}

struct Stack {
    deps: Arc<Deps>,
    engine: Arc<Mutex<Engine>>,
    server: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    /// Memory over `engine`, with one saved memory and no call made yet.
    async fn new(engine: Engine, cfg: WorkerConfig) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let engine = Arc::new(Mutex::new(engine));
        let server = tokio::spawn(serve(listener, engine.clone()));
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let dir = tempfile::tempdir().unwrap();
        let store = memory::store::Store::open(dir.path().to_path_buf()).unwrap();
        let deps = Arc::new(Deps {
            hook_binding: Arc::default(),
            closed_tickets: Default::default(),
            emitter: Arc::new(memory::events::Emitter::new(iii.clone())),
            iii,
            store: Arc::new(RwLock::new(Arc::new(store))),
            config: Arc::new(RwLock::new(Arc::new(WorkerConfig {
                default_bank: BANK.into(),
                embeddings_enabled: false,
                ..WorkerConfig::default()
            }))),
        });
        // Committed to the store, not saved through the function: the save's
        // own backfill would call a provider before the test starts.
        let (bank, _) = deps.store().await.ensure_bank(BANK, None).await.unwrap();
        let memory = json!({ "id": memory::types::fingerprint(MEMORY), "text": MEMORY,
            "confidence": "stated", "created_at": 1, "updated_at": 1 });
        bank.commit(serde_json::from_value(memory).unwrap())
            .await
            .unwrap();
        let stack = Self {
            deps,
            engine,
            server,
            _dir: dir,
        };
        stack.configure(cfg).await;
        stack
    }

    async fn configure(&self, cfg: WorkerConfig) {
        *self.deps.config.write().await = Arc::new(WorkerConfig {
            default_bank: BANK.into(),
            ..cfg
        });
    }

    async fn call(&self, function: &str, input: Value) -> Value {
        tokio::time::timeout(
            Duration::from_secs(20),
            call_json(&self.deps, function, input),
        )
        .await
        .expect("bounded")
        .expect("a public function")
        .unwrap_or_else(|e| panic!("{function}: {e}"))
    }

    async fn recall(&self) -> Value {
        self.call(
            "memory::recall",
            json!({ "bank": BANK, "query": "billing service port" }),
        )
        .await
    }

    async fn backfill(&self) {
        memory::embed_client::backfill_bank(self.deps.clone(), BANK.into()).await;
    }

    async fn extract(&self) -> Result<(), String> {
        self.run(json!({ "bank": BANK, "until": "end" })).await
    }

    async fn run(&self, mut job: Value) -> Result<(), String> {
        job["session_id"] = json!("synthetic-session");
        let job: ExtractJobInput = serde_json::from_value(job).unwrap();
        tokio::time::timeout(
            Duration::from_secs(20),
            memory::extract::try_run(&self.deps, &job),
        )
        .await
        .expect("bounded")
    }

    /// Every path of memory that can call a model.
    async fn exercise(&self) -> (Value, Value, Result<(), String>) {
        let recall = self.recall().await;
        self.backfill().await;
        let doctor = self.call("memory::doctor", json!({})).await;
        self.call("memory::providers", json!({})).await;
        let extracted = self.extract().await;
        (recall, doctor, extracted)
    }

    fn reached(&self) -> Vec<&'static str> {
        let mut reached = self.engine.lock().unwrap().reached.clone();
        reached.sort();
        reached.dedup();
        reached
    }
}

async fn serve(listener: tokio::net::TcpListener, engine: Arc<Mutex<Engine>>) {
    let (tcp, _) = listener.accept().await.unwrap();
    let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let hello = json!({ "type": "workerregistered", "worker_id": "offline-memory",
        "features": ["observe.v2"] });
    socket
        .send(Message::Text(hello.to_string().into()))
        .await
        .unwrap();
    while let Some(Ok(frame)) = socket.next().await {
        let request = match frame.to_text().map(serde_json::from_str::<Value>) {
            Ok(Ok(request)) if request["type"] == "invokefunction" => request,
            _ => continue,
        };
        let function = request["function_id"].as_str().unwrap();
        let mut reply = json!({ "type": "invocationresult", "function_id": function,
            "invocation_id": request["invocation_id"] });
        if function == "engine::workers::register" {
            reply["result"] = json!({ "success": true });
        } else {
            match engine.lock().unwrap().answer(function, &request["data"]) {
                Ok(value) => reply["result"] = value,
                Err((code, message)) => {
                    reply["error"] = json!({ "code": code, "message": message })
                }
            }
        }
        if request["invocation_id"].is_null() {
            continue;
        }
        if socket
            .send(Message::Text(reply.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

fn said(text: &str) -> Vec<Value> {
    vec![json!({ "entry_id": "end", "message": { "role": "user",
        "content": [{ "type": "text", "text": text }], "timestamp": 1_760_443_200_000_u64 } })]
}

fn engine(providers: &[Provider]) -> Engine {
    Engine {
        providers: providers.to_vec(),
        transcript: said("The synthetic ledger is rebuilt every Tuesday at noon."),
        ..Engine::default()
    }
}

fn local_only() -> WorkerConfig {
    WorkerConfig {
        local_only: true,
        ..WorkerConfig::default()
    }
}

fn check<'a>(doctor: &'a Value, name: &str) -> &'a Value {
    doctor["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap()
}

#[tokio::test]
async fn local_only_with_mixed_providers_reaches_the_local_ones_alone() {
    let _alone = ALONE.lock().await;
    let stack = Stack::new(
        engine(&[ANTHROPIC, OPENAI, SILENT, LLAMACPP, LOCAL_EMBEDDER]),
        local_only(),
    )
    .await;
    let (recall, doctor, extracted) = stack.exercise().await;
    extracted.unwrap();
    assert_eq!(stack.reached(), ["llamacpp", "minilm"]);
    // The router would retry without the check that comes before each call.
    assert_eq!(stack.engine.lock().unwrap().limits(), [json!([true, 0])]);
    assert_eq!(recall["retrieval"], HYBRID, "{recall}");
    assert_eq!(
        check(&doctor, "extraction-model")["detail"],
        "automatic: llamacpp::qwen-fixture (provider default)"
    );
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(status["extraction"]["provider"], "llamacpp", "{status}");
    assert_eq!(status["extraction"]["locality"], "local");
    assert_eq!(status["embeddings"]["provider"], "minilm");
    assert_eq!(status["embeddings"]["reason"], "embed_only_fallback");
    assert_eq!(status["embeddings"]["model"], "minilm-embed");
}

#[tokio::test]
async fn local_only_without_a_local_provider_calls_nobody_and_recall_still_works() {
    let _alone = ALONE.lock().await;
    let pinned = WorkerConfig {
        extraction_model: "anthropic::claude-fixture".into(),
        embedding_provider: "openai".into(),
        ..local_only()
    };
    for cfg in [local_only(), pinned] {
        let stack = Stack::new(engine(&[ANTHROPIC, OPENAI, SILENT]), cfg).await;
        let (recall, doctor, extracted) = stack.exercise().await;
        assert_eq!(stack.reached(), [""; 0], "zero model calls");
        assert_eq!(recall["retrieval"], LEXICAL, "{recall}");
        assert_eq!(recall["memories"][0]["memory"]["text"], MEMORY, "{recall}");
        extracted.expect("the turn is stepped past");
        assert_eq!(stack.engine.lock().unwrap().cursor["last_entry_id"], "end");
        for name in ["extraction-model", "embeddings-available"] {
            let check = check(&doctor, name);
            assert_eq!(check["ok"], false, "{check}");
        }
        let status = stack.call("memory::providers", json!({})).await;
        assert_eq!(status["extraction"]["state"], "blocked", "{status}");
        assert_eq!(status["embeddings"]["state"], "blocked", "{status}");
        // Turns are stepped past, not queued to fail or to be sent later.
        assert!(!stack.deps.capture_config().await.extraction_enabled);
    }
}

#[tokio::test]
async fn local_only_trusts_no_router_that_does_not_report_where_providers_run() {
    let _alone = ALONE.lock().await;
    let old = Engine {
        old_router: true,
        ..engine(&[OPENAI, LLAMACPP, LOCAL_EMBEDDER])
    };
    let stack = Stack::new(old, local_only()).await;
    let (recall, _, extracted) = stack.exercise().await;
    assert_eq!(stack.reached(), [""; 0], "zero model calls");
    assert_eq!(recall["retrieval"], LEXICAL);
    extracted.expect("the turn is stepped past");
    let status = stack.call("memory::providers", json!({})).await;
    let why = status["extraction"]["detail"].as_str().unwrap();
    assert!(why.contains("update it"), "{why}");
}

#[tokio::test]
async fn without_local_only_the_automatic_choice_is_unchanged_and_shown() {
    let _alone = ALONE.lock().await;
    let stack = Stack::new(
        engine(&[ANTHROPIC, OPENAI, LLAMACPP, LOCAL_EMBEDDER]),
        WorkerConfig::default(),
    )
    .await;
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(stack.reached(), [""; 0], "looking calls no provider");
    assert_eq!(status["extraction"]["provider"], "anthropic", "{status}");
    assert_eq!(status["extraction"]["reason"], "provider_default");
    assert_eq!(status["embeddings"]["provider"], "openai");
    assert_eq!(status["embeddings"]["locality"], "remote");

    stack.exercise().await.2.unwrap();
    assert_eq!(stack.reached(), ["anthropic", "openai"]);
    assert_eq!(stack.engine.lock().unwrap().limits(), [json!([null, null])]);

    // A provider that goes away changes the next answer.
    stack.engine.lock().unwrap().providers.remove(0);
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(status["extraction"]["provider"], "llamacpp", "{status}");

    // A draft is looked at without being saved.
    let draft = stack
        .call("memory::providers", json!({ "local_only": true }))
        .await;
    assert_eq!(draft["embeddings"]["provider"], "minilm", "{draft}");
    assert!(!stack.deps.config().await.local_only);
}

#[tokio::test]
async fn a_named_embedding_provider_is_the_one_called_and_never_replaced() {
    let _alone = ALONE.lock().await;
    let cfg = WorkerConfig {
        embedding_provider: "minilm".into(),
        extraction_enabled: false,
        ..WorkerConfig::default()
    };
    let stack = Stack::new(engine(&[OPENAI, LOCAL_EMBEDDER]), cfg).await;
    assert_eq!(stack.recall().await["retrieval"], HYBRID);
    assert_eq!(stack.reached(), ["minilm"]);

    // Gone: recall degrades instead of moving to the remote provider.
    stack.engine.lock().unwrap().providers.pop();
    let recall = stack.recall().await;
    assert_eq!(recall["retrieval"], LEXICAL, "{recall}");
    assert_eq!(recall["memories"][0]["memory"]["text"], MEMORY);
    assert_eq!(stack.reached(), ["minilm"]);
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(status["embeddings"]["state"], "unavailable", "{status}");
}

#[tokio::test]
async fn an_exhausted_quota_is_shown_and_recall_stays_lexical() {
    let _alone = ALONE.lock().await;
    let stack = Stack::new(
        Engine {
            embed_error: Some("provider/upstream_status: 429 insufficient_quota"),
            ..engine(&[OPENAI])
        },
        WorkerConfig::default(),
    )
    .await;
    let recall = stack.recall().await;
    assert_eq!(recall["retrieval"], LEXICAL, "{recall}");
    assert_eq!(recall["memories"][0]["memory"]["text"], MEMORY);
    let failing = stack.call("memory::providers", json!({})).await;
    let error = failing["embeddings"]["last_error"].as_str().unwrap();
    assert!(error.contains("429 insufficient_quota"), "{error}");

    stack.engine.lock().unwrap().embed_error = None;
    stack.recall().await;
    let healed = stack.call("memory::providers", json!({})).await;
    assert!(healed["embeddings"].get("last_error").is_none(), "{healed}");
}

#[tokio::test]
async fn local_only_turned_on_mid_pass_stops_the_next_call() {
    let _alone = ALONE.lock().await;
    // Two pieces, so two model calls in one pass.
    let long = "The synthetic ledger is rebuilt every Tuesday at noon. ".repeat(700);
    let mut fixture = engine(&[OPENAI]);
    fixture.transcript = said(&long);
    let cfg = WorkerConfig {
        embeddings_enabled: false,
        ..WorkerConfig::default()
    };
    let stack = Stack::new(fixture, cfg).await;
    stack.engine.lock().unwrap().flip = Some(stack.deps.config.clone());
    let error = stack.extract().await.unwrap_err();
    assert!(error.contains("local-only mode was turned on"), "{error}");
    assert_eq!(stack.engine.lock().unwrap().reached, ["openai"]);
}

#[tokio::test]
async fn a_continuation_stopped_before_its_call_is_not_counted() {
    let _alone = ALONE.lock().await;
    let mut fixture = engine(&[OPENAI]);
    // As many memories as one call may keep, so the pass asks for more.
    fixture.reply = json!([{ "text": "The synthetic ledger is rebuilt every Tuesday at noon",
        "entities": [], "replaces": null }])
    .to_string();
    let cfg = WorkerConfig {
        embeddings_enabled: false,
        max_memories_per_turn: 1,
        ..WorkerConfig::default()
    };
    let stack = Stack::new(fixture, cfg).await;
    stack.engine.lock().unwrap().flip = Some(stack.deps.config.clone());
    stack.extract().await.unwrap();
    let doctor = stack.call("memory::doctor", json!({})).await;
    let last = &doctor["extraction"]["last"];
    assert_eq!(
        (&last["calls"], &last["saturated"]),
        (&json!(1), &json!(1)),
        "{last}"
    );
    assert!(last["continuations"].as_u64().unwrap_or(0) == 0, "{last}");
}

#[tokio::test]
async fn a_local_provider_moved_to_a_remote_endpoint_mid_pass_gets_no_more_calls() {
    let _alone = ALONE.lock().await;
    let mut fixture = engine(&[LLAMACPP]);
    fixture.transcript =
        said(&"The synthetic ledger is rebuilt every Tuesday at noon. ".repeat(700));
    fixture.moves_away = Some("llamacpp");
    let cfg = WorkerConfig {
        embeddings_enabled: false,
        ..local_only()
    };
    let stack = Stack::new(fixture, cfg).await;
    let error = stack.extract().await.unwrap_err();
    assert!(error.contains("is a remote provider"), "{error}");
    assert_eq!(stack.engine.lock().unwrap().reached, ["llamacpp"]);
}

/// One exchange whose step the hook stamped for extraction into [`BANK`].
fn stamped_turn(turn: &str, request: &str) -> Vec<Value> {
    let at = 1_760_443_200_000_u64;
    vec![
        json!({ "entry_id": format!("{turn}-user"), "message": { "role": "user",
            "content": [{ "type": "text", "text": request }], "timestamp": at } }),
        json!({ "entry_id": format!("{turn}-end"),
            "message": { "role": "assistant",
                "content": [{ "type": "text", "text": "Noted." }], "timestamp": at },
            "origin": { "turn_id": turn, "memory_extraction": true, "memory_bank": BANK,
                "memory_derived": false } }),
    ]
}

#[tokio::test]
async fn a_turn_held_by_local_only_is_never_sent_once_the_mode_is_off() {
    let _alone = ALONE.lock().await;
    let off = WorkerConfig {
        embeddings_enabled: false,
        ..WorkerConfig::default()
    };
    let on = WorkerConfig {
        local_only: true,
        ..off.clone()
    };
    // Ended by the job turn-end queues while held, or by the retry of one
    // queued before the mode was turned on, extraction turned off with it or
    // not.
    for (skip, extraction_enabled) in [(true, true), (false, true), (false, false)] {
        let mut fixture = engine(&[OPENAI]);
        fixture.transcript = stamped_turn("held", "The held ledger closes at noon on Fridays.");
        let on = WorkerConfig {
            extraction_enabled,
            ..on.clone()
        };
        let stack = Stack::new(fixture, on).await;
        let job = |turn: &str, skip: bool| {
            let mut job = json!({ "turn_id": turn, "until": format!("{turn}-end"), "skip": skip });
            if !skip {
                job["bank"] = json!(BANK);
            }
            job
        };
        stack.run(job("held", skip)).await.unwrap();
        assert_eq!(stack.reached(), [""; 0]);

        stack.configure(off.clone()).await;
        let later = stamped_turn("later", "The later ledger closes at dusk on Mondays.");
        stack.engine.lock().unwrap().transcript.extend(later);
        stack.run(job("later", false)).await.unwrap();
        let engine = stack.engine.lock().unwrap();
        let sent: Vec<String> = engine
            .calls
            .iter()
            .filter(|(id, _)| id == "router::complete")
            .map(|(_, data)| data.to_string())
            .collect();
        assert_eq!(
            sent.len(),
            1,
            "skip {skip}, extraction {extraction_enabled}"
        );
        assert!(
            sent[0].contains("later ledger"),
            "skip {skip}, extraction {extraction_enabled}"
        );
        assert!(
            !sent[0].contains("held ledger"),
            "skip {skip}, extraction {extraction_enabled}"
        );
    }
}

#[tokio::test]
async fn a_pin_that_is_down_is_held_when_remote_and_retried_when_local() {
    let _alone = ALONE.lock().await;
    for (id, model, captures) in [
        ("openai", "openai::gpt-fixture", false),
        ("llamacpp", "llamacpp::qwen-fixture", true),
    ] {
        let mut fixture = engine(&[OPENAI, LLAMACPP]);
        fixture.down = Some(id);
        let cfg = WorkerConfig {
            extraction_model: model.into(),
            ..local_only()
        };
        let stack = Stack::new(fixture, cfg).await;
        let cfg = stack.deps.capture_config().await;
        assert_eq!(cfg.extraction_enabled, captures, "{id}");
    }
}

#[tokio::test]
async fn a_failed_backfill_is_told_and_another_providers_model_is_not() {
    let _alone = ALONE.lock().await;
    let cfg = WorkerConfig {
        extraction_enabled: false,
        ..WorkerConfig::default()
    };
    let stack = Stack::new(engine(&[LOCAL_EMBEDDER]), cfg).await;
    stack.recall().await;
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(status["embeddings"]["model"], "minilm-embed", "{status}");
    assert_eq!(status["embeddings"]["confirmed"], true);

    // OpenAI takes over: MiniLM's model is not shown beside its name.
    {
        let mut engine = stack.engine.lock().unwrap();
        engine.providers.push(OPENAI);
        engine.embed_error = Some("provider/upstream_status: 429 insufficient_quota");
    }
    stack.backfill().await;
    let status = stack.call("memory::providers", json!({})).await;
    let embeddings = &status["embeddings"];
    assert_eq!(embeddings["provider"], "openai", "{status}");
    assert!(embeddings.get("model").is_none(), "{status}");
    assert_eq!(embeddings["confirmed"], false);
    assert!(embeddings.get("last_error").is_none(), "no query failed");
    let waiting = embeddings["backfill_error"].as_str().unwrap();
    assert!(waiting.starts_with("bank private: "), "{waiting}");
    assert!(waiting.contains("429"), "{waiting}");
}

/// What `memory::providers` says while the calls go on: who gets them can't be
/// told, which is not that nobody does.
#[tokio::test]
async fn a_router_that_does_not_say_who_gets_it_is_taken_as_leaving() {
    let _alone = ALONE.lock().await;
    let automatic = WorkerConfig::default();
    let pinned = WorkerConfig {
        extraction_model: "anthropic::claude-fixture".into(),
        embedding_provider: "openai".into(),
        ..WorkerConfig::default()
    };
    for (cfg, learner, embedder) in [
        (&automatic, Value::Null, Value::Null),
        (&pinned, json!("anthropic"), json!("openai")),
    ] {
        let mut fixture = engine(&[ANTHROPIC, OPENAI, LOCAL_EMBEDDER]);
        fixture.silent = vec!["router::provider::list", "router::embed::providers"];
        let stack = Stack::new(fixture, cfg.clone()).await;
        assert_eq!(stack.recall().await["retrieval"], HYBRID);
        assert_eq!(stack.reached(), ["openai"], "it is sent all the same");
        let status = stack.call("memory::providers", json!({})).await;
        for (feature, provider) in [("extraction", &learner), ("embeddings", &embedder)] {
            let told = &status[feature];
            assert_eq!(told["state"], "ready", "{status}");
            assert_eq!(told["locality"], "unknown", "{status}");
            assert_eq!(&told["provider"], provider, "{status}");
            let why = told["detail"].as_str().unwrap();
            assert!(why.contains("took too long"), "{why}");
        }
        // With the mode on nothing is sent before the router answers.
        let draft = json!({ "local_only": true });
        let held = stack.call("memory::providers", draft).await;
        assert_eq!(held["embeddings"]["state"], "unavailable", "{held}");
        assert_eq!(held["extraction"]["state"], "unavailable", "{held}");
    }

    // One from before `router::embed::providers`: the same.
    let old = Engine {
        old_router: true,
        ..engine(&[OPENAI, LOCAL_EMBEDDER])
    };
    let stack = Stack::new(old, WorkerConfig::default()).await;
    assert_eq!(stack.recall().await["retrieval"], HYBRID);
    assert_eq!(stack.reached(), ["openai"]);
    let status = stack.call("memory::providers", json!({})).await;
    let embeddings = &status["embeddings"];
    assert_eq!(embeddings["state"], "ready", "{status}");
    assert_eq!(embeddings["locality"], "unknown");
    let why = embeddings["detail"].as_str().unwrap();
    assert!(why.contains("update it"), "{why}");
}

#[tokio::test]
async fn who_gets_it_once_back_is_named() {
    let _alone = ALONE.lock().await;
    let pinned = WorkerConfig {
        extraction_model: "openai::gpt-fixture".into(),
        ..WorkerConfig::default()
    };
    for (providers, down, cfg, state, provider) in [
        // Nobody else.
        (
            vec![ANTHROPIC],
            "anthropic",
            WorkerConfig::default(),
            "unavailable",
            Value::Null,
        ),
        // The next one has it meanwhile, on this machine or not.
        (
            vec![ANTHROPIC, LLAMACPP],
            "anthropic",
            WorkerConfig::default(),
            "ready",
            json!("llamacpp"),
        ),
        (
            vec![ANTHROPIC, OPENAI],
            "openai",
            pinned,
            "unavailable",
            Value::Null,
        ),
    ] {
        let mut fixture = engine(&providers);
        fixture.down = Some(down);
        let stack = Stack::new(fixture, cfg).await;
        let status = stack.call("memory::providers", json!({})).await;
        let told = &status["extraction"];
        assert_eq!(told["state"], state, "{status}");
        assert_eq!(told["provider"], provider, "{status}");
        assert_eq!(told["waiting"], json!([down.to_uppercase()]), "{status}");
    }
    // One tried after the pick changes nothing when it is back.
    let mut fixture = engine(&[ANTHROPIC, OPENAI]);
    fixture.down = Some("openai");
    let stack = Stack::new(fixture, WorkerConfig::default()).await;
    let status = stack.call("memory::providers", json!({})).await;
    assert_eq!(status["extraction"]["provider"], "anthropic", "{status}");
    assert_eq!(status["extraction"].get("waiting"), None, "{status}");
}

#[tokio::test]
async fn another_worker_that_sends_memories_is_named() {
    let _alone = ALONE.lock().await;
    let other = |state: &str| json!([{ "worker": "memory-consolidate", "state": state }]);
    for (connected, want) in [
        (Some(vec!["memory-consolidate"]), other("connected")),
        (Some(vec![]), json!([])),
        (None, other("unknown")),
    ] {
        let mut fixture = engine(&[LLAMACPP, LOCAL_EMBEDDER]);
        fixture.connected = connected;
        let stack = Stack::new(fixture, local_only()).await;
        let status = stack.call("memory::providers", json!({})).await;
        assert_eq!(status["other_senders"], want, "{status}");
    }
}

async fn switch(stack: &Stack, on: bool) -> Result<Value, String> {
    let req = serde_json::from_value(json!({ "on": on })).unwrap();
    let answer = memory::functions::providers::set_local_only(&stack.deps, req).await;
    answer
        .map(|a| serde_json::to_value(a).unwrap())
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn the_switch_is_in_force_once_it_answers_and_writes_nothing_else() {
    let _alone = ALONE.lock().await;
    let cfg = WorkerConfig {
        extraction_enabled: false,
        ..local_only()
    };
    let mut fixture = engine(&[OPENAI]);
    fixture.entry = cfg.to_json();
    fixture.entry["default_bank"] = json!("${MEMORY_BANK}");
    let written = fixture.entry.clone();
    let stack = Stack::new(fixture, cfg).await;
    assert_eq!(stack.recall().await["retrieval"], LEXICAL);
    let draft = json!({ "local_only": false });
    let draft = stack.call("memory::providers", draft).await;
    assert_eq!(draft["embeddings"]["provider"], "openai", "{draft}");
    assert_eq!(stack.reached(), [""; 0], "told before it is sent");

    assert_eq!(
        switch(&stack, false).await,
        Ok(json!({ "local_only": false }))
    );
    let mut off = written.clone();
    off["local_only"] = json!(false);
    assert_eq!(stack.engine.lock().unwrap().entry, off, "the template too");
    assert_eq!(stack.recall().await["retrieval"], HYBRID);
    assert_eq!(stack.reached(), ["openai"]);
    let tried = json!({ "bank": BANK, "query": "which port has billing" });
    let preview = stack.call("memory::preview", tried.clone()).await;
    assert_eq!(preview["retrieval"], HYBRID, "{preview}");

    assert_eq!(
        switch(&stack, true).await,
        Ok(json!({ "local_only": true }))
    );
    assert_eq!(stack.engine.lock().unwrap().entry, written);
    let sent = stack.engine.lock().unwrap().reached.len();
    assert_eq!(stack.recall().await["retrieval"], LEXICAL);
    // Nor by the vector a provider gave before for this very question.
    let preview = stack.call("memory::preview", tried).await;
    assert_eq!(preview["retrieval"], LEXICAL, "{preview}");
    assert_eq!(stack.engine.lock().unwrap().reached.len(), sent);

    // An entry it can't read is not written over.
    stack.engine.lock().unwrap().entry = json!("lost");
    let error = switch(&stack, false).await.unwrap_err();
    assert!(error.contains("not an object"), "{error}");
    assert_eq!(stack.engine.lock().unwrap().entry, "lost");
    assert!(stack.deps.config().await.local_only);
}

#[tokio::test]
async fn a_first_run_is_offered_local_only_and_a_seed_file_is_kept_as_written() {
    let _alone = ALONE.lock().await;
    let stack = Stack::new(engine(&[]), WorkerConfig::default()).await;
    let seed = WorkerConfig {
        extraction_model: "anthropic::claude-fixture".into(),
        ..WorkerConfig::default()
    };
    for seed in [None, Some(&seed)] {
        memory::configuration::register_config(&stack.deps.iii, seed)
            .await
            .unwrap();
    }
    let engine = stack.engine.lock().unwrap();
    let offered: Vec<&Value> = engine
        .calls
        .iter()
        .filter(|(id, _)| id == "configuration::ensure")
        .map(|(_, data)| &data["initial_value"]["local_only"])
        .collect();
    assert_eq!(offered, [&json!(true), &json!(false)]);
}
