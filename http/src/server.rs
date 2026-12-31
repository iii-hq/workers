//! axum server wiring: binds the listener, assembles the router (catch-all
//! handler + CORS + concurrency limit, under the request timeout), and runs it
//! with graceful shutdown.
//!
//! Ported from the in-engine `iii-http` `RestApiWorker` (`api_core.rs`):
//! `build_cors_layer`, the concurrency limit and
//! the `axum::serve` + `with_graceful_shutdown` task. Routes are dynamic: every
//! request hits `dynamic_handler`, which calls `http::on-request`, whose
//! deliver hook matches routes from the shared [`RouteTable`] at request time,
//! so adding or removing routes needs no router rebuild.
//!
//! ## Hot-swappable layers (Phase A)
//!
//! The CORS / concurrency tower layers are baked into the axum `Router` at
//! build time, so they cannot change per-request. To let them
//! hot-reload on a **same-address** config change without dropping the listener,
//! the router is wrapped in a [`HotRouter`] — a `tower::Service` holding an
//! `Arc<RwLock<Router>>`. Each request clones the current `Router`, injects the
//! shared [`AppState`] extension, and dispatches. Swapping `*router.write()`
//! (via [`rebuild_layers`]) makes the next request use freshly-built layers.
//! This mirrors the engine's `HotRouter` (`hot_router.rs`), with the engine's
//! injected `engine` extension replaced by our `AppState`.
//!
//! ## Address rebind (Phase B)
//!
//! A host/port change rebinds the TCP listener without dropping requests: the
//! NEW address is bound first (a failed bind keeps the old server untouched),
//! the new server is spawned over the SAME [`RouterCell`] + [`AppState`] (so it
//! serves identical routes/layers), and only THEN is the OLD server gracefully
//! shut down (its listener + idle keep-alive connections closed) with a hard
//! abort as a safety net. The currently-running server is tracked in a shared
//! [`ServerControlCell`] so a config-change task can replace it. This mirrors
//! the engine's `spawn_server` / `apply_config` address-change branch.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::{
    Extension, Router,
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
    serve::IncomingStream,
};
use futures::Future;
use iii_sdk::IIIClient;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, RwLock, Semaphore, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tower::Service;
use tower::limit::GlobalConcurrencyLimitLayer;
use tower_http::cors::{Any, CorsLayer};

use crate::config::RestApiConfig;
use crate::configuration::ConfigCell;
use crate::handler::{self, AppState};
use crate::inflight::InFlightRequests;
use crate::routes::RouteTable;

/// Sentinel meaning "any origin" in CORS config.
const ALLOW_ORIGIN_ANY: &str = "*";

/// Grace period after a rebind before the old server task is hard-aborted, as a
/// safety net for a connection that refuses to drain. Graceful shutdown (closing
/// the old listener + idle keep-alive connections) is the primary mechanism;
/// this only bounds how long a stuck connection can pin the old address.
/// Mirrors the engine's `OLD_SERVER_HARD_STOP_GRACE`.
const OLD_SERVER_HARD_STOP_GRACE: Duration = Duration::from_secs(2);

/// Shared, swappable [`Layers`]. Held behind an `RwLock` so a config change
/// can rebuild the layered router (see [`rebuild_layers`]) while the listener
/// keeps running; the [`HotRouter`] reads it per request.
pub type RouterCell = Arc<RwLock<Layers>>;

/// The layered router, and the slots its concurrency limit hands out: one
/// semaphore for every path and both listeners, kept across rebuilds while
/// `concurrency_request_limit` stays the same, so the requests holding or
/// waiting for a slot still count against the limit after a reload.
pub struct Layers {
    pub router: Router,
    limit: usize,
    slots: Arc<Semaphore>,
}

impl Layers {
    pub fn new(snapshot: &RestApiConfig) -> Self {
        let limit = snapshot.concurrency_request_limit;
        let slots = Arc::new(Semaphore::new(limit));
        Self {
            router: build_router(snapshot, slots.clone()),
            limit,
            slots,
        }
    }
}

/// Control handle for the CURRENTLY-running server task: its graceful-shutdown
/// sender, its abort handle (safety-net hard stop), the bound address, and the
/// task join handle. A host/port rebind (see
/// [`crate::configuration::on_config_change`]) spawns a new server, swaps this
/// into the shared [`ServerControlCell`], and gracefully stops the old one.
pub struct ServerControl {
    pub graceful: oneshot::Sender<()>,
    pub abort: AbortHandle,
    pub local_addr: SocketAddr,
    pub join: JoinHandle<()>,
}

