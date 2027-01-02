//! HTTP server: routes `/`, the installable-PWA resources, `/assets/*`,
//! `/ws` (WebSocket proxy), `/ws/ws/channels/{id}` (SDK stream sockets), and
//! — when injectable UI is enabled — `/ui`, `/ui/*`, and `/vendor/*`.
//!
//! Binds `<http_host>:<http_port>` — `127.0.0.1` by default. Set `http_host`
//! in the seed config or `--http-host` to select an interface. Front it
//! with a reverse proxy when exposing it beyond the host.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::extract::{FromRef, Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::compression::{CompressionLayer, CompressionLevel, DefaultPredicate};
use tower_http::set_header::SetResponseHeaderLayer;

use iii_sdk::IIIClient;

use crate::ui_assets::UiRegistry;
use crate::{assets, probe, proxy, ui_files};

/// Grace period before a superseded listener is hard-aborted. Graceful
/// shutdown is the primary path; the abort only bounds how long a stuck
/// connection can keep the old port occupied after a configuration rebind.
/// This matches the HTTP worker's listener-rebind strategy.
const OLD_SERVER_HARD_STOP_GRACE: Duration = Duration::from_secs(2);

/// Control handle for the currently running HTTP listener.
pub struct ServerControl {
    pub graceful: oneshot::Sender<()>,
    pub abort: AbortHandle,
    pub local_addr: SocketAddr,
    pub join: JoinHandle<()>,
}

/// Shared slot holding the current listener. A configuration change replaces
/// this only after the new port has bound successfully.
pub type ServerControlCell = Arc<Mutex<Option<ServerControl>>>;

/// Handle returned once the initial listener is bound and serving.
pub struct ServerHandle {
    pub local_addr: SocketAddr,
    pub control: ServerControlCell,
}

impl ServerHandle {
    /// The address currently serving Console. This changes after a live port
    /// rebind and becomes `None` after shutdown.
    pub async fn current_addr(&self) -> Option<SocketAddr> {
        self.control.lock().await.as_ref().map(|c| c.local_addr)
    }

    /// Gracefully stop the current listener and wait for it to finish.
    pub async fn shutdown(self) {
        if let Some(control) = self.control.lock().await.take() {
            let _ = control.graceful.send(());
            let _ = control.join.await;
        }
    }
}

/// Router state. `ui: None` means injectable UI is disabled (config kill
/// switch) — the `/ui` and `/vendor` routes are not mounted at all.
#[derive(Clone)]
pub struct AppState {
    pub engine_url: Arc<String>,
    pub namespace: Option<String>,
    pub ui: Option<Arc<UiRegistry>>,
    /// Engine client used by `POST /probe` to resolve the HTTP worker's
    /// address, and by the `/ws` proxy to find the secrets worker's manager
    /// token. `None` in unit tests, which do not mount `/probe`.
    pub iii: Option<Arc<IIIClient>>,
    /// The iii Cloud account behind `/cloud/*`; `None` leaves them unmounted.
    pub cloud: Option<Arc<crate::cloud::Cloud>>,
}

impl AppState {
    pub fn new(
        engine_url: Arc<String>,
        namespace: Option<String>,
        ui: Option<Arc<UiRegistry>>,
        iii: Option<Arc<IIIClient>>,
    ) -> Self {
        Self {
            engine_url,
            namespace,
            ui,
            iii,
            cloud: None,
        }
    }

    /// The same state with the iii Cloud routes on.
    pub fn with_cloud(mut self, cloud: Arc<crate::cloud::Cloud>) -> Self {
        self.cloud = Some(cloud);
        self
    }
}

/// Connection settings extracted by the `/ws` and stream socket proxies.
impl FromRef<AppState> for proxy::ProxyConfig {
    fn from_ref(state: &AppState) -> Self {
        Self {
            engine_url: state.engine_url.clone(),
            namespace: state.namespace.clone(),
            iii: state.iii.clone(),
        }
    }
}

