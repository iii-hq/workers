//! Registers Antigravity (`agy acp`) as the llm-router provider `antigravity`
//! and streams its turns as router frames; also the `status` and
//! `refresh_models` functions behind the ADE setup screen.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::provider_scaffold::aborts::{StreamAborts, make_abort};
use llm_router::provider_scaffold::http::refuse_local_only;
use llm_router::provider_scaffold::registration::typed_async_with_bad_request;
use llm_router::provider_scaffold::router_client::{call, observe_router_ready, register};
use llm_router::types::events::{ErrorKind, StopReason};
use llm_router::types::model::{AgentFunction, Model, ReasoningEffort, ThinkingLevel};
use llm_router::types::router::{
    ProviderDeclaration, ProviderDefaults, ProviderLocality, ProviderReadyAck, ProviderStreamInput,
    ProviderStreamOutput, RefreshModelsRequest, RouterReadyEvent,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::acp::{TurnEvent, fired};
use crate::antigravity::{
    AgentModel, Antigravity, BinaryProbe, Credentials, DEFAULT_MODEL, ICON_SVG, Login,
    PROMPT_OVERHEAD_TOKENS, QuotaGroup, TurnOptions, TurnResult, default_model, usage_limit_error,
};
use crate::frames::Frames;
use crate::prompt::{host_instructions, render_prompt, upstream_model};
use crate::{DISPLAY_NAME, PROVIDER_ID, WORKER_ID, host, lock, now_ms, surface};

pub const STREAM_ID: &str = "provider::antigravity::stream";
pub const ABORT_ID: &str = "provider::antigravity::abort";
pub const ON_ROUTER_READY_ID: &str = "provider::antigravity::on_router_ready";
pub const STATUS_ID: &str = "provider::antigravity::status";
pub const REFRESH_MODELS_ID: &str = "provider::antigravity::refresh_models";

const PING_INTERVAL: Duration = Duration::from_millis(25_000);
/// How often a turn checks whether its router channel was closed.
const SINK_POLL: Duration = Duration::from_millis(250);
const SHUTDOWN_SETTLE: Duration = Duration::from_millis(5_000);
/// Used when agy's window for a model is not known. Output limits are not reported at all.
pub const CONTEXT_WINDOW: u64 = 200_000;
pub const MAX_OUTPUT_TOKENS: u64 = 64_000;
const TOKEN_KEY: &str = "registration_token";
/// `status` reads the quota again once its reading is this old.
const QUOTA_MAX_AGE: Duration = Duration::from_secs(300);
/// Check again and a turn that hit the quota read it again, but at most this
/// often after a read that worked (a failed one, they read again at once).
const QUOTA_MIN_AGE: Duration = Duration::from_secs(60);

/// The result of a model listing or a turn, as the settings screen reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// The agy binary it came from: only the current one's says anything about sign-in.
    pub bin: String,
    pub ok: bool,
    pub at: i64,
    pub message: Option<String>,
    pub kind: Option<ErrorKind>,
}

impl Outcome {
    fn ok(bin: String) -> Self {
        Self {
            bin,
            ok: true,
            at: now_ms(),
            message: None,
            kind: None,
        }
    }