/// Shared, replaceable handle to the current [`ServerControl`]. `None` once the
/// server has been shut down (the control is `take`n). Behind an async `Mutex`
/// so the config-change task can atomically swap in a rebound server.
pub type ServerControlCell = Arc<Mutex<Option<ServerControl>>>;

/// A running server: its (initial) bound address, the swappable router cell (so
/// a same-address config change can rebuild its layers), the shared
/// [`HotRouter`] (reused to spawn a rebound server on the same routes/state),
/// and the replaceable [`ServerControlCell`].
pub struct ServerHandle {
    pub local_addr: SocketAddr,
    pub router: RouterCell,
    pub hot_router: HotRouter,
    pub control: ServerControlCell,
}

/// Build the CORS layer from config. No config → permissive (any
/// origin/method). With config: an empty list or the `*` sentinel allows any;
/// otherwise the listed origins/methods are used. Headers are always `Any`.
/// Mirrors the engine's `build_cors_layer`.
pub fn build_cors_layer(config: &RestApiConfig) -> CorsLayer {
    let Some(cors_config) = &config.cors else {
        return CorsLayer::permissive();
    };

    let mut cors = CorsLayer::new();

    let has_any_sentinel = cors_config
        .allowed_origins
        .iter()
        .any(|o| o == ALLOW_ORIGIN_ANY);

    if cors_config.allowed_origins.is_empty() || has_any_sentinel {
        cors = cors.allow_origin(Any);
    } else {
        let origins: Vec<_> = cors_config
            .allowed_origins
            .iter()
            .filter_map(|o| o.parse().ok())
            .collect();
        cors = cors.allow_origin(origins);
    }

    if cors_config.allowed_methods.is_empty() {
        cors = cors.allow_methods(Any);
    } else {
        let methods: Vec<Method> = cors_config
            .allowed_methods
            .iter()
            .filter_map(|m| m.parse().ok())
            .collect();
        cors = cors.allow_methods(methods);
    }

    cors.allow_headers(Any)
}

/// Build the layered axum `Router` from a config snapshot: the fallback-only
/// `dynamic_handler` wrapped in the CORS and concurrency tower layers. The
/// [`AppState`] extension is intentionally NOT added here — the [`HotRouter`]
/// injects it per request (mirroring the engine injecting its `engine`
/// extension), so the router itself carries only the reloadable layers. The
/// [`HotRouter`] also applies the request timeout, around the wait for a
/// concurrency slot.
pub fn build_router(snapshot: &RestApiConfig, slots: Arc<Semaphore>) -> Router {
    let cors = build_cors_layer(snapshot);
    // `fallback` serves `/`, `/{*rest}` and the catch-all as separate
    // routes, each layered on its own: they share the one semaphore.
    let concurrency = GlobalConcurrencyLimitLayer::with_semaphore(slots);

    // `with_state` builds the layers once, here: a router left with its
    // handler unbuilt builds them again for every request.
    Router::new()
        .fallback(handler::dynamic_handler)
        .layer(cors)
        .layer(concurrency)
        .with_state(())
}

/// Rebuild the layered router from `snapshot` and swap it into `router`. The
/// next request served by the [`HotRouter`] picks up the new CORS /
/// concurrency layers; the listener is untouched. Called on a same-address
/// config change (see [`crate::configuration::on_config_change`]).
pub async fn rebuild_layers(router: &RouterCell, snapshot: &RestApiConfig) {
    let mut layers = router.write().await;
    if layers.limit != snapshot.concurrency_request_limit {
        // The requests holding the old slots finish on them.
        *layers = Layers::new(snapshot);
    } else {
        layers.router = build_router(snapshot, layers.slots.clone());
    }
}

/// A `tower::Service` that dispatches each request through the current
/// [`RouterCell`], injecting the shared [`AppState`] as an axum `Extension` per
/// call. Cloning the router per request is what makes a mid-flight swap
/// (`rebuild_layers`) safe: in-flight requests keep the router they cloned,
/// new requests see the swapped one. Ported from the engine's `HotRouter`.
#[derive(Clone)]
pub struct HotRouter {
    pub inner: RouterCell,
    pub state: Arc<AppState>,
    /// Present only on the normal router; kept even while disabled so reload
    /// can enable the restricted listener without registering another provider.
    pub webhook: Option<Arc<WebhookServer>>,
}