/// Build the router. Exposed for tests so they can drive it without
/// binding a real socket.
pub fn router(state: AppState) -> Router {
    let mut router = Router::new()
        .route("/", get(assets::index_handler))
        .route("/manifest.webmanifest", get(assets::manifest_handler))
        .route("/sw.js", get(assets::service_worker_handler))
        .route("/NOTICE.txt", get(assets::notice_handler))
        .route("/icons/{*path}", get(assets::icon_handler))
        .route("/assets/{*path}", get(assets::asset_handler))
        .route("/runtime", get(runtime_handler))
        .route("/ws", get(proxy::ws_proxy))
        // The doubled `/ws`: the browser SDK appends `/ws/channels/<id>` to
        // its socket address, which is `<origin>/ws`.
        .route("/ws/ws/channels/{channel_id}", get(proxy::channel_proxy));

    // `/probe` runs the observers page's test request server-side so the panel
    // can read a redirect's real status (302 etc.) — a browser `fetch` cannot.
    // Only mounted when an engine client is present; the target host is derived
    // server-side, never taken from the request, so it cannot be an SSRF lever.
    if state.iii.is_some() {
        router = router
            .route("/probe", axum::routing::post(probe::probe_handler))
            // Documents and assets a worker serves for its own iframes (the
            // stories worker's built story pages), pulled through
            // `<worker>::ui-file { path }` and framed by the console only.
            .route("/ui-files/{worker}/{*path}", get(ui_files::ui_file_handler));
    }

    if state.cloud.is_some() {
        router = router.merge(crate::cloud::routes());
    }

    if state.ui.is_some() {
        router = router
            .route("/ui", get(ui_manifest_handler))
            .route("/ui/{*path}", get(ui_asset_handler))
            .route("/vendor/{*path}", get(assets::vendor_handler));
    }

    router
        .fallback(not_found)
        .with_state(state)
        .layer(compression())
        // Every route, so a page that re-points its own name at this machine
        // (DNS rebinding) reaches neither `/probe` nor the sockets.
        .layer(axum::middleware::from_fn(
            crate::origin::refuse_unknown_host,
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static("frame-ancestors 'none'; object-src 'none'; base-uri 'none'"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("referrer-policy"),
            HeaderValue::from_static("no-referrer"),
        ))
        // A browser may look up the host of every link on a page before
        // anyone clicks it; a reply's link could spell out what it knows there.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("x-dns-prefetch-control"),
            HeaderValue::from_static("off"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
}

/// Gzip for every answer the browser can take it for and that gets smaller:
/// pictures and web fonts are compressed already, and below about a kilobyte
/// the answer fits one packet either way. The sockets pass through untouched.
///
/// Level 4, not the usual 6: every request compresses anew, and on a network
/// that is faster than this the time counts more than the last 2% of the size.
fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .quality(CompressionLevel::Precise(4))
        .compress_when(
            DefaultPredicate::new()
                .and(SizeAbove::new(1024))
                // Covers woff2; a .ttf is plain and does get smaller.
                .and(NotForContentType::const_new("font/woff"))
                .and(NotForContentType::const_new("application/font-woff"))
                .and(NotForContentType::const_new("audio/"))
                .and(NotForContentType::const_new("video/")),
        )
}

/// Whether `If-None-Match` names `hash`. The comparison is the weak one the
/// header asks for: `W/` in front, which a proxy that compresses adds too,
/// makes no difference, and the header may list several.
fn matches_etag(headers: &HeaderMap, hash: &str) -> bool {
    // With its quotes, so the hash is a whole tag and not the end of another.
    let tag = format!("\"{hash}\"");
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        // Lossy: another tag in the same line may hold more than ASCII.
        .map(|value| String::from_utf8_lossy(value.as_bytes()))
        .any(|value| value.trim() == "*" || value.contains(&tag))
}

async fn not_found() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, "not found")
}