    fn failed(bin: String, message: String, kind: ErrorKind) -> Self {
        Self {
            bin,
            ok: false,
            at: now_ms(),
            message: Some(message),
            kind: Some(kind),
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct StatusRequest {}

/// `provider::antigravity::status`: presence flags, never a token or key.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Status {
    /// The machine agy must be installed and signed in on; the ADE may be open elsewhere.
    pub host: String,
    pub binary: BinaryProbe,
    /// From the current binary's last model listing or a newer turn's auth failure: `null` when unknown.
    pub signed_in: Option<bool>,
    pub credentials: Credentials,
    pub models: ModelsStatus,
    pub registered: bool,
    pub last_turn_error: Option<TurnError>,
    pub login: Login,
    /// The current binary's last `agy usage` reading: `null` until there is one.
    pub quota: Option<QuotaReading>,
}

/// One `agy usage --json`, read in the background.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct QuotaReading {
    pub read_at_ms: i64,
    /// The agy binary it read: another binary's reading is not shown.
    pub bin: String,
    /// Empty when the read failed.
    pub groups: Vec<QuotaGroup>,
    pub error: Option<String>,
    /// The kind of `error`, for the account's usage; not part of `status`.
    #[serde(skip)]
    pub error_kind: Option<ErrorKind>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ModelsStatus {
    /// The listed models plus `default`.
    pub count: usize,
    pub listed_at: Option<i64>,
    pub error: Option<String>,
    pub error_kind: Option<ErrorKind>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct TurnError {
    pub kind: Option<ErrorKind>,
    pub message: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RefreshResponse {
    /// The models now registered, `default` included.
    pub count: usize,
}

/// The last quota reading, and the one read in flight.
#[derive(Default)]
struct Quota {
    reading: Option<QuotaReading>,
    running: Option<Shared<BoxFuture<'static, ()>>>,
    /// Stopped on shutdown, so an `agy usage` in flight goes with it.
    task: Option<AbortHandle>,
    /// Counts the accounts read for: a reading of the one before is dropped.
    account: u64,
}

#[derive(Default)]
struct TokenCache {
    token: Option<String>,
    persisted: Option<String>,
    loaded: bool,
}

/// One registration loop at a time; a request while it runs makes it go round once more.
#[derive(Default)]
struct Rebind {
    requested: bool,
    running: Option<Shared<BoxFuture<'static, ()>>>,
    /// The loop's task, stopped on shutdown so an `agy models` in flight goes with it.
    task: Option<AbortHandle>,
}

pub struct Provider {
    iii: IIIClient,
    agent: Antigravity,
    models: Mutex<Vec<AgentModel>>,
    token: Mutex<TokenCache>,
    rebind: Mutex<Rebind>,
    // What the settings screen reports; kept in memory only.
    listing: Mutex<Option<Outcome>>,
    last_turn_error: Mutex<Option<Outcome>>,
    quota: Mutex<Quota>,
    registered: AtomicBool,
    shutdown: watch::Sender<bool>,
    /// Streams in flight, awaited (briefly) on shutdown.
    active: watch::Sender<usize>,
    aborts: StreamAborts,
    /// Attempts in flight per `resolution_key`: the key's abort entry goes with the last one.
    abort_holds: Mutex<HashMap<String, usize>>,
}

impl Provider {
    pub fn new(iii: IIIClient, agent: Antigravity) -> Arc<Self> {
        Arc::new(Self {
            iii,
            agent,
            models: Mutex::new(Vec::new()),
            token: Mutex::new(TokenCache::default()),
            rebind: Mutex::new(Rebind::default()),
            listing: Mutex::new(None),
            last_turn_error: Mutex::new(None),
            quota: Mutex::new(Quota::default()),
            registered: AtomicBool::new(false),
            shutdown: watch::Sender::new(false),
            active: watch::Sender::new(0),
            aborts: StreamAborts::new(),
            abort_holds: Mutex::new(HashMap::new()),
        })
    }

    pub fn register(self: &Arc<Self>) {
        let internal = json!({ "internal": true });
        let provider = self.clone();
        self.iii.register_function(
            STREAM_ID,
            llm_router::provider_scaffold::registration::typed_async_with_inputs(
                move |input: ProviderStreamInput| provider.clone().stream(input),
                bad_stream_input,
                bad_stream_input,
                surface::INPUTS,
            )
            .description(format!(
                "Stream a {DISPLAY_NAME} turn through the local agy over ACP."
            ))
            .metadata(llm_router::provider_scaffold::inputs::with_mappings(
                internal.clone(),
                surface::INPUTS,
            )),
        );
        self.iii.register_function(
            ABORT_ID,
            typed_async_with_bad_request(make_abort(self.aborts.clone()), bad_stream_input)
                .description(format!("Cancel an in-flight {DISPLAY_NAME} turn."))
                .metadata(internal.clone()),
        );
        // The router also finds live providers by this exact id and calls it directly.
        let provider = self.clone();
        self.iii.register_function(
            ON_ROUTER_READY_ID,
            RegisterFunction::new_async(move |_event: RouterReadyEvent| {
                provider.redeclare();
                async { Ok::<_, Error>(ProviderReadyAck { ok: true }) }
            })
            .description(format!(
                "Re-register {DISPLAY_NAME} after an llm-router restart."
            ))
            .metadata(internal),
        );
        observe_router_ready(&self.iii, ON_ROUTER_READY_ID);
        // Read by the settings screen; returns presence flags, never a token or key.
        let provider = self.clone();
        self.iii.register_function(
            STATUS_ID,
            RegisterFunction::new_async(move |_request: StatusRequest| {
                let provider = provider.clone();
                async move { Ok::<_, Error>(provider.status().await) }
            })
            .description(format!(
                "{DISPLAY_NAME}: host, binary, version, sign-in state, model count, last error and quota."
            )),
        );
        let provider = self.clone();
        self.iii.register_function(
            REFRESH_MODELS_ID,
            RegisterFunction::new_async(move |_request: RefreshModelsRequest| {
                let provider = provider.clone();
                async move {
                    // Check again reads the quota again too, in the background.
                    provider.read_quota(QUOTA_MIN_AGE);
                    provider.refresh().await;
                    let count = lock(&provider.models).len() + 1;
                    Ok::<_, Error>(RefreshResponse { count })
                }
            })
            .description(format!(
                "Re-list {DISPLAY_NAME} models and re-declare them to llm-router."
            )),
        );
        self.redeclare();
    }

    /// Re-lists models with the current binary and re-registers; shares the rebind loop, so it never races it.
    pub async fn refresh(self: &Arc<Self>) {
        self.rebind_and_declare().await;
    }

    /// [`Self::refresh`] without waiting: the loop runs on its own task.
    pub fn redeclare(self: &Arc<Self>) {
        drop(self.rebind_and_declare());
    }

    pub async fn status(self: &Arc<Self>) -> Status {
        self.read_quota(QUOTA_MAX_AGE);
        let probe = self.agent.probe().await;
        let quota = lock(&self.quota)
            .reading
            .clone()
            .filter(|reading| reading.bin == probe.binary.path);
        let listing = lock(&self.listing).clone();
        let last_turn_error = lock(&self.last_turn_error).clone();
        let failed = listing.as_ref().filter(|listing| !listing.ok);
        let current = |outcome: &&Outcome| outcome.bin == probe.binary.path;
        Status {
            host: host(),
            signed_in: match probe.binary.error {
                Some(_) => None,
                None => signed_in(
                    listing.as_ref().filter(current),
                    last_turn_error.as_ref().filter(current),
                ),
            },
            binary: probe.binary,
            credentials: probe.credentials,
            models: ModelsStatus {
                count: lock(&self.models).len() + 1,
                listed_at: listing.as_ref().map(|listing| listing.at),
                error: failed.and_then(|listing| listing.message.clone()),
                error_kind: failed.and_then(|listing| listing.kind),
            },
            registered: self.registered.load(Ordering::SeqCst),
            last_turn_error: last_turn_error.map(|error| TurnError {
                kind: error.kind,
                message: error.message,
                at: error.at,
            }),
            login: probe.login,
            quota,
        }
    }

    /// What agy is and where it is, for the account it is signed in with.
    pub fn agent(&self) -> &Antigravity {
        &self.agent
    }

    /// What `bin` last proved about its sign-in, for one that can't be asked.
    pub fn proof(&self, bin: &str) -> Option<bool> {
        let current = |outcome: &Mutex<Option<Outcome>>| {
            lock(outcome).clone().filter(|outcome| outcome.bin == bin)
        };
        signed_in(
            current(&self.listing).as_ref(),
            current(&self.last_turn_error).as_ref(),
        )
    }

    /// The current binary's quota, for the account's usage: the reading
    /// `status` shows, read again first when it is a minute old.
    pub async fn quota(self: &Arc<Self>) -> Option<QuotaReading> {
        if let Some(running) = self.read_quota(QUOTA_MIN_AGE) {
            running.await;
        }
        let bin = self.agent.binary().path;
        lock(&self.quota)
            .reading
            .clone()
            .filter(|reading| reading.bin == bin)
    }

    /// agy is signed in as somebody else now, or as nobody: the quota read
    /// for the account before is nobody's.
    pub fn forget_quota(&self) {
        let mut quota = lock(&self.quota);
        if let Some(task) = quota.task.take() {
            task.abort();
        }
        quota.running = None;
        quota.reading = None;
        quota.account += 1;
    }

    /// Reads the quota in the background, unless a read is in flight or the
    /// current binary's last reading is younger than `max_age`. A failed
    /// reading holds off only `status` (agy may be signed in since). Answers
    /// the read in flight, to wait for.
    fn read_quota(self: &Arc<Self>, max_age: Duration) -> Option<Shared<BoxFuture<'static, ()>>> {
        let bin = self.agent.binary().path;
        let mut quota = lock(&self.quota);
        let fresh = quota.reading.as_ref().is_some_and(|reading| {
            reading.bin == bin
                && (reading.error.is_none() || max_age == QUOTA_MAX_AGE)
                && now_ms() - reading.read_at_ms < max_age.as_millis() as i64
        });
        if quota.task.as_ref().is_some_and(|task| !task.is_finished()) {
            return quota.running.clone();
        }
        // Checked under the lock close() takes: a read started after it would outlive the worker.
        if fresh || self.closed() {
            return None;
        }
        let provider = self.clone();
        let account = quota.account;
        let task = tokio::spawn(async move {
            let (groups, error) = match provider.agent.usage(&bin).await {
                Ok(groups) => (groups, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            let mut quota = lock(&provider.quota);
            if quota.account != account {
                return;
            }
            quota.reading = Some(QuotaReading {
                read_at_ms: now_ms(),
                bin,
                groups,
                error_kind: error.as_ref().map(|error| error.kind),
                error: error.map(|error| error.message),
            });
        });
        quota.task = Some(task.abort_handle());
        let running = async move {
            let _ = task.await;
        }
        .boxed()
        .shared();
        quota.running = Some(running.clone());
        Some(running)
    }

    /// Aborts every turn and the registration loop, then waits briefly for the turns to report.
    pub async fn close(&self) {
        self.shutdown.send_replace(true);
        if let Some(task) = &lock(&self.rebind).task {
            task.abort();
        }
        if let Some(task) = &lock(&self.quota).task {
            task.abort();
        }
        let mut active = self.active.subscribe();
        let _ = tokio::time::timeout(SHUTDOWN_SETTLE, active.wait_for(|count| *count == 0)).await;
    }

    fn closed(&self) -> bool {
        *self.shutdown.borrow()
    }

    /// One registration attempt: list the models, declare them, keep the token.
    async fn declare_once(&self) -> Result<(), String> {
        let bin = self.agent.binary().path;
        match self.agent.list_models(&bin).await {
            Ok(models) => {
                let mut known = lock(&self.models);
                if *known != models {
                    // The router holds the old catalog until the register below returns.
                    self.registered.store(false, Ordering::SeqCst);
                    *known = models;
                }
                *lock(&self.listing) = Some(Outcome::ok(bin));
            }
            Err(error) => {
                let known = lock(&self.models).len();
                tracing::warn!(
                    "{PROVIDER_ID}: model listing failed, keeping {known} known models: {}",
                    error.message
                );
                *lock(&self.listing) = Some(Outcome::failed(bin, error.message, error.kind));
            }
        }
        let declared = declaration(&lock(&self.models));
        let mut payload = serde_json::to_value(declared).map_err(|error| error.to_string())?;
        if let Some(token) = self.load_token().await? {
            payload["token"] = json!(token);
        }
        let response = register(&self.iii, payload)
            .await
            .map_err(|error| error.to_string())?;
        let issued = response
            .get("registration_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .ok_or("router::provider::register returned no registration_token")?
            .to_string();
        // The router is bound to `issued` now: keep it before persisting, or a failed write locks the id out.
        let persisted = {
            let mut cache = lock(&self.token);
            cache.token = Some(issued.clone());
            cache.persisted.clone()
        };
        if persisted.as_deref() != Some(issued.as_str()) {
            let payload = json!({ "scope": token_scope(), "key": TOKEN_KEY, "value": issued });
            call(&self.iii, "state::set", payload)
                .await
                .map_err(|error| error.to_string())?;
            lock(&self.token).persisted = Some(issued);
        }
        self.registered.store(true, Ordering::SeqCst);
        let count = lock(&self.models).len() + 1;
        tracing::info!("{PROVIDER_ID}: registered with llm-router ({count} models)");
        Ok(())
    }

    async fn load_token(&self) -> Result<Option<String>, String> {
        {
            let cache = lock(&self.token);
            if cache.loaded {
                return Ok(cache.token.clone());
            }
        }
        let payload = json!({ "scope": token_scope(), "key": TOKEN_KEY });
        let value = call(&self.iii, "state::get", payload)
            .await
            .map_err(|error| error.to_string())?;
        let token = value
            .as_str()
            .filter(|token| !token.is_empty())
            .map(String::from);
        let mut cache = lock(&self.token);
        cache.token = token.clone();
        cache.persisted = token.clone();
        cache.loaded = true;
        Ok(token)
    }

    /// Starts the registration loop, or asks the running one to go round once
    /// more. Resolves when the loop ends; dropping the future leaves it running.
    fn rebind_and_declare(self: &Arc<Self>) -> Shared<BoxFuture<'static, ()>> {
        let mut rebind = lock(&self.rebind);
        rebind.requested = true;
        if let Some(running) = &rebind.running {
            return running.clone();
        }
        let provider = self.clone();
        let task = tokio::spawn(async move { provider.rebind_loop().await });
        rebind.task = Some(task.abort_handle());
        let running = async move {
            let _ = task.await;
        }
        .boxed()
        .shared();
        rebind.running = Some(running.clone());
        running
    }

    async fn rebind_loop(&self) {
        loop {
            {
                let mut rebind = lock(&self.rebind);
                if !rebind.requested || self.closed() {
                    rebind.running = None;
                    return;
                }
                rebind.requested = false;
            }
            let mut delay = Duration::from_millis(500);
            while !self.closed() {
                match self.declare_once().await {
                    Ok(()) => break,
                    Err(error) => {
                        self.registered.store(false, Ordering::SeqCst);
                        tracing::warn!(
                            "{PROVIDER_ID}: registration failed, retrying in {}ms: {error}",
                            delay.as_millis()
                        );
                    }
                }
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(10));
            }
        }
    }

    async fn stream(
        self: Arc<Self>,
        input: ProviderStreamInput,
    ) -> Result<ProviderStreamOutput, Error> {
        let sink = open_sink(&self.iii, &input.writer_ref).await?;
        self.stream_to(input, sink).await;
        Ok(ProviderStreamOutput { ok: true })
    }

    /// `provider::antigravity::stream` on a sink already open (`writer_ref`
    /// is not read): the tests' way in, with a sink of their own.
    pub async fn stream_to(self: &Arc<Self>, input: ProviderStreamInput, sink: Arc<dyn FrameSink>) {
        // Router abort: `request_id` is the `resolution_key` it sent on every stream attempt.
        let abort = input
            .resolution_key
            .as_deref()
            .map(|key| self.hold_abort(key));
        let (cancel_tx, cancel) = watch::channel(false);
        let cancel_tx = Arc::new(cancel_tx);
        let frames = Mutex::new(Frames::new(
            sink.clone(),
            &input.model,
            PROVIDER_ID,
            cancel_tx.clone(),
        ));
        // The SDK opens the channel on the first message: send one before anything slow.
        lock(&frames).ping();
        let _active = ActiveStream::start(&self.active);
        let mut aborted = abort.as_ref().map(|hold| hold.aborted.clone());
        let mut shutdown = self.shutdown.subscribe();
        // What cancelled the turn decides how it ends, whatever happens after.
        let by_shutdown = AtomicBool::new(false);
        let background = async {
            let cancel_on = async {
                tokio::select! {
                    _ = async {
                        match aborted.as_mut() {
                            Some(aborted) => fired(aborted).await,
                            None => std::future::pending().await,
                        }
                    } => {}
                    _ = fired(&mut shutdown) => by_shutdown.store(true, Ordering::SeqCst),
                    // shortcut: iii-sdk's OutputStream has no close event, so a gone
                    // router shows here only once a write failed (at worst the next
                    // ping); watch the stream's close if the SDK ever exposes it.
                    _ = async {
                        let mut poll = tokio::time::interval(SINK_POLL);
                        while !sink.is_closed() {
                            poll.tick().await;
                        }
                    } => {}
                }
                cancel_tx.send_replace(true);
            };
            let ping = async {
                let start = tokio::time::Instant::now() + PING_INTERVAL;
                let mut ticks = tokio::time::interval_at(start, PING_INTERVAL);
                loop {
                    ticks.tick().await;
                    lock(&frames).ping();
                }
            };
            tokio::join!(cancel_on, ping);
        };
        tokio::select! {
            _ = self.turn(input, &frames, cancel, &by_shutdown) => {}
            _ = background => {}
        }
        sink.close();
    }

    /// The attempt's hold on the abort entry of `key`, released on drop.
    fn hold_abort(&self, key: &str) -> AbortHold<'_> {
        let mut holds = lock(&self.abort_holds);
        *holds.entry(key.to_string()).or_default() += 1;
        AbortHold {
            provider: self,
            key: key.to_string(),
            aborted: self.aborts.watch(key),
        }
    }

    async fn turn(
        self: &Arc<Self>,
        input: ProviderStreamInput,
        frames: &Mutex<Frames>,
        cancel: watch::Receiver<bool>,
        by_shutdown: &AtomicBool,
    ) {
        if self.closed() {
            lock(frames).error(&shutting_down(), ErrorKind::Transient, None);
            return;
        }
        if let Err(refused) = refuse_local_only(input.local_only) {
            lock(frames).error(&refused, ErrorKind::Permanent, None);
            return;
        }
        let tools: Vec<AgentFunction> = input
            .tools
            .unwrap_or_default()
            .into_iter()
            .filter(|tool| !tool.name.is_empty())
            .collect();
        let system_prompt = [
            Some(host_instructions(!tools.is_empty())),
            input.system_prompt.map(|prompt| prompt.trim().to_string()),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
        let model = upstream_model(&input.model);
        let options = TurnOptions {
            model: model.clone(),
            effort: input.thinking_level.map(|level| effort_name(level).into()),
            system_prompt,
            prompt: render_prompt(&input.messages),
            tools,
            cancel,
        };
        let mut calls = 0usize;
        let mut attempts: Vec<String> = Vec::new();
        let bin = self.agent.binary().path;
        let result = self
            .agent
            .run(&bin, options, &mut |event| {
                let mut frames = lock(frames);
                match event {
                    TurnEvent::Text(delta) => frames.text(&delta),
                    TurnEvent::Thinking(delta) => frames.thinking(&delta),
                    TurnEvent::Call { name, args } => {
                        calls += 1;
                        let id = format!("call_{}", uuid::Uuid::new_v4());
                        frames.function_call(&id, &name, args);
                    }
                    TurnEvent::ToolAttempt(name) => {
                        if !attempts.contains(&name) {
                            attempts.push(name);
                        }
                        // The blocked attempt ends an agent step: the next step's text is a new block.
                        frames.end_block();
                    }
                }
            })
            .await;
        let mut frames = lock(frames);
        if !attempts.is_empty() {
            frames.warn(format!(
                "{DISPLAY_NAME} built-in tools were blocked: {}",
                attempts.join(", ")
            ));
        }
        match result {
            Ok(TurnResult::Ok { usage, truncated }) => {
                *lock(&self.last_turn_error) = None;
                let stop_reason = if calls > 0 {
                    StopReason::FunctionCall
                } else if truncated {
                    StopReason::Length
                } else {
                    StopReason::End
                };
                frames.finish(stop_reason, usage);
            }
            // A shutdown is not the user's cancel: report it as retryable, not as an aborted turn.
            Ok(TurnResult::Aborted) if by_shutdown.load(Ordering::SeqCst) => {
                frames.error(&shutting_down(), ErrorKind::Transient, None);
            }
            Ok(TurnResult::Aborted) => frames.finish(StopReason::Aborted, None),
            Ok(TurnResult::Failed { message, kind }) => {
                *lock(&self.last_turn_error) = Some(Outcome::failed(bin, message.clone(), kind));
                frames.error(&message, kind, None);
            }
            // rate_limited with usage_limit: the router does not retry it against the wall.
            Ok(TurnResult::UsageLimit { message }) => {
                let (message, details) = {
                    let quota = lock(&self.quota);
                    let groups = quota
                        .reading
                        .as_ref()
                        .filter(|reading| reading.bin == bin)
                        .map_or(&[][..], |reading| &reading.groups);
                    usage_limit_error(&model, &message, groups, now_ms())
                };
                let kind = ErrorKind::RateLimited;
                *lock(&self.last_turn_error) = Some(Outcome::failed(bin, message.clone(), kind));
                frames.error(&message, kind, Some(details));
                self.read_quota(QUOTA_MIN_AGE);
            }
            Err(message) => {
                let kind = ErrorKind::Transient;
                *lock(&self.last_turn_error) = Some(Outcome::failed(bin, message.clone(), kind));
                frames.error(&message, kind, None);
            }
        }
    }
}

/// One stream attempt registered for router abort. The router keeps
/// `resolution_key` across attempts, so a retry can overlap the attempt it
/// replaces: the key's entry is removed only when its last attempt ends.
struct AbortHold<'a> {
    provider: &'a Provider,
    key: String,
    aborted: watch::Receiver<bool>,
}

impl Drop for AbortHold<'_> {
    fn drop(&mut self) {
        let mut holds = lock(&self.provider.abort_holds);
        if let Some(count) = holds.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                holds.remove(&self.key);
                self.provider.aborts.remove(&self.key);
            }
        }
    }
}