pub struct WebhookServer {
    pub hot_router: HotRouter,
    pub control: ServerControlCell,
}

impl Service<Request<Body>> for HotRouter {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let router_arc = self.inner.clone();
        let state = self.state.clone();
        Box::pin(async move {
            // The request's time runs from its arrival, so the wait for a
            // concurrency slot counts. Expiry drops the request, and with it
            // the work it started (see `handler::respond`).
            let timeout = Duration::from_millis(state.config.read().await.default_timeout);
            Ok(
                tokio::time::timeout(timeout, dispatch(router_arc, state, req))
                    .await
                    .unwrap_or_else(|_| StatusCode::GATEWAY_TIMEOUT.into_response()),
            )
        })
    }
}

/// Serves one request through the current router, with `state` injected.
async fn dispatch(
    router_arc: RouterCell,
    state: Arc<AppState>,
    req: Request<Body>,
) -> Response<Body> {
    // The restricted listener faces the internet: a request no
    // public route matches is refused here, before CORS (which
    // answers every OPTIONS request) and before its body is read.
    // The others reach dynamic_handler, whose call of
    // `http::on-request` matches them against the public routes
    // again (routes may change meanwhile).
    if state.public_webhooks_only {
        let table = state.routes.read().await;
        if table
            .match_route_for_listener(req.method().as_str(), req.uri().path(), true)
            .is_none()
        {
            let allowed = table.allowed_methods_for_listener(req.uri().path(), true);
            let status = if allowed.is_empty() {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::METHOD_NOT_ALLOWED
            };
            let mut response = handler::error_response(
                status,
                if allowed.is_empty() {
                    "NOT_FOUND"
                } else {
                    "METHOD_NOT_ALLOWED"
                },
                status.canonical_reason().unwrap_or("Request rejected"),
            );
            if !allowed.is_empty()
                && let Ok(value) = allowed.join(", ").parse()
            {
                response
                    .headers_mut()
                    .insert(axum::http::header::ALLOW, value);
            }
            return response;
        }
    }
    let router_clone = {
        let router_guard = router_arc.read().await;
        router_guard.router.clone()
    };

    let router_with_extension = router_clone.layer(Extension(state));
    let mut router_service = router_with_extension.into_service();

    match Service::call(&mut router_service, req).await {
        Ok(response) => response,
        Err(infallible) => match infallible {},
    }
}

/// The `MakeService` handed to `axum::serve`: yields a clone of the shared
/// [`HotRouter`] for each accepted connection. Ported from the engine.
pub struct MakeHotRouterService {
    pub router: HotRouter,
}

impl<'a> Service<IncomingStream<'a, TcpListener>> for MakeHotRouterService {
    type Response = HotRouter;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _req: IncomingStream<'a, TcpListener>) -> Self::Future {
        let router = self.router.clone();
        Box::pin(async move { Ok(router) })
    }
}

/// The ports tried for `port`: `port..=up_to`, or just `port` when it is 0
/// (ephemeral) or already at/above `up_to`.
pub fn candidate_ports(port: u16, up_to: u16) -> std::ops::RangeInclusive<u16> {
    if port == 0 {
        0..=0
    } else {
        port..=up_to.max(port)
    }
}

/// Ports the normal listener never falls back onto: the webhook listener's
/// default (3112) and the ADE's (3113). A `port` set to one of them
/// explicitly is still honoured; only the fallback skips them.
pub const RESERVED_FALLBACK_PORTS: [u16; 2] = [3112, 3113];

/// What the normal listener's fallback must skip for `cfg`: the reserved
/// ports plus the configured webhook listener's port.
pub fn fallback_skips(cfg: &RestApiConfig) -> Vec<u16> {
    let mut skip = RESERVED_FALLBACK_PORTS.to_vec();
    if let Some(webhook) = &cfg.webhook_listener {
        skip.push(webhook.port);
    }
    skip
}