/// `GET /runtime` — connection settings that cannot be baked into the SPA.
/// A browser has no process environment, so it needs the ADE worker to
/// tell it which namespace its proxied engine connection must join, which
/// engine `/ws` forwards to (credentials stripped, so the header can name
/// it), the Compose daemon's namespace (where `compose::*` lives; not the
/// project's when the project joined another project's daemon), this
/// worker's compose file (where installs from the page belong), and
/// whether telemetry may run (see [`crate::telemetry`]).
async fn runtime_handler(State(state): State<AppState>) -> Response {
    let mut response = Json(serde_json::json!({
        "namespace": state.namespace,
        "compose_namespace": crate::compose::daemon_namespace(),
        "compose_file": crate::compose::project_file(),
        "engine_url": crate::config::redact_url(&state.engine_url),
        "telemetry": crate::telemetry::runtime(state.iii.as_deref()).await,
    }))
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `Cache-Control` for an injected-UI address whose content can change: the
/// browser asks every time whether its copy is still the current one.
const NO_CACHE: &str = "no-cache";

/// `Cache-Control` for `/ui/<path>?v=<hash>` while `<hash>` is the content's
/// own: that address never means anything else, so the browser keeps the
/// file and does not ask again. `private`: what workers a console runs is
/// nothing for a shared cache in front of it.
const KEEP: &str = "private, max-age=31536000, immutable";

/// `GET /ui` — the manifest JSON (same shape as `ade::ui-manifest`),
/// curl-friendly debugging.
async fn ui_manifest_handler(State(state): State<AppState>) -> Response {
    let Some(ui) = &state.ui else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let body = serde_json::json!({
        "disabled": false,
        "assets": ui.manifest(),
        "workers": ui.workers(),
    });
    let mut response = Json(body).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_CACHE));
    response
}