/// Counts a stream in flight for as long as it lives.
struct ActiveStream<'a>(&'a watch::Sender<usize>);

impl<'a> ActiveStream<'a> {
    fn start(active: &'a watch::Sender<usize>) -> Self {
        active.send_modify(|count| *count += 1);
        Self(active)
    }
}

impl Drop for ActiveStream<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

fn bad_stream_input(error: serde_json::Error) -> Error {
    Error::Remote {
        code: "provider/invalid_request".into(),
        message: format!("bad provider input: {error}"),
        stacktrace: None,
    }
}

fn shutting_down() -> String {
    format!("{PROVIDER_ID} provider is shutting down")
}

fn token_scope() -> String {
    format!("provider-{PROVIDER_ID}")
}

/// The router's thinking level as agy's effort name.
pub fn effort_name(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "off",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
    }
}

/// Sign-in state without asking the agent: a model listing that worked means
/// signed in, an auth failure of the listing or of a newer turn means signed
/// out, anything else is unknown.
pub fn signed_in(listing: Option<&Outcome>, last_turn_error: Option<&Outcome>) -> Option<bool> {
    let listed_at = listing.map_or(0, |listing| listing.at);
    if let Some(error) = last_turn_error
        && error.kind == Some(ErrorKind::AuthExpired)
        && error.at >= listed_at
    {
        return Some(false);
    }
    match listing {
        Some(listing) if listing.ok => Some(true),
        Some(listing) if listing.kind == Some(ErrorKind::AuthExpired) => Some(false),
        _ => None,
    }
}