/// Bind `host` on the first free port from `port` up to `up_to`, in order,
/// never falling back onto a port in `skip` (the requested `port` itself is
/// always tried). A bracketed IPv6 host (`[::1]`) binds its bare literal.
/// Returns the last bind error when every candidate is taken.
pub async fn bind_in_range(
    host: &str,
    port: u16,
    up_to: u16,
    skip: &[u16],
) -> std::io::Result<TcpListener> {
    let host = host
        .strip_prefix('[')
        .and_then(|bare| bare.strip_suffix(']'))
        .unwrap_or(host);
    // Resolve once for the whole sweep: a resolution failure is not
    // port-specific, so it is returned at once instead of per candidate.
    let ips: Vec<std::net::IpAddr> = tokio::net::lookup_host((host, 0))
        .await?
        .map(|addr| addr.ip())
        .collect();
    if ips.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("{host} resolved to no address"),
        ));
    }
    let mut last_error = None;
    for candidate in candidate_ports(port, up_to) {
        if candidate != port && skip.contains(&candidate) {
            continue;
        }
        let addrs: Vec<SocketAddr> = ips
            .iter()
            .map(|ip| SocketAddr::new(*ip, candidate))
            .collect();
        match TcpListener::bind(&addrs[..]).await {
            Ok(listener) => {
                if candidate != port {
                    tracing::warn!(
                        requested = port,
                        bound = candidate,
                        "http port in use; bound the next free port"
                    );
                }
                return Ok(listener);
            }
            Err(error) => last_error = Some(error),
        }
    }
    let range = candidate_ports(port, up_to);
    let last = last_error.unwrap_or_else(|| std::io::Error::other("no port to bind"));
    Err(std::io::Error::new(
        last.kind(),
        format!(
            "no free port on {host} in {}..={} (port..=port_up_to): {last}",
            range.start(),
            range.end()
        ),
    ))
}

/// Bind on `config.host:config.port` (port 0 → OS-assigned ephemeral), assemble
/// the [`HotRouter`], and spawn the serving task. Returns the resolved local
/// address (so callers can reach an ephemeral port), the swappable router cell,
/// and the task/shutdown handles.
///
/// The CORS and concurrency tower layers are built from a snapshot taken here
/// at serve time, but — unlike a static router — they can be
/// rebuilt live via [`rebuild_layers`] on a same-address config change (see
/// [`crate::configuration`]). The shared [`ConfigCell`] is handed to the
/// [`HotRouter`] and the handler, which read `default_timeout` and `middleware`
/// from it per request, so those fields hot-reload too.
pub async fn serve(
    routes: Arc<RwLock<RouteTable>>,
    requests: InFlightRequests,
    iii: Arc<IIIClient>,
    config: ConfigCell,
) -> anyhow::Result<ServerHandle> {
    let snapshot: Arc<RestApiConfig> = config.read().await.clone();

    let listener = bind_in_range(
        &snapshot.host,
        snapshot.port,
        snapshot.port_up_to,
        &fallback_skips(&snapshot),
    )
    .await?;
    let local_addr = listener.local_addr()?;

    // Bind both before spawning either: a failed webhook bind must not leak
    // the normal listener/task during boot.
    let webhook_listener = match &snapshot.webhook_listener {
        Some(binding) => Some(TcpListener::bind((binding.host.as_str(), binding.port)).await?),
        None => None,
    };
    let router: RouterCell = Arc::new(RwLock::new(Layers::new(&snapshot)));
    let webhook_router = HotRouter {
        inner: router.clone(),
        state: Arc::new(AppState {
            routes: routes.clone(),
            requests: requests.clone(),
            iii: iii.clone(),
            config: config.clone(),
            public_webhooks_only: true,
        }),
        webhook: None,
    };
    let webhook_control =
        webhook_listener.map(|listener| spawn_server(listener, webhook_router.clone()));
    let hot_router = HotRouter {
        inner: router.clone(),
        state: Arc::new(AppState {
            routes,
            requests,
            iii,
            config,
            public_webhooks_only: false,
        }),
        webhook: Some(Arc::new(WebhookServer {
            hot_router: webhook_router,
            control: Arc::new(Mutex::new(webhook_control)),
        })),
    };

    let control = spawn_server(listener, hot_router.clone());

    Ok(ServerHandle {
        local_addr,
        router,
        hot_router,
        control: Arc::new(Mutex::new(Some(control))),
    })
}