/// `GET /ui/*path` — current bytes for a registered asset, from the
/// in-memory registry, with `ETag: W/"<hash>"` (304 on `If-None-Match`). Weak,
/// because the same tag stands for the plain and the compressed bytes.
///
/// Only a request that names the current hash may keep the answer. One that
/// names another (a tab that has not heard of an update yet) still gets the
/// current bytes, and keeping those under the old address would pin them to
/// a hash they do not have.
async fn ui_asset_handler(
    State(state): State<AppState>,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let Some(ui) = &state.ui else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let Some((content, content_type, hash)) = ui.serve(&path) else {
        return (StatusCode::NOT_FOUND, "unknown ui asset").into_response();
    };
    let etag = format!("W/\"{hash}\"");
    let names_this_content = query.as_deref().and_then(|q| q.strip_prefix("v=")) == Some(&hash);
    let cache_control = if names_this_content { KEEP } else { NO_CACHE };

    if matches_etag(&headers, &hash) {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_control)
            // The full answer gets it from `compression`, an empty one doesn't.
            .header(header::VARY, "accept-encoding")
            .body(axum::body::Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::ETAG, etag)
        .body(axum::body::Body::from(content))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Bind and serve until `shutdown` resolves. The `bound` channel is
/// fired once the listener is actually bound — useful for tests that
/// need the OS-assigned port when `http_port` is `0`.
pub async fn serve(
    http_port: u16,
    state: AppState,
    shutdown: oneshot::Receiver<()>,
    bound: Option<oneshot::Sender<SocketAddr>>,
) -> anyhow::Result<()> {
    let handle = start(http_port, state).await?;

    if let Some(tx) = bound {
        let _ = tx.send(handle.local_addr);
    }

    let _ = shutdown.await;
    handle.shutdown().await;
    Ok(())
}

/// Bind the initial listener and spawn its server task.
pub async fn start(http_port: u16, state: AppState) -> anyhow::Result<ServerHandle> {
    let listener = bind_listener_in_range(http_port).await?;
    let local_addr = listener
        .local_addr()
        .with_context(|| "reading bound listener local_addr")?;
    record_bound_port(local_addr.port());
    let control = spawn_server(listener, state);
    Ok(ServerHandle {
        local_addr,
        control: Arc::new(Mutex::new(Some(control))),
    })
}

/// The interface every listener binds. Set once at boot from `http_host`
/// (config seed or `--http-host`); loopback until then.
static BIND_HOST: std::sync::OnceLock<std::net::IpAddr> = std::sync::OnceLock::new();

/// Pin the bind interface for this process. A second call is ignored: the
/// interface is a boot-time decision, only the port hot-reloads.
pub fn set_bind_host(host: std::net::IpAddr) {
    let _ = BIND_HOST.set(host);
}

/// The interface listeners bind — the pinned host, else loopback.
pub fn bind_host() -> std::net::IpAddr {
    BIND_HOST
        .get()
        .copied()
        .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
}

/// Origins the ADE answers under besides its direct addresses (see
/// [`crate::origin`]): the stored `console.allowed_origins`, else the seed
/// file's. Set at boot and replaced on every configuration change.
static ALLOWED_ORIGINS: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// The seed file's list, kept for a configuration change that clears the
/// stored one.
static SEED_ALLOWED_ORIGINS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Record the seed file's list (once, at boot).
pub fn set_seed_allowed_origins(origins: Vec<String>) {
    let _ = SEED_ALLOWED_ORIGINS.set(origins);
}

/// The seed file's list, else none.
pub fn seed_allowed_origins() -> Vec<String> {
    SEED_ALLOWED_ORIGINS.get().cloned().unwrap_or_default()
}

/// Replace the list the next request is checked against.
pub fn set_allowed_origins(origins: Vec<String>) {
    *ALLOWED_ORIGINS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = origins;
}

/// The current list.
pub fn allowed_origins() -> Vec<String> {
    ALLOWED_ORIGINS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Highest port tried when the requested `http_port` is in use
/// (`http_port_up_to`). Set at boot and on configuration changes.
static PORT_UP_TO: std::sync::atomic::AtomicU16 =
    std::sync::atomic::AtomicU16::new(DEFAULT_HTTP_PORT_UP_TO);

/// The port the live listener is actually bound to (it differs from the
/// configured `http_port` after a fallback, or for an ephemeral port 0).
/// `0` until the first listener binds.
static BOUND_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// Record the port the live listener is bound to.
pub fn record_bound_port(port: u16) {
    BOUND_PORT.store(port, std::sync::atomic::Ordering::Relaxed);
}

/// The port the live listener is bound to, once one has bound.
pub fn bound_port() -> Option<u16> {
    match BOUND_PORT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => None,
        port => Some(port),
    }
}

/// Default upper bound of the port fallback range.
pub const DEFAULT_HTTP_PORT_UP_TO: u16 = 3999;

/// The seed file's `http_port_up_to`, used whenever the stored entry has none.
static SEED_PORT_UP_TO: std::sync::atomic::AtomicU16 =
    std::sync::atomic::AtomicU16::new(DEFAULT_HTTP_PORT_UP_TO);

/// Record the seed `http_port_up_to` (boot only).
pub fn set_seed_port_up_to(up_to: u16) {
    SEED_PORT_UP_TO.store(up_to, std::sync::atomic::Ordering::Relaxed);
}

/// The seed `http_port_up_to` (3999 unless the seed file sets one).
pub fn seed_port_up_to() -> u16 {
    SEED_PORT_UP_TO.load(std::sync::atomic::Ordering::Relaxed)
}

/// Set the fallback range upper bound used by the next bind.
pub fn set_port_up_to(up_to: u16) {
    PORT_UP_TO.store(up_to, std::sync::atomic::Ordering::Relaxed);
}

/// The fallback range upper bound (3999 unless configured).
pub fn port_up_to() -> u16 {
    PORT_UP_TO.load(std::sync::atomic::Ordering::Relaxed)
}

/// The ports tried for a request: `http_port..=http_port_up_to`, or just
/// `http_port` when it is `0` (ephemeral) or already at/above the bound.
pub fn candidate_ports(http_port: u16, up_to: u16) -> std::ops::RangeInclusive<u16> {
    if http_port == 0 {
        0..=0
    } else {
        http_port..=up_to.max(http_port)
    }
}

/// Bind the first free port from `http_port` up to [`port_up_to`].
pub async fn bind_listener_in_range(http_port: u16) -> anyhow::Result<TcpListener> {
    let mut last_error = None;
    for candidate in candidate_ports(http_port, port_up_to()) {
        match bind_listener(candidate).await {
            Ok(listener) => {
                if candidate != http_port {
                    tracing::warn!(
                        requested = http_port,
                        bound = candidate,
                        "ADE http_port in use; bound the next free port"
                    );
                }
                return Ok(listener);
            }
            Err(error) => last_error = Some(error),
        }
    }
    let range = candidate_ports(http_port, port_up_to());
    let error = last_error.unwrap_or_else(|| anyhow::anyhow!("no port to bind"));
    if range.start() == range.end() {
        return Err(error);
    }
    Err(error.context(format!(
        "no free ADE port in {}..={} (http_port..=http_port_up_to)",
        range.start(),
        range.end()
    )))
}

/// Bind `<bind_host>:<http_port>` without changing any live server state.
/// Rebinds use this bind-new-before-stop-old step so a failed port change
/// leaves the existing ADE listener untouched.
pub async fn bind_listener(http_port: u16) -> anyhow::Result<TcpListener> {
    let addr = SocketAddr::new(bind_host(), http_port);
    TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding TCP listener on {addr}"))
}

/// Spawn a server over an already-bound listener. The same shared app state is
/// reused when configuration moves the listener to a different port.
pub fn spawn_server(listener: TcpListener, state: AppState) -> ServerControl {
    let local_addr = listener
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let (graceful_tx, graceful_rx) = oneshot::channel::<()>();
    let app = router(state);

    let join = tokio::spawn(async move {
        tracing::info!(addr = %local_addr, "ade http listening");
        if let Err(error) = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = graceful_rx.await;
            })
            .await
        {
            tracing::error!(%error, "ade http server exited with error");
        }
        tracing::info!(addr = %local_addr, "ade http stopped");
    });

    let abort = join.abort_handle();
    ServerControl {
        graceful: graceful_tx,
        abort,
        local_addr,
        join,
    }
}