/// Router declaration with a static catalog: the router stores `models` on every register.
pub fn declaration(models: &[AgentModel]) -> ProviderDeclaration {
    ProviderDeclaration {
        id: PROVIDER_ID.into(),
        display_name: Some(DISPLAY_NAME.into()),
        credential_env_var: None,
        defaults: Some(ProviderDefaults {
            api_url: None,
            max_tokens: Some(MAX_OUTPUT_TOKENS),
            extra: BTreeMap::new(),
        }),
        config_schema: None,
        supports_model_listing: Some(false),
        supports_voice_listing: None,
        models: Some(catalog_models(models)),
        worker_id: Some(WORKER_ID.into()),
        icon_svg: Some(ICON_SVG.into()),
        default_models: Some(vec![format!("{PROVIDER_ID}/{DEFAULT_MODEL}")]),
        default_thinking_level: None,
        context_overflow_hint: None,
        // agy owns its login; there is no key for the router to hold.
        credential_optional: Some(true),
        // Signed in to an account service, whatever `api_url` says.
        locality: Some(ProviderLocality::Remote),
    }
}

/// `default` first, then agy's families.
pub fn catalog_models(models: &[AgentModel]) -> Vec<Model> {
    let default_label = format!("{DISPLAY_NAME}: default model");
    let mut catalog = vec![catalog_entry(
        DEFAULT_MODEL,
        &default_label,
        &default_model(),
    )];
    catalog.extend(
        models
            .iter()
            .filter(|model| model.id != DEFAULT_MODEL)
            .map(|model| catalog_entry(&model.id, &model.label, model)),
    );
    catalog
}

