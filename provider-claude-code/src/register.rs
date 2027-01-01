//! Boot wiring: function surface, the router::on-ready observer, and the
//! declare-with-backoff loop (spec § Registration lifecycle).
use crate::accounts::{AccountSource, TmuxAccounts};
use crate::config::{DEFAULT_API_URL, DEFAULT_MAX_TOKENS};
use crate::discovery::{make_refresh_models, refresh_models, refresh_models_periodically};
use crate::errors::{invalid_request, invalid_request_from_serde};
use crate::install::{InstallRequest, InstallStatus, Installer};
use crate::stream_fn::make_stream;
use crate::surface;
use crate::{PROVIDER_ID, auth, router_client, state};
use iii_sdk::errors::Error;
use iii_sdk::{Call, CallAction, CallRequest, IIIClient, Match, Observer, RegisterFunction};
use llm_router::provider_scaffold::aborts::{StreamAborts, make_abort};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::registration::typed_async_with_bad_request;
use llm_router::provider_scaffold::router_client::observe_router_ready;
use llm_router::types::model::ThinkingLevel;
use llm_router::types::router::{
    PROMPT_CACHE_TTL_KEY, ProviderDeclaration, ProviderDefaults, ProviderLocality,
    ProviderReadyAck, RouterReadyEvent,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

pub fn declaration() -> ProviderDeclaration {
    ProviderDeclaration {
        id: PROVIDER_ID.into(),
        // "Claude", not "Claude Code": in the Chat, Claude Code is a harness
        // (the agent loop that runs a conversation), and this provider only
        // serves Claude models on the subscription's sign-in.
        display_name: Some("Claude Code".into()),
        // OAuth-only: credentials come from the auth-credentials vault (or the
        // ~/.claude/.credentials.json dev fallback), never from a router-config
        // api_key or an env var. API keys belong on provider-anthropic.
        credential_env_var: None,
        defaults: Some(ProviderDefaults {
            api_url: Some(DEFAULT_API_URL.into()),
            max_tokens: Some(DEFAULT_MAX_TOKENS),
            extra: crate::wire::cache::conversation_ttl_ms()
                .map(|ttl| (PROMPT_CACHE_TTL_KEY.to_string(), ttl.into()))
                .into_iter()
                .collect(),
        }),
        config_schema: None, // the router's default {api_url, max_tokens}
        // The authenticated /v1/models endpoint is reconciled after
        // registration and periodically while the worker is running; a curated
        // fallback covers an OAuth-rejected models endpoint.
        supports_model_listing: Some(true),
        supports_voice_listing: None,
        // Starting point for callers that name no model. The router ranks
        // by variant in this order (Sonnet, then Opus, then Fable, then
        // Haiku), then the newest version within the variant.
        default_models: Some(vec![
            "claude-code/claude-sonnet-5-5".into(),
            "claude-code/claude-sonnet-5".into(),
            "claude-code/claude-sonnet-4-6".into(),
            "claude-code/claude-opus-5-5".into(),
            "claude-code/claude-opus-5".into(),
            "claude-code/claude-fable-5-1".into(),
            "claude-code/claude-haiku-5-5".into(),
            "claude-code/claude-haiku-4-5".into(),
        ]),
        default_thinking_level: Some(ThinkingLevel::Minimal),
        context_overflow_hint: None,
        credential_optional: None,
        // Signed in to an account service, whatever `api_url` says.
        locality: Some(ProviderLocality::Remote),
        models: None,
        // Self-reported; availability mapping only, never authorization.
        worker_id: Some("provider-claude-code".into()),
        // The mark the console paints beside this provider's models; the
        // router carries it verbatim in `router::provider::list`.
        icon_svg: Some(
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.svg")).into(),
        ),
    }
}

/// Serializes one provider's registration attempts. Boot and
/// `router::on-ready` both declare; on a first boot, unserialized, both carry
/// no token and the router rejects whichever binds second.
pub type DeclareLock = Arc<tokio::sync::Mutex<()>>;

/// One registration attempt: declare (with the persisted token when present)
/// and persist the token the router returns.
pub async fn declare_once(iii: &IIIClient, lock: &DeclareLock) -> Result<(), Error> {
    let _serialized = lock.lock().await;
    let token = state::load_token(iii).await;
    let mut payload = serde_json::to_value(declaration()).expect("serializable declaration");
    if let Some(t) = &token {
        payload["token"] = json!(t);
    }
    let resp = router_client::register(iii, payload).await?;
    if let Some(t) = resp.get("registration_token").and_then(Value::as_str)
        && token.as_deref() != Some(t)
    {
        persist_registration_token(iii, t).await?;
    }
    Ok(())
}

async fn persist_registration_token(iii: &IIIClient, token: &str) -> Result<(), Error> {
    let mut delay = Duration::from_millis(200);
    for attempt in 0..5 {
        match state::store_token(iii, token).await {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 4 => {
                eprintln!(
                    "[provider-claude-code] store registration_token failed ({e}); retrying in {delay:?}"
                );
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(2));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("persist_registration_token loop always returns");
}

/// Retry until acknowledged: covers provider-before-router boot order.
/// A token mismatch also lands here — it never resolves on its own and
/// needs the operator to clear the binding (logged every attempt).
pub async fn declare_with_backoff(iii: IIIClient, lock: DeclareLock) {
    let mut delay = Duration::from_millis(500);
    loop {
        match declare_once(&iii, &lock).await {
            Ok(()) => {
                println!("[provider-claude-code] registered with llm-router");
                return;
            }
            Err(e) => {
                eprintln!("[provider-claude-code] register failed ({e}); retrying in {delay:?}");
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

/// Register, seed the vault from `~/.claude/.credentials.json` if it has no
/// credential yet (best-effort, read-only), then populate the catalog from the
/// live API. The declaration carries no models, so the slice is empty until
/// this refresh lands; failures are logged and left to the next refresh.
/// While an account source (tmux) holds the accounts, the vault is neither
/// read nor written, so there is no import (D140).
pub async fn declare_and_refresh(
    iii: IIIClient,
    http: reqwest::Client,
    lock: DeclareLock,
    accounts: Arc<dyn AccountSource>,
) {
    declare_with_backoff(iii.clone(), lock).await;
    // Only a confirmed absence imports: a listing that could not be read
    // (after its retries) may hide a tmux that holds the accounts.
    match accounts.holds_accounts().await {
        Ok(false) => auth::import_claude_home_if_absent(&iii).await,
        Ok(true) => {}
        Err(error) => eprintln!(
            "[provider-claude-code] could not tell whether the tmux worker holds the Claude Code \
             accounts ({error}); skipping the ~/.claude import"
        ),
    }
    match refresh_models(&iii, &http, accounts.as_ref()).await {
        Ok(count) => println!("[provider-claude-code] catalog refreshed: {count} models"),
        Err(e) => eprintln!(
            "[provider-claude-code] post-register refresh failed ({e}); keeping last known catalog"
        ),
    }
}

/// Upstream read-silence bound, overridable via `PROVIDER_READ_TIMEOUT_SECS`:
/// a fixed 120s cap must not undercut router idle/stream budgets deliberately
/// raised for slow endpoints.
fn read_timeout() -> Duration {
    std::env::var("PROVIDER_READ_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(120))
}

pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
    // Shared per-process cache for the registration token and the resolve
    // response (see llm_router::provider_scaffold::cache). Invalidated on
    // router::on-ready — a restarted router may carry new config and reissues
    // declare/refresh anyway — and on upstream auth errors (stream_fn).
    let cache = ScaffoldCache::new();
    let declare_lock = DeclareLock::default();
    // Streaming uses no total timeout (the router owns stream budgets), but
    // reads are silence-bounded: a stalled upstream otherwise pings the router
    // past its idle guard until the engine kills the call at stream_timeout.
    // Healthy streams emit SSE pings, so prolonged socket silence means a dead
    // connection.
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(read_timeout())
        .build()
        .expect("reqwest client");

    // request_id → live upstream cancel, shared by stream (registers) and
    // abort (signals) — see llm_router::provider_scaffold::aborts.
    let aborts = StreamAborts::new();
    // Every token comes through here: the tmux worker's accounts when it
    // runs, else the vault / ~/.claude path (D30, D140).
    let accounts: Arc<dyn AccountSource> = Arc::new(TmuxAccounts::new(iii.clone()));

    iii.register_function(
        surface::STREAM_ID,
        llm_router::provider_scaffold::registration::typed_async_with_inputs(
            make_stream(
                iii.clone(),
                http.clone(),
                cache.clone(),
                aborts.clone(),
                accounts.clone(),
            ),
            invalid_request_from_serde,
            invalid_request_from_serde,
            &[],
        )
        .description(surface::STREAM_DESC)
        .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::ABORT_ID,
        typed_async_with_bad_request(make_abort(aborts), invalid_request_from_serde)
            .description(surface::ABORT_DESC)
            .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::REFRESH_MODELS_ID,
        RegisterFunction::new_async(make_refresh_models(
            iii.clone(),
            http.clone(),
            accounts.clone(),
        ))
        .description(surface::REFRESH_MODELS_DESC)
        .metadata(json!({ "internal": true })),
    );

    // Re-declare whenever the router starts: this handler is the target of
    // the worker's observer of router::on-ready (observed below).
    {
        let iii_ready = iii.clone();
        let http_ready = http.clone();
        let lock_ready = declare_lock.clone();
        let cache_ready = cache.clone();
        let accounts_ready = accounts.clone();
        iii.register_function(
            surface::ON_ROUTER_READY_ID,
            RegisterFunction::new_async(move |_event: RouterReadyEvent| {
                let (iii, http, lock, accounts) = (
                    iii_ready.clone(),
                    http_ready.clone(),
                    lock_ready.clone(),
                    accounts_ready.clone(),
                );
                cache_ready.invalidate();
                async move {
                    tokio::spawn(declare_and_refresh(iii, http, lock, accounts));
                    Ok::<_, Error>(ProviderReadyAck { ok: true })
                }
            })
            .description(surface::ON_ROUTER_READY_DESC)
            .metadata(json!({ "internal": true })),
        );
    }

    // Exact prompt token count behind router::count_tokens, authenticated
    // with the same OAuth credential path as stream.
    {
        let (iii_count, http_count, cache_count, accounts_count) =
            (iii.clone(), http.clone(), cache.clone(), accounts.clone());
        iii.register_function(
            surface::COUNT_TOKENS_ID,
            llm_router::provider_scaffold::registration::typed_async_with_inputs(
                move |req: crate::count_tokens::CountTokensRequest| {
                    let (iii, http, cache, accounts) = (
                        iii_count.clone(),
                        http_count.clone(),
                        cache_count.clone(),
                        accounts_count.clone(),
                    );
                    async move {
                        crate::count_tokens::handle(&iii, &http, &cache, accounts.as_ref(), req)
                            .await
                    }
                },
                |e: serde_json::Error| invalid_request(format!("bad CountTokensRequest: {e}")),
                |e: serde_json::Error| invalid_request(format!("bad CountTokensRequest: {e}")),
                &[],
            )
            .description(surface::COUNT_TOKENS_DESC)
            .metadata(json!({ "internal": true })),
        );
    }
    // The observer outlives router restarts: it waits `pending` while
    // llm-router is down, and every router start's ready event reaches it.
    iii.register_function(
        surface::AUTH_STATUS_ID,
        RegisterFunction::new_async(|_: crate::profile::AuthStatusRequest| async move {
            Ok::<_, Error>(crate::profile::read_status())
        })
        .description(surface::AUTH_STATUS_DESC)
        .metadata(json!({ "internal": true })),
    );
    observe_router_ready(&iii, surface::ON_ROUTER_READY_ID);

    // Boot declare, off the boot path (a missing router must not block boot).
    tokio::spawn(declare_and_refresh(
        iii.clone(),
        http.clone(),
        declare_lock,
        accounts.clone(),
    ));
    tokio::spawn(refresh_models_periodically(iii, http, accounts));
    Ok(())
}

/// Installing the Claude Code CLI, from the person's apps.
pub fn register_install(iii: &IIIClient, installer: Installer) {
    let installer = Arc::new(installer);
    let (status, current) = (installer.clone(), installer.clone());
    let mut changes = installer.changes();
    iii.register_function(
        surface::INSTALL_ID,
        RegisterFunction::new_async(move |_: InstallRequest| {
            let installer = installer.clone();
            async move { Ok::<_, Error>(installer.start().await) }
        })
        .description(surface::INSTALL_DESC)
        .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::INSTALL_STATUS_ID,
        RegisterFunction::new_async(move |_: InstallRequest| {
            let status = status.status();
            async move { Ok::<_, Error>(status) }
        })
        .description(surface::INSTALL_STATUS_DESC)
        .metadata(json!({ "internal": true })),
    );

    let client = iii.clone();
    iii.on_observer_added_for(surface::INSTALL_ON_CHANGED_ID, move |observer: Observer| {
        let (iii, installer) = (client.clone(), current.clone());
        async move {
            // The observer is active only once this hook returned, so a task
            // waits for that.
            tokio::spawn(async move {
                if observer.accepted().await.is_ok() {
                    let for_observer = json!({ "for_observer": observer.id() });
                    tell_install(&iii, &installer.status(), for_observer).await;
                }
            });
            Ok(())
        }
    });
    iii.on_observation_match_for(
        surface::INSTALL_ON_CHANGED_ID,
        Match::predicate(|observer, call| wants(observer.id(), call)),
    );
    iii.register_function(
        surface::INSTALL_ON_CHANGED_ID,
        RegisterFunction::new(|status: InstallStatus| Ok::<_, Error>(status))
            .description(surface::INSTALL_ON_CHANGED_DESC)
            .private()
            .metadata(json!({ "internal": true })),
    );
    let iii = iii.clone();
    tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            let status = changes.borrow_and_update().clone();
            tell_install(&iii, &status, Value::Null).await;
        }
    });
}

/// Calls `provider::claude-code::install::on-changed`, for its observers.
async fn tell_install(iii: &IIIClient, status: &InstallStatus, metadata: Value) {
    let request = CallRequest::new(surface::INSTALL_ON_CHANGED_ID, json!(status))
        .metadata(metadata)
        .action(CallAction::Void);
    if let Err(error) = iii.call(request).await {
        tracing::debug!(%error, "provider::claude-code::install::on-changed call failed");
    }
}

/// A call whose metadata names an observer (`for_observer`) goes to it alone,
/// every other call to every observer.
fn wants(observer_id: &str, call: &Call) -> bool {
    call.metadata
        .as_ref()
        .and_then(|metadata| metadata["for_observer"].as_str())
        .is_none_or(|id| id == observer_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OAuth-only: no credential env var (contrast provider-anthropic, which
    /// sets ANTHROPIC_API_KEY). API keys are rejected in config.rs.
    #[test]
    fn declaration_is_oauth_only() {
        assert!(declaration().credential_env_var.is_none());
        assert_eq!(declaration().supports_model_listing, Some(true));
        assert!(declaration().models.is_none());
    }

    #[test]
    fn the_status_for_a_new_observer_goes_to_it_alone() {
        let change = Call::default();
        assert!(wants("new", &change) && wants("other", &change));
        let for_new = Call {
            metadata: Some(json!({ "for_observer": "new" })),
            ..Call::default()
        };
        assert!(wants("new", &for_new) && !wants("other", &for_new));
    }

    /// An installer that waits for `go`, so that `running` is told before the
    /// end is there. It ends by itself when a failed test took its folder away.
    #[cfg(unix)]
    const HELD: &str = r#"until [ -e go ] || [ ! -d "$PWD" ]; do sleep 0.02; done"#;

    /// The first frame the worker sends that `wanted` takes.
    #[cfg(unix)]
    async fn sent(
        engine: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
        what: &str,
        wanted: impl Fn(&Value) -> bool,
    ) -> Value {
        use futures::StreamExt;

        let frame = async {
            loop {
                let raw = engine.next().await.expect("the worker stays").unwrap();
                match serde_json::from_str(raw.to_text().unwrap_or_default()) {
                    Ok(frame) if wanted(&frame) => return frame,
                    _ => {}
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), frame)
            .await
            .unwrap_or_else(|_| panic!("the worker did not send {what}"))
    }

    /// Against a scripted engine: what the worker registers, and each call of
    /// on-changed it makes.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_observer_is_told_the_status_and_every_observer_each_change() {
        use futures::SinkExt;

        use crate::install::tests::{PUT_CLAUDE, computer};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let script = format!("{HELD}; {PUT_CLAUDE}");
        let (dir, installer) = computer(&script, Duration::from_secs(60));
        register_install(&iii, installer);

        let (tcp, _) = listener.accept().await.unwrap();
        let mut engine = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let text = |v: Value| tokio_tungstenite::tungstenite::Message::Text(v.to_string().into());
        let hello = json!({
            "type": "workerregistered", "worker_id": "install-test",
            "features": ["observe.v1", "observe.v2"],
        });
        engine.send(text(hello)).await.unwrap();

        let on_changed = surface::INSTALL_ON_CHANGED_ID;
        let registration = sent(&mut engine, "the registration of on-changed", |frame| {
            frame["type"] == "registerfunction" && frame["id"] == on_changed
        })
        .await;
        assert_eq!(registration["private"], true, "{registration}");

        let is_call =
            |frame: &Value| frame["type"] == "invokefunction" && frame["function_id"] == on_changed;
        let added = json!({
            "type": "observeradded", "function_id": on_changed, "revision": 1,
            "observer": { "id": "page", "target": "iii::ade::install-test", "filters": {} },
        });
        engine.send(text(added)).await.unwrap();
        let greeting = sent(&mut engine, "the status to a new observer", is_call).await;
        assert_eq!(greeting["metadata"], json!({ "for_observer": "page" }));
        let idle = json!({
            "state": "idle", "started_at_ms": null, "path": null,
            "version": null, "error": null, "log": [],
        });
        assert_eq!(greeting["data"], idle);

        let install = json!({
            "type": "invokefunction", "function_id": surface::INSTALL_ID, "data": {},
        });
        engine.send(text(install)).await.unwrap();
        let running = sent(&mut engine, "running to every observer", is_call).await;
        assert!(running["metadata"].is_null(), "{running}");
        assert_eq!(running["data"]["state"], "running", "{running}");

        std::fs::write(dir.path().join("go"), "").unwrap();
        let ended = sent(&mut engine, "the end to every observer", is_call).await;
        assert!(ended["metadata"].is_null(), "{ended}");
        let succeeded = json!({
            "state": "succeeded", "started_at_ms": null, "path": dir.path().join("claude"),
            "version": "9.9.9 (Claude Code)", "error": null, "log": [],
        });
        assert_eq!(ended["data"], succeeded);

        iii.shutdown_async().await;
    }

    /// The same feed through a real engine, which finds the observers of each
    /// call and carries it to them.
    #[cfg(unix)]
    mod through_an_engine {
        use std::process::{Child, Command, Stdio};
        use std::sync::Mutex;

        use iii_sdk::runtime::WorkerMetadata;
        use iii_sdk::{Capture, InitOptions, Source, register_worker};

        use super::*;
        use crate::install::tests::{PUT_CLAUDE, computer};

        const WAIT: Duration = Duration::from_secs(15);

        struct RealEngine {
            child: Child,
            url: String,
            _dir: tempfile::TempDir,
        }

        impl RealEngine {
            /// `III_ENGINE_BIN` with only its worker manager, on a free port of
            /// 127.0.0.1. `None` when the variable is not set, except in CI,
            /// where a green run must have run the test.
            fn start() -> Option<Self> {
                let Some(binary) = std::env::var_os("III_ENGINE_BIN") else {
                    assert!(
                        std::env::var("CI").as_deref() != Ok("true"),
                        "CI=true and no iii engine: set III_ENGINE_BIN to one"
                    );
                    return None;
                };
                let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let port = free.local_addr().unwrap().port();
                drop(free);
                let dir = tempfile::tempdir().unwrap();
                let config = dir.path().join("engine.yaml");
                let only_workers = format!(
                    "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
                );
                std::fs::write(&config, only_workers).unwrap();
                let child = Command::new(binary)
                    .args(["--no-update-check", "--config"])
                    .arg(&config)
                    .current_dir(dir.path())
                    // It keeps files of its own there.
                    .env("HOME", dir.path())
                    .env("III_TELEMETRY_ENABLED", "false")
                    .env("OTEL_ENABLED", "false")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("III_ENGINE_BIN starts");
                Some(Self {
                    child,
                    url: format!("ws://127.0.0.1:{port}"),
                    _dir: dir,
                })
            }

            /// A worker connection named `name`, once the engine registered it.
            async fn client(&self, name: &str) -> IIIClient {
                let metadata = WorkerMetadata {
                    name: name.into(),
                    ..WorkerMetadata::default()
                };
                let options = InitOptions {
                    metadata: Some(metadata),
                    ..InitOptions::default()
                };
                let iii = register_worker(&self.url, options);
                let registered = iii.wait_until_registered(Duration::from_secs(30)).await;
                registered.expect("registered with the engine");
                iii
            }
        }

        impl Drop for RealEngine {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        /// An observer of on-changed, and every status it received.
        struct Page {
            name: &'static str,
            received: Arc<Mutex<Vec<Value>>>,
        }

        impl Page {
            async fn open(watcher: &IIIClient, name: &'static str) -> Self {
                let received = Arc::new(Mutex::new(Vec::new()));
                let target = format!("install-test::{name}");
                let inbox = received.clone();
                let keep = move |envelope: Value| {
                    inbox.lock().unwrap().push(envelope["output"].clone());
                    Ok::<_, Error>(Value::Null)
                };
                watcher.register_function(&target, RegisterFunction::new(keep));
                let changes = Source::function(surface::INSTALL_ON_CHANGED_ID);
                let observer = watcher.observe(changes.capture([Capture::Output]), &target);
                let ready = tokio::time::timeout(WAIT, observer.ready()).await;
                ready.expect("the observer is added").unwrap();
                Self { name, received }
            }

            /// Waits for as many statuses as `told` has: those, and no more.
            async fn received(&self, told: &[Value]) {
                let all = async {
                    while self.received.lock().unwrap().len() < told.len() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                };
                let _ = tokio::time::timeout(WAIT, all).await;
                assert_eq!(*self.received.lock().unwrap(), told, "page {}", self.name);
            }
        }

        /// Long enough for a delivery that should not happen to show up.
        async fn settle() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn a_new_observer_receives_the_status_alone_and_every_observer_each_change() {
            let Some(engine) = RealEngine::start() else {
                eprintln!("skipped: III_ENGINE_BIN is not set");
                return;
            };
            let worker = engine.client("provider-claude-code").await;
            let script = format!("{HELD}; {PUT_CLAUDE}");
            let (dir, installer) = computer(&script, Duration::from_secs(60));
            register_install(&worker, installer);

            let watcher = engine.client("install-test").await;
            let call = |id: &str, data: Value| watcher.call(CallRequest::new(id, data));
            let on_changed = surface::INSTALL_ON_CHANGED_ID;
            let listed = async {
                let wanted = json!({ "function_id": on_changed });
                while call("engine::functions::info", wanted.clone())
                    .await
                    .is_err()
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            };
            let listed = tokio::time::timeout(WAIT, listed).await;
            listed.expect("the engine lists on-changed");
            let idle = json!({
                "state": "idle", "started_at_ms": null, "path": null,
                "version": null, "error": null, "log": [],
            });
            // Private: a status can only come from this worker.
            let forged = call(on_changed, idle.clone()).await;
            assert!(
                matches!(&forged, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"),
                "{forged:?}"
            );

            // What A and B are told, from the first status to the last.
            let mut told = vec![idle];
            let a = Page::open(&watcher, "A").await;
            a.received(&told).await;
            let b = Page::open(&watcher, "B").await;
            b.received(&told).await;
            settle().await;
            a.received(&told).await;
            b.received(&told).await;

            let running = call(surface::INSTALL_ID, json!({})).await.unwrap();
            assert_eq!(running["state"], "running", "{running}");
            assert!(running["started_at_ms"].is_i64(), "{running}");
            told.push(running);
            a.received(&told).await;
            b.received(&told).await;

            std::fs::write(dir.path().join("go"), "").unwrap();
            let succeeded = json!({
                "state": "succeeded", "started_at_ms": null, "path": dir.path().join("claude"),
                "version": "9.9.9 (Claude Code)", "error": null, "log": [],
            });
            told.push(succeeded.clone());
            a.received(&told).await;
            b.received(&told).await;

            let c = Page::open(&watcher, "C").await;
            c.received(std::slice::from_ref(&succeeded)).await;
            settle().await;
            a.received(&told).await;
            b.received(&told).await;
            c.received(std::slice::from_ref(&succeeded)).await;

            let status = call(surface::INSTALL_STATUS_ID, json!({})).await.unwrap();
            assert_eq!(status, succeeded);

            for client in [watcher, worker] {
                client.shutdown_async().await;
            }
        }
    }
}