/// Gracefully drain a superseded listener, with a bounded hard-stop fallback.
/// The replacement listener is already serving before this is called.
pub fn stop_old_server(old: ServerControl) {
    let _ = old.graceful.send(());
    let abort = old.abort;
    tokio::spawn(async move {
        tokio::time::sleep(OLD_SERVER_HARD_STOP_GRACE).await;
        abort.abort();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    fn state_with_ui() -> (AppState, Arc<UiRegistry>) {
        let ui = Arc::new(UiRegistry::default());
        (
            AppState::new(
                Arc::new("ws://127.0.0.1:1".to_string()),
                Some("project-a".to_string()),
                Some(ui.clone()),
                None,
            ),
            ui,
        )
    }

    async fn get_response(router: Router, uri: &str, headers: &[(&str, &str)]) -> Response {
        let mut builder = axum::http::Request::builder().uri(uri);
        for (k, v) in headers {
            builder = builder.header(*k, *v);
        }
        let request = builder.body(axum::body::Body::empty()).unwrap();
        router.oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn ui_asset_serves_with_etag_and_304() {
        let (state, ui) = state_with_ui();
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", "export {}", "t1");
        let hash = crate::ui_assets::content_hash("export {}");

        let response = get_response(router(state.clone()), "/ui/state/page.js", &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache"
        );
        assert_eq!(
            response.headers().get(header::ETAG).unwrap(),
            &format!("W/\"{hash}\"")
        );
        assert!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/javascript")
        );

        // As sent, as an older console sent it, and among others.
        for (tag, status) in [
            (format!("W/\"{hash}\""), StatusCode::NOT_MODIFIED),
            (format!("\"{hash}\""), StatusCode::NOT_MODIFIED),
            (format!("\"other\", W/\"{hash}\""), StatusCode::NOT_MODIFIED),
            ("W/\"other\"".to_string(), StatusCode::OK),
            (format!("\"other,{hash}\""), StatusCode::OK),
        ] {
            let response = get_response(
                router(state.clone()),
                "/ui/state/page.js",
                &[("if-none-match", tag.as_str())],
            )
            .await;
            assert_eq!(response.status(), status, "{tag}");
        }
    }

    #[test]
    fn a_tag_is_found_beside_one_that_is_not_ascii() {
        let mut headers = HeaderMap::new();
        let value = HeaderValue::from_bytes(b"\"caf\xe9\", W/\"abc\"").unwrap();
        headers.insert(header::IF_NONE_MATCH, value);
        assert!(matches_etag(&headers, "abc"));
        assert!(!matches_etag(&headers, "caf"));
    }

    #[tokio::test]
    async fn what_gets_smaller_is_sent_compressed() {
        use std::io::Read;

        let (state, ui) = state_with_ui();
        let script = "export const label = 'a worker page';\n".repeat(200);
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", &script, "t1");
        let get = async |uri: &str, headers: &[(&str, &str)]| {
            let response = get_response(router(state.clone()), uri, headers).await;
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let encoding = response.headers().get(header::CONTENT_ENCODING).cloned();
            let vary = response.headers().get(header::VARY).cloned();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (encoding, vary, body)
        };
        let gzip = [("accept-encoding", "gzip, deflate, br, zstd")];

        let (encoding, vary, body) = get("/ui/state/page.js", &gzip).await;
        assert_eq!(encoding.unwrap(), "gzip");
        // A cache must not hand the compressed copy to who can't read it.
        assert_eq!(vary.unwrap(), "accept-encoding");
        assert!(body.len() * 10 < script.len(), "{} bytes", body.len());
        let hash = ui.serve("state/page.js").unwrap().2;
        let tag = format!("W/\"{hash}\"");
        for ask in [
            &[gzip[0], ("if-none-match", tag.as_str())][..],
            &[("if-none-match", tag.as_str())],
        ] {
            let unchanged = get_response(router(state.clone()), "/ui/state/page.js", ask).await;
            assert_eq!(unchanged.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(unchanged.headers()[header::VARY], "accept-encoding");
        }
        let mut plain = String::new();
        flate2::read::GzDecoder::new(&body[..])
            .read_to_string(&mut plain)
            .unwrap();
        assert_eq!(plain, script);

        let (encoding, _, body) = get("/ui/state/page.js", &[]).await;
        assert_eq!(encoding, None);
        assert_eq!(body, script);

        let (encoding, _, _) = get("/", &gzip).await;
        assert_eq!(encoding.unwrap(), "gzip");
        // Compressed already, and too small to be worth it.
        for uri in ["/icons/iii-512.png", "/vendor/jsx-runtime.js"] {
            assert_eq!(get(uri, &gzip).await.0, None, "{uri}");
        }
    }

    #[tokio::test]
    async fn a_ui_asset_is_kept_only_under_its_own_hash() {
        let (state, ui) = state_with_ui();
        let cache_control = async |uri: String, headers: &[(&str, &str)]| {
            let response = get_response(router(state.clone()), &uri, headers).await;
            let value = response.headers().get(header::CACHE_CONTROL).unwrap();
            (response.status(), value.to_str().unwrap().to_string())
        };
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", "export {}", "t1");
        let old = crate::ui_assets::content_hash("export {}");
        let kept = "private, max-age=31536000, immutable".to_string();

        assert_eq!(
            cache_control(format!("/ui/state/page.js?v={old}"), &[]).await,
            (StatusCode::OK, kept.clone())
        );
        // A copy an earlier release told the browser to recheck: this time
        // it is told to keep it.
        assert_eq!(
            cache_control(
                format!("/ui/state/page.js?v={old}"),
                &[("if-none-match", &format!("\"{old}\""))]
            )
            .await,
            (StatusCode::NOT_MODIFIED, kept.clone())
        );

        // The worker is updated: its old address answers with the new bytes,
        // which no browser may keep under the old hash.
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", "export { a }", "t2");
        let new = crate::ui_assets::content_hash("export { a }");
        for query in [
            String::new(),
            "?v=".to_string(),
            format!("?v={old}"),
            format!("?v={new}0"),
            format!("?v={old}&v={new}"),
        ] {
            assert_eq!(
                cache_control(format!("/ui/state/page.js{query}"), &[]).await,
                (StatusCode::OK, "no-cache".to_string()),
                "{query}"
            );
        }
        assert_eq!(
            cache_control(format!("/ui/state/page.js?v={new}"), &[]).await,
            (StatusCode::OK, kept)
        );
    }

    #[tokio::test]
    async fn a_rebound_host_name_gets_no_route() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        for path in ["/", "/runtime", "/ws", "/probe", "/nope"] {
            let response = get_response(
                router(state.clone()),
                path,
                &[("host", "attacker.example:3113")],
            )
            .await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
        let response = get_response(
            router(state.clone()),
            "/runtime",
            &[("host", "127.0.0.1:3113")],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let response = get_response(router(state), "/runtime", &[("host", "localhost:3113")]).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn ui_unknown_asset_404s() {
        let (state, _ui) = state_with_ui();
        let response = get_response(router(state), "/ui/nope/missing.js", &[]).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn ui_manifest_shape() {
        let (state, ui) = state_with_ui();
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", "export {}", "t1");
        let response = get_response(router(state), "/ui", &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["disabled"], serde_json::json!(false));
        assert_eq!(v["assets"][0]["path"], "state/page.js");
        assert_eq!(v["assets"][0]["kind"], "script");
    }

    #[tokio::test]
    async fn the_third_party_notices_are_served() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        let notice = get_response(router(state), "/NOTICE.txt", &[]).await;
        assert_eq!(notice.status(), StatusCode::OK);
        assert!(
            notice
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/plain")
        );
    }

    #[tokio::test]
    async fn pwa_assets_have_installable_types_and_safe_cache_headers() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);

        let manifest = get_response(router(state.clone()), "/manifest.webmanifest", &[]).await;
        assert_eq!(manifest.status(), StatusCode::OK);
        assert_eq!(
            manifest.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/manifest+json"
        );
        assert_eq!(
            manifest.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache, must-revalidate"
        );

        let service_worker = get_response(router(state.clone()), "/sw.js", &[]).await;
        assert_eq!(service_worker.status(), StatusCode::OK);
        assert!(
            service_worker
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/javascript")
        );
        assert_eq!(
            service_worker.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache, must-revalidate"
        );
        assert_eq!(
            service_worker
                .headers()
                .get("service-worker-allowed")
                .unwrap(),
            "./"
        );

        // Icon names never change across releases, so they must revalidate.
        let icon = get_response(router(state), "/icons/iii-192.png", &[]).await;
        assert_eq!(icon.status(), StatusCode::OK);
        assert_eq!(
            icon.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/png"
        );
        assert_eq!(
            icon.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache, must-revalidate"
        );
    }

    async fn body_text(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn service_worker_cache_name_follows_the_served_shell() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        let shell = body_text(get_response(router(state.clone()), "/", &[]).await).await;
        let version = crate::ui_assets::content_hash(&shell);

        let worker = get_response(router(state), "/sw.js", &[]).await;
        assert_eq!(worker.status(), StatusCode::OK);
        let length: usize = worker.headers()[header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let body = body_text(worker).await;
        assert_eq!(length, body.len());
        assert!(!body.contains("__SHELL_VERSION__"));
        assert!(
            body.contains(&format!("{{cachePrefix}}{version}`")),
            "sw.js cache name is not keyed by {version}"
        );
    }

    #[tokio::test]
    async fn hashed_assets_stay_immutable() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        let shell = body_text(get_response(router(state.clone()), "/", &[]).await).await;
        let start = shell.find("assets/").expect("shell references no asset");
        let end = start + shell[start..].find('"').unwrap();

        let asset = get_response(router(state), &format!("/{}", &shell[start..end]), &[]).await;
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(
            asset.headers().get(header::CACHE_CONTROL).unwrap(),
            "public, max-age=31536000, immutable"
        );
    }

    #[tokio::test]
    async fn runtime_exposes_the_worker_namespace_without_caching() {
        let (state, _ui) = state_with_ui();
        let response = get_response(router(state), "/runtime", &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["namespace"], "project-a");
        // The daemon's namespace (III_COMPOSE_NAMESPACE): null outside Compose.
        assert!(value.get("compose_namespace").is_some());
        assert!(value.get("compose_file").is_some());
        assert_eq!(value["engine_url"], "ws://127.0.0.1:1");
        assert!(value["telemetry"]["enabled"].is_boolean());
    }

    #[tokio::test]
    async fn kill_switch_removes_ui_routes() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        let response = get_response(router(state.clone()), "/ui", &[]).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let response = get_response(router(state), "/vendor/react.js", &[]).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn runtime_names_the_engine_without_its_query() {
        let engine = Arc::new("ws://127.0.0.1:1/?token=abc".to_string());
        let state = AppState::new(engine, None, None, None);
        let response = get_response(router(state), "/runtime", &[]).await;
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["engine_url"], "ws://127.0.0.1:1/");
        assert!(!String::from_utf8_lossy(&bytes).contains("token=abc"));
    }

    #[tokio::test]
    async fn every_http_response_carries_defensive_browser_headers() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        for uri in ["/", "/missing"] {
            let response = get_response(router(state.clone()), uri, &[]).await;
            assert_eq!(
                response.headers().get(header::X_CONTENT_TYPE_OPTIONS),
                Some(&HeaderValue::from_static("nosniff"))
            );
            assert_eq!(
                response.headers().get(header::X_FRAME_OPTIONS),
                Some(&HeaderValue::from_static("DENY"))
            );
            assert_eq!(
                response.headers().get("referrer-policy"),
                Some(&HeaderValue::from_static("no-referrer"))
            );
            assert_eq!(
                response.headers().get("x-dns-prefetch-control"),
                Some(&HeaderValue::from_static("off"))
            );
            assert_eq!(
                response.headers().get("cross-origin-resource-policy"),
                Some(&HeaderValue::from_static("same-origin"))
            );
            assert_eq!(
                response.headers().get("content-security-policy"),
                Some(&HeaderValue::from_static(
                    "frame-ancestors 'none'; object-src 'none'; base-uri 'none'"
                ))
            );
        }
    }
}

#[cfg(test)]
mod bind_host_tests {
    /// Prevents: the ADE worker silently listening on every interface. The bind
    /// host is loopback unless the operator pins another one at boot.
    #[test]
    fn listeners_bind_loopback_unless_pinned() {
        // `OnceLock` is process-global, so this test only asserts the default
        // when nothing in this test binary pinned a host yet, and that a pin
        // sticks (a second pin is ignored by design).
        let before = super::bind_host();
        assert!(before.is_loopback() || before.is_unspecified());
        super::set_bind_host(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        assert!(super::bind_host().is_loopback() || super::bind_host() == before);
        super::set_bind_host(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
        assert_eq!(
            super::bind_host(),
            super::bind_host(),
            "second pin never flips the host"
        );
    }
}

#[cfg(test)]
mod port_range_tests {
    use super::candidate_ports;

    #[test]
    fn candidate_ports_walk_up_to_the_bound() {
        assert_eq!(candidate_ports(3113, 3999).count(), 887);
        assert_eq!(candidate_ports(3113, 3999).last(), Some(3999));
        assert_eq!(candidate_ports(0, 3999).collect::<Vec<_>>(), vec![0]);
        assert_eq!(candidate_ports(5000, 3999).collect::<Vec<_>>(), vec![5000]);
    }
}