fn catalog_entry(id: &str, label: &str, model: &AgentModel) -> Model {
    let context_window = model.context_window.unwrap_or(CONTEXT_WINDOW);
    let thinking = !model.efforts.is_empty();
    Model {
        id: format!("{PROVIDER_ID}/{id}"),
        provider: PROVIDER_ID.into(),
        display_name: Some(label.into()),
        context_window,
        max_output_tokens: MAX_OUTPUT_TOKENS,
        // The agent's own prompt rides along on every call, unseen by the caller's token budget.
        input_limit: Some(
            context_window.saturating_sub(MAX_OUTPUT_TOKENS + PROMPT_OVERHEAD_TOKENS),
        ),
        // The console's effort picker reads these; the chosen thinking_level picks the agent's variant.
        supports_thinking: Some(thinking),
        supports_xhigh: thinking.then(|| model.efforts.iter().any(|effort| effort == "xhigh")),
        supports_thinking_off: thinking.then_some(false),
        reasoning_efforts: thinking.then(|| {
            model
                .efforts
                .iter()
                .map(|effort| ReasoningEffort {
                    effort: effort.clone(),
                    description: None,
                })
                .collect()
        }),
        supports_tools: Some(true), // native: the functions are tools of a stub MCP server
        supports_vision: Some(model.vision), // images go to the agent as ACP image blocks
        supports_cache: Some(false),
        supports_structured_output: Some(false),
        thinking_budgets: None,
        pricing: None,
        speeds: None,
        inputs: None,
        speech: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(ok: bool, at: i64, kind: Option<ErrorKind>) -> Outcome {
        Outcome {
            bin: "agy".into(),
            ok,
            at,
            message: None,
            kind,
        }
    }

    #[test]
    fn signed_in_a_newer_auth_failure_of_a_turn_wins_over_an_older_good_listing() {
        let auth = Some(ErrorKind::AuthExpired);
        assert_eq!(
            signed_in(
                Some(&outcome(true, 1, None)),
                Some(&outcome(false, 2, auth))
            ),
            Some(false)
        );
        assert_eq!(
            signed_in(
                Some(&outcome(true, 3, None)),
                Some(&outcome(false, 2, auth))
            ),
            Some(true)
        );
        let permanent = outcome(false, 1, Some(ErrorKind::Permanent));
        assert_eq!(signed_in(Some(&permanent), None), None);
        assert_eq!(signed_in(None, None), None);
    }
}