/// Spawn the axum serving task over an already-bound `listener`, serving via a
/// clone of the shared [`HotRouter`] (same [`RouterCell`] + [`AppState`], so it
/// behaves identically to the original server). Returns a [`ServerControl`]: a
/// graceful-shutdown sender (gates `with_graceful_shutdown`), the task abort
/// handle, the bound address, and the join handle.
///
/// Shared by the initial [`serve`] and by host/port rebinds
/// (see [`crate::configuration::on_config_change`]). Graceful shutdown closes
/// the listener AND its open connections (idle keep-alive included), which is
/// what actually frees the address; a bare `abort()` would only drop the
/// listener. Mirrors the engine's `spawn_server`.
pub fn spawn_server(listener: TcpListener, hot_router: HotRouter) -> ServerControl {
    let local_addr = hot_router_local_addr(&listener);
    let (graceful_tx, graceful_rx) = oneshot::channel::<()>();

    let join = tokio::spawn(async move {
        tracing::info!(address = %local_addr, "iii-http listening");
        let server = axum::serve(listener, MakeHotRouterService { router: hot_router })
            .with_graceful_shutdown(async move {
                // A dropped sender resolves the receiver too — both mean "stop".
                let _ = graceful_rx.await;
            });
        if let Err(e) = server.await {
            tracing::error!(error = %e, "iii-http server exited with error");
        }
    });

    let abort = join.abort_handle();
    ServerControl {
        graceful: graceful_tx,
        abort,
        local_addr,
        join,
    }
}

/// Resolve a listener's bound address, falling back to an unspecified addr if
/// the OS query fails (only used for logging / the reported `local_addr`).
fn hot_router_local_addr(listener: &TcpListener) -> SocketAddr {
    listener
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)))
}

/// Drain a listener with a bounded deadline and join its serving task. Used
/// for reload and shutdown so no detached teardown tasks outlive the worker.
pub async fn stop_server(control: ServerControl) {
    let _ = control.graceful.send(());
    let mut join = control.join;
    if tokio::time::timeout(OLD_SERVER_HARD_STOP_GRACE, &mut join)
        .await
        .is_err()
    {
        control.abort.abort();
        let _ = join.await;
    }
}

/// Compatibility wrapper for callers that do not need to wait for draining.
pub fn stop_old_server(old: ServerControl) {
    tokio::spawn(stop_server(old));
}

#[cfg(test)]
mod port_range_tests {
    use super::{bind_in_range, candidate_ports};

    #[test]
    fn candidate_ports_walk_up_to_the_bound() {
        assert_eq!(candidate_ports(3111, 3999).count(), 889);
        assert_eq!(candidate_ports(0, 3999).collect::<Vec<_>>(), vec![0]);
        assert_eq!(candidate_ports(5000, 3999).collect::<Vec<_>>(), vec![5000]);
    }

    #[tokio::test]
    async fn an_occupied_port_falls_through_to_the_next() {
        let taken = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = taken.local_addr().unwrap().port();
        let up_to = port.saturating_add(20);
        let listener = bind_in_range("127.0.0.1", port, up_to, &[]).await.unwrap();
        let bound = listener.local_addr().unwrap().port();
        assert!(bound > port && bound <= up_to);
    }

    #[tokio::test]
    async fn the_fallback_skips_reserved_ports_but_honours_a_requested_one() {
        let taken = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = taken.local_addr().unwrap().port();
        let up_to = port.saturating_add(3);
        let skip = [port + 1, port + 2];
        let listener = bind_in_range("127.0.0.1", port, up_to, &skip).await;
        // Only port + 3 may be chosen (when free).
        if let Ok(listener) = listener {
            assert_eq!(listener.local_addr().unwrap().port(), port + 3);
        }
        drop(taken);
        // The requested port is tried even when it is in `skip`.
        let listener = bind_in_range("127.0.0.1", port, port, &[port])
            .await
            .unwrap();
        assert_eq!(listener.local_addr().unwrap().port(), port);
    }

    #[tokio::test]
    async fn an_unresolvable_host_fails_once_without_sweeping() {
        let started = std::time::Instant::now();
        let error = bind_in_range("no-such-host.invalid", 3111, 3999, &[])
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("no free port"), "{error}");
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
    }

    #[tokio::test]
    async fn a_bracketed_ipv6_host_binds_its_bare_literal() {
        if tokio::net::TcpListener::bind(("::1", 0)).await.is_err() {
            return; // no IPv6 loopback on this host
        }
        let listener = bind_in_range("[::1]", 0, 0, &[]).await.unwrap();
        assert!(listener.local_addr().unwrap().is_ipv6());
    }

    #[test]
    fn fallback_skips_reserved_ports_and_the_webhook_port() {
        let mut cfg = crate::config::RestApiConfig::default();
        assert_eq!(super::fallback_skips(&cfg), vec![3112, 3113]);
        cfg.webhook_listener = Some(crate::config::WebhookListenerConfig::default());
        let webhook_port = cfg.webhook_listener.as_ref().unwrap().port;
        assert!(super::fallback_skips(&cfg).contains(&webhook_port));
    }
}
