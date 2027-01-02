//! A local HTTPS proxy that lets the worker read Claude Code's own response
//! stream, event by event, as the terminal receives it.
//!
//! `claude` runs with `HTTPS_PROXY` pointing here and `NODE_EXTRA_CA_CERTS`
//! naming a CA this module made, which only the `claude` processes the worker
//! starts trust. A CONNECT to api.anthropic.com:443 is answered with a
//! certificate from that CA, and each request is forwarded to the real
//! api.anthropic.com unchanged. Every other CONNECT is a plain tunnel the proxy
//! never opens. The API base URL stays the first-party one, so nothing Claude
//! Code gates on it changes.
//!
//! The server-sent events of a `POST /v1/messages` the tap chooses are handed
//! to its sink as they pass. Nothing is logged: no header, no body, no token.
//!
//! A [`Signer`] decides the sign-in of each request to the Messages API
//! (`POST /v1/messages…`): as Claude Code sent it, with another account's
//! token (then `metadata.user_id`, which names Claude Code's own account,
//! leaves the body), or refused with an error Claude Code shows. It also sees
//! every answer's status and headers, to tell a usage limit.

use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::future::Future;
use std::io::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt as _, Empty};
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::client::conn::http1::SendRequest;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::http::{Extensions, Uri};
use hyper::service::service_fn;
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Request, Response, StatusCode, Version};
use hyper_util::rt::{TokioIo, TokioTimer};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::ServerCertVerifier as _;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use serde_json::Value;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};
use tokio::sync::watch;
use tokio_rustls::client::TlsStream;
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::cli::util::now_ms;

const UPSTREAM: &str = "api.anthropic.com";
const CA_NAME: &str = "provider-claude-code local CA";
const CA_LIFETIME: time::Duration = time::Duration::days(3650);
const LEAF_LIFETIME: time::Duration = time::Duration::days(825);
/// A leaf this close to expiring is replaced, so a running proxy never serves an expired one.
const RENEW_BEFORE: Duration = Duration::from_secs(30 * 86_400);
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a server may take to be reached, its TLS handshake included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one address may take when the server has more: with a broken IPv6
/// the first never answers, and the next one does.
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(3);
/// A kept connection idle for longer gets no request: after sleep, or a change
/// of Wi-Fi or VPN, it can be dead with nobody told.
const REUSE_WITHIN: Duration = Duration::from_secs(30);
/// A connection that says nothing is asked after this long, then every
/// [`PROBE_EVERY`], and given up after [`PROBES`] without an answer.
const PROBE_AFTER: Duration = Duration::from_secs(20);
const PROBE_EVERY: Duration = Duration::from_secs(10);
const PROBES: u32 = 3;
/// A connection to the API ends, too, when what was sent stays unconfirmed for
/// this long: the probes are only for one that waits. Linux only; without it a
/// request on a dead connection waits a quarter of an hour there.
#[cfg(target_os = "linux")]
const UNCONFIRMED: Duration = Duration::from_secs(60);
/// How long a tunnel one side has finished with may go without a byte. It is
/// the time Linux gives such a connection (FIN-WAIT-2) once no process holds
/// it; one the proxy holds would never time out.
const HALF_CLOSED_IDLE: Duration = Duration::from_secs(60);
/// An event larger than this is dropped from the parser, which bounds its memory.
const MAX_EVENT_BYTES: usize = 16 << 20;

/// Receives one main-thread response stream.
///
/// `end` is called exactly once per sink the tap returns. Sinks run on the
/// proxy's tasks, after the bytes they read were handed on to the client, so
/// they should be cheap (forward to a channel). A panic in a sink is caught.
pub trait Sink: Send {
    fn event(&mut self, event: serde_json::Value);
    /// `aborted`: the upstream closed before the stream ended. It is also true
    /// when no complete event stream was read at all: the upstream could not
    /// be reached, its response was not `text/event-stream`, or the client went away.
    fn end(&mut self, aborted: bool);
}

/// Request headers, names lowercased, first value of each.
pub type Headers = HashMap<String, String>;

/// Decides, per `POST /v1/messages`, whether its stream is read.
pub type Tap = Arc<dyn Fn(&Headers) -> Option<Box<dyn Sink>> + Send + Sync>;

/// How one request to the Messages API goes out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signing {
    /// As Claude Code sent it.
    AsSent,
    /// With this OAuth token instead of Claude Code's own.
    Bearer(String),
    /// Not at all: Claude Code gets a 400 with this message, which it shows.
    Refuse(String),
}

/// Signs the requests to the Messages API, and reads their answers.
pub trait Signer: Send + Sync {
    /// The sign-in of one `POST /v1/messages…`, from its headers.
    fn sign<'a>(&'a self, headers: &'a Headers) -> futures::future::BoxFuture<'a, Signing>;
    /// The answer to a `POST /v1/messages…`: its status and headers.
    fn answered(&self, headers: &Headers, status: u16, response: &HeaderMap);
}

/// The local CA and the api.anthropic.com certificate it signed.
pub struct Certificates {
    /// The CA certificate (PEM), the file `NODE_EXTRA_CA_CERTS` names.
    pub ca_crt: PathBuf,
    /// The api.anthropic.com certificate the proxy serves.
    pub cert_chain: Vec<CertificateDer<'static>>,
    /// That certificate's private key.
    pub key: PrivateKeyDer<'static>,
}

/// Makes (once) a local CA and a certificate for api.anthropic.com signed by it.
///
/// Files already in `dir` are reused; all of them are made again when one is
/// missing or unparsable, when the leaf does not chain to the CA or match its
/// key, or when the leaf expires within 30 days.
pub fn ensure_certificates(dir: &Path) -> anyhow::Result<Certificates> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    let files = CertFiles::new(dir);
    match load_certificates(&files) {
        Ok(certificates) => return Ok(certificates),
        Err(error) => tracing::debug!("making new local certificates: {error:#}"),
    }
    write_certificates(&files, LEAF_LIFETIME)?;
    load_certificates(&files)
}

/// A running proxy. Dropping it stops it, as `close` does.
pub struct Proxy {
    /// `http://<host>:<port>`, the value for `HTTPS_PROXY`.
    pub url: String,
    /// The CA certificate (PEM) for `NODE_EXTRA_CA_CERTS`.
    pub ca_crt: PathBuf,
    stop: watch::Sender<bool>,
}

impl Proxy {
    /// Stops accepting connections and ends the open ones, streams included.
    pub fn close(&self) {
        self.stop.send_replace(true);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.close();
    }
}

/// Binds `host:port` (port 0 = any free port; `url` then names the real one) and serves until closed.
pub async fn start(
    host: IpAddr,
    port: u16,
    cert_dir: &Path,
    tap: Tap,
    signer: Option<Arc<dyn Signer>>,
) -> anyhow::Result<Proxy> {
    let upstream = tokio::task::spawn_blocking(Upstream::anthropic).await??;
    start_with_upstream(host, port, cert_dir, tap, signer, upstream).await
}

/// Where intercepted requests go. Only tests point it anywhere but api.anthropic.com.
#[derive(Clone)]
struct Upstream {
    /// `host:port` to dial.
    addr: String,
    /// The name its certificate must carry.
    name: ServerName<'static>,
    tls: Arc<ClientConfig>,
}

impl Upstream {
    fn anthropic() -> anyhow::Result<Self> {
        let mut roots = RootCertStore::empty();
        let native = rustls_native_certs::load_native_certs();
        if !native.errors.is_empty() {
            tracing::debug!("{} native certificate sources failed", native.errors.len());
        }
        roots.add_parsable_certificates(native.certs);
        // A system without a readable store still reaches the API with Mozilla's roots.
        if roots.is_empty() {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        Ok(Self {
            addr: format!("{UPSTREAM}:443"),
            name: ServerName::try_from(UPSTREAM)?,
            tls: client_config(roots)?,
        })
    }
}

async fn start_with_upstream(
    host: IpAddr,
    port: u16,
    cert_dir: &Path,
    tap: Tap,
    signer: Option<Arc<dyn Signer>>,
    upstream: Upstream,
) -> anyhow::Result<Proxy> {
    let dir = cert_dir.to_owned();
    let certificates = tokio::task::spawn_blocking(move || ensure_certificates(&dir)).await??;
    let mut tls = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certificates.cert_chain, certificates.key)?;
    // The forwarding below speaks HTTP/1.1 only, so h2 must not be negotiated.
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];

    let listener = TcpListener::bind((host, port))
        .await
        .with_context(|| format!("binding the stream proxy to port {port}"))?;
    let url = format!("http://{}", listener.local_addr()?);
    let (stop, stopped) = watch::channel(false);
    let ctx = Arc::new(Ctx {
        acceptor: TlsAcceptor::from(Arc::new(tls)),
        upstream,
        tap,
        signer,
        stopped,
    });
    spawn_until_stopped(&ctx.stopped, accept_loop(listener, ctx.clone()));
    tracing::debug!("stream proxy on {url}");
    Ok(Proxy {
        url,
        ca_crt: certificates.ca_crt,
        stop,
    })
}

struct Ctx {
    acceptor: TlsAcceptor,
    upstream: Upstream,
    tap: Tap,
    signer: Option<Arc<dyn Signer>>,
    stopped: watch::Receiver<bool>,
}

type ProxyBody = UnsyncBoxBody<Bytes, hyper::Error>;
type BoxError = Box<dyn std::error::Error + Send + Sync>;
/// What goes upstream: the client's body as it streams in, or one rewritten.
type UpBody = UnsyncBoxBody<Bytes, BoxError>;

fn streamed(body: Incoming) -> UpBody {
    body.map_err(|error| Box::new(error) as BoxError)
        .boxed_unsync()
}

fn whole(body: Bytes) -> UpBody {
    http_body_util::Full::new(body)
        .map_err(|never| match never {})
        .boxed_unsync()
}

/// Whether a request goes to the Messages API (`/v1/messages`, its
/// `count_tokens` and batches).
fn is_messages_api(method: &Method, path: &str) -> bool {
    method == Method::POST && (path == "/v1/messages" || path.starts_with("/v1/messages/"))
}

/// The request body without `metadata.user_id`, when it is JSON that has
/// one; `None` leaves the body as it was.
fn without_user_id(body: &[u8]) -> Option<Bytes> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let metadata = value.get_mut("metadata")?.as_object_mut()?;
    metadata.remove("user_id")?;
    if metadata.is_empty() {
        value.as_object_mut()?.remove("metadata");
    }
    serde_json::to_vec(&value).ok().map(Bytes::from)
}

/// The answer to a refused request: an API error Claude Code shows as it is.
fn refusal(message: &str) -> Response<ProxyBody> {
    let body = serde_json::json!({
        "type": "error",
        "error": { "type": "invalid_request_error", "message": message },
    });
    let mut response = Response::new(
        http_body_util::Full::new(Bytes::from(body.to_string()))
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *response.status_mut() = StatusCode::BAD_REQUEST;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// Every task of the proxy ends when it is closed, so nothing outlives the handle.
fn spawn_until_stopped(
    stopped: &watch::Receiver<bool>,
    task: impl Future<Output = ()> + Send + 'static,
) {
    let mut stopped = stopped.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = task => {}
            _ = stopped.wait_for(|stopped| *stopped) => {}
        }
    });
}

async fn accept_loop(listener: TcpListener, ctx: Arc<Ctx>) {
    loop {
        match listener.accept().await {
            Ok((socket, _)) => {
                // Streamed events are small writes; Nagle would hold them back.
                let _ = socket.set_nodelay(true);
                spawn_until_stopped(&ctx.stopped, serve_proxy_connection(ctx.clone(), socket));
            }
            Err(error) => {
                // Running out of descriptors is the usual cause; the pause keeps this loop from spinning.
                tracing::debug!("stream proxy accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

async fn serve_proxy_connection(ctx: Arc<Ctx>, socket: TcpStream) {
    let service = service_fn(move |request| proxy_request(ctx.clone(), request));
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .serve_connection(TokioIo::new(socket), service)
        .with_upgrades()
        .await;
}

async fn proxy_request(
    ctx: Arc<Ctx>,
    request: Request<Incoming>,
) -> Result<Response<ProxyBody>, Infallible> {
    // Plain-HTTP proxying is not needed by Claude Code; refuse it.
    if request.method() != Method::CONNECT {
        return Ok(status(StatusCode::METHOD_NOT_ALLOWED));
    }
    let Some(authority) = request.uri().authority().cloned() else {
        return Ok(status(StatusCode::BAD_REQUEST));
    };
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let port = authority.port_u16().unwrap_or(443);
    let client = hyper::upgrade::on(request);

    if host.eq_ignore_ascii_case(UPSTREAM) && port == 443 {
        let stopped = ctx.stopped.clone();
        spawn_until_stopped(&stopped, async move {
            if let Ok(client) = client.await {
                serve_intercepted(ctx, TokioIo::new(client)).await;
            }
        });
        return Ok(status(StatusCode::OK));
    }

    // The target is reached before answering, so a refused one is a 502 rather than a dropped socket.
    let target = match dial((host, port)).await {
        Ok(target) => target,
        Err(error) => {
            tracing::debug!("tunnel target unreachable: {error}");
            return Ok(status(StatusCode::BAD_GATEWAY));
        }
    };
    spawn_until_stopped(&ctx.stopped, async move {
        if let Ok(client) = client.await {
            let _ = tunnel(TokioIo::new(client), target).await;
        }
    });
    Ok(status(StatusCode::OK))
}

/// Copies bytes both ways until both sides have finished, one of them fails,
/// or one has finished and the other is quiet for [`HALF_CLOSED_IDLE`].
///
/// A client that finished sending may still be reading, so its end is passed
/// on and the answer still reaches it. But a client that is gone looks the
/// same until something is written to it, and a server may never answer that
/// end: without the limit the tunnel would keep both sockets for good.
async fn tunnel<A, B>(client: A, target: B) -> std::io::Result<()>
where
    A: AsyncRead + AsyncWrite,
    B: AsyncRead + AsyncWrite,
{
    let (client_read, client_write) = tokio::io::split(client);
    let (target_read, target_write) = tokio::io::split(target);
    let (up, up_ended) = watch::channel(false);
    let (down, down_ended) = watch::channel(false);
    tokio::try_join!(
        copy_until_end(client_read, target_write, up, down_ended),
        copy_until_end(target_read, client_write, down, up_ended),
    )?;
    Ok(())
}

/// One way of a [`tunnel`]: passes on `from`'s bytes, then its end, and says
/// so in `ended`. `other` is the other way's `ended`.
async fn copy_until_end<R, W>(
    mut from: R,
    mut to: W,
    ended: watch::Sender<bool>,
    mut other: watch::Receiver<bool>,
) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0; 8 * 1024];
    loop {
        let read = unless_idle(&mut other, from.read(&mut buffer)).await?;
        if read == 0 {
            unless_idle(&mut other, to.shutdown()).await?;
            ended.send_replace(true);
            return Ok(());
        }
        // One write at a time: what a slow reader takes of a piece counts as a byte too.
        let mut rest = &buffer[..read];
        while !rest.is_empty() {
            let written = unless_idle(&mut other, to.write(rest)).await?;
            if written == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            rest = &rest[written..];
        }
        unless_idle(&mut other, to.flush()).await?;
    }
}

/// `step`, or an error once the other way has ended and `step` then takes [`HALF_CLOSED_IDLE`].
async fn unless_idle<T>(
    other: &mut watch::Receiver<bool>,
    step: impl Future<Output = std::io::Result<T>>,
) -> std::io::Result<T> {
    let idle = async {
        let _ = other.wait_for(|ended| *ended).await;
        tokio::time::sleep(HALF_CLOSED_IDLE).await;
    };
    tokio::select! {
        biased;
        done = step => done,
        () = idle => Err(std::io::ErrorKind::TimedOut.into()),
    }
}

/// Terminates the client's TLS with the local certificate and forwards each request inside.
async fn serve_intercepted<I>(ctx: Arc<Ctx>, io: I)
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let tls = match tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, ctx.acceptor.accept(io)).await {
        Ok(Ok(tls)) => tls,
        Ok(Err(error)) => {
            tracing::debug!("client TLS handshake failed: {error}");
            return;
        }
        Err(_) => return,
    };
    let lane = Arc::new(Lane::default());
    let service = service_fn(move |request| forward(ctx.clone(), lane.clone(), request));
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .serve_connection(TokioIo::new(tls), service)
        .with_upgrades()
        .await;
}

async fn forward(
    ctx: Arc<Ctx>,
    lane: Arc<Lane>,
    mut request: Request<Incoming>,
) -> Result<Response<ProxyBody>, Infallible> {
    let api = is_messages_api(request.method(), request.uri().path());
    let seen = api.then(|| headers_of(request.headers()));
    let is_messages = request.method() == Method::POST && request.uri().path() == "/v1/messages";
    let signing = match (&ctx.signer, &seen) {
        (Some(signer), Some(seen)) => signer.sign(seen).await,
        _ => Signing::AsSent,
    };
    if let Signing::Refuse(message) = &signing {
        return Ok(refusal(message));
    }
    let sink = match (&seen, is_messages) {
        (Some(seen), true) => ask_tap(&ctx.tap, seen),
        _ => None,
    };
    let client_upgrade = is_upgrade(request.headers()).then(|| hyper::upgrade::on(&mut request));

    let (mut parts, body) = request.into_parts();
    parts.headers.remove("proxy-connection");
    parts.headers.remove(header::PROXY_AUTHORIZATION);
    parts
        .headers
        .insert(header::HOST, HeaderValue::from_static(UPSTREAM));
    // The stream must reach us as text to be read.
    if sink.is_some() {
        parts.headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
    }
    // The upstream gets origin-form even when the client sent an absolute URI.
    if let Some(path) = parts.uri.path_and_query().cloned() {
        parts.uri = Uri::from(path);
    }
    parts.version = Version::HTTP_11;
    parts.extensions = Extensions::new();
    let body = match &signing {
        Signing::Bearer(token) => {
            let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) else {
                if let Some(sink) = sink {
                    end_sink(sink, true);
                }
                return Ok(refusal("The Claude Code account's token is not usable."));
            };
            parts.headers.insert(header::AUTHORIZATION, value);
            parts.headers.remove("x-api-key");
            // `metadata.user_id` names Claude Code's own account, not this one.
            let bytes = match body.collect().await {
                Ok(collected) => collected.to_bytes(),
                Err(error) => {
                    tracing::debug!("client body failed: {error}");
                    if let Some(sink) = sink {
                        end_sink(sink, true);
                    }
                    return Ok(status(StatusCode::BAD_REQUEST));
                }
            };
            let bytes = without_user_id(&bytes).unwrap_or(bytes);
            parts.headers.remove(header::TRANSFER_ENCODING);
            parts
                .headers
                .insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
            whole(bytes)
        }
        _ => streamed(body),
    };
    let upstream_request = Request::from_parts(parts, body);

    if let Some(client_upgrade) = client_upgrade {
        if let Some(sink) = sink {
            end_sink(sink, true);
        }
        return Ok(forward_upgrade(&ctx, upstream_request, client_upgrade)
            .await
            .unwrap_or_else(|error| {
                tracing::debug!("upstream upgrade failed: {error:#}");
                status(StatusCode::BAD_GATEWAY)
            }));
    }

    let response = match send(&ctx, &lane, upstream_request).await {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!("upstream request failed: {error:#}");
            if let Some(sink) = sink {
                end_sink(sink, true);
            }
            return Ok(status(StatusCode::BAD_GATEWAY));
        }
    };
    let (parts, body) = response.into_parts();
    if let (Some(signer), Some(seen)) = (&ctx.signer, &seen) {
        let answered = catch_unwind(AssertUnwindSafe(|| {
            signer.answered(seen, parts.status.as_u16(), &parts.headers)
        }));
        if answered.is_err() {
            tracing::debug!("stream signer panicked");
        }
    }
    let body = match sink {
        Some(sink) if is_event_stream(&parts.headers) => TapBody::new(body, sink).boxed_unsync(),
        Some(sink) => {
            end_sink(sink, true);
            body.boxed_unsync()
        }
        None => body.boxed_unsync(),
    };
    lane.heard();
    let body = body.map_frame(move |frame| {
        lane.heard();
        frame
    });
    Ok(Response::from_parts(parts, body.boxed_unsync()))
}

/// The upstream connection that serves one client connection's requests, in
/// the order the client sends them, so keep-alive on one side is keep-alive on the other.
#[derive(Default)]
struct Lane {
    kept: Mutex<Option<SendRequest<UpBody>>>,
    /// When the upstream last sent something, by the clock on the wall: the
    /// other one stands still while the computer sleeps.
    heard: AtomicU64,
}

impl Lane {
    async fn sender(&self, ctx: &Ctx) -> anyhow::Result<SendRequest<UpBody>> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let idle = now_ms().saturating_sub(self.heard.load(Ordering::Relaxed));
        if let Some(mut sender) = kept
            && u128::from(idle) < REUSE_WITHIN.as_millis()
            && sender.ready().await.is_ok()
        {
            return Ok(sender);
        }
        let sender = open_upstream(ctx).await?;
        self.heard();
        Ok(sender)
    }

    fn keep(&self, sender: SendRequest<UpBody>) {
        if !sender.is_closed() {
            *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        }
    }

    fn heard(&self) {
        self.heard.store(now_ms(), Ordering::Relaxed);
    }
}

async fn send(
    ctx: &Ctx,
    lane: &Lane,
    mut request: Request<UpBody>,
) -> anyhow::Result<Response<Incoming>> {
    // An idle connection the upstream just closed hands the request back
    // unsent; one more try on a new connection covers that race.
    let mut retried = false;
    loop {
        let mut sender = lane.sender(ctx).await?;
        let response = sender.try_send_request(request);
        lane.keep(sender);
        match response.await {
            Ok(response) => return Ok(response),
            Err(mut error) => match error.take_message() {
                Some(unsent) if !retried => {
                    retried = true;
                    request = unsent;
                }
                _ => return Err(error.into_error().into()),
            },
        }
    }
}

/// Connects to the first of `addresses` that answers, each for up to
/// [`ADDRESS_TIMEOUT`], the last for as long as the caller waits.
async fn reach(addresses: Vec<SocketAddr>) -> std::io::Result<TcpStream> {
    let last = addresses.len().saturating_sub(1);
    let mut failed = std::io::Error::from(std::io::ErrorKind::AddrNotAvailable);
    for (index, address) in addresses.into_iter().enumerate() {
        let connect = TcpStream::connect(address);
        let connected = if index == last {
            connect.await
        } else {
            tokio::time::timeout(ADDRESS_TIMEOUT, connect)
                .await
                .unwrap_or_else(|late| Err(late.into()))
        };
        match connected {
            Ok(tcp) => return Ok(tcp),
            Err(error) => failed = error,
        }
    }
    Err(failed)
}

/// Connects within [`CONNECT_TIMEOUT`], and notices when the other side is gone.
async fn dial(addr: impl ToSocketAddrs) -> std::io::Result<TcpStream> {
    let connected = async { reach(tokio::net::lookup_host(addr).await?.collect()).await };
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, connected).await??;
    let _ = tcp.set_nodelay(true);
    let socket = SockRef::from(&tcp);
    let probes = TcpKeepalive::new()
        .with_time(PROBE_AFTER)
        .with_interval(PROBE_EVERY)
        .with_retries(PROBES);
    if let Err(error) = socket.set_tcp_keepalive(&probes) {
        tracing::debug!("no keep-alive on a connection: {error}");
    }
    Ok(tcp)
}

async fn connect_upstream(upstream: &Upstream) -> anyhow::Result<TlsStream<TcpStream>> {
    let connected = async {
        let tcp = dial(upstream.addr.as_str()).await?;
        #[cfg(target_os = "linux")]
        if let Err(error) = SockRef::from(&tcp).set_tcp_user_timeout(Some(UNCONFIRMED)) {
            tracing::debug!("no limit for unconfirmed data on a connection: {error}");
        }
        TlsConnector::from(upstream.tls.clone())
            .connect(upstream.name.clone(), tcp)
            .await
    };
    Ok(tokio::time::timeout(CONNECT_TIMEOUT, connected).await??)
}

async fn open_upstream(ctx: &Ctx) -> anyhow::Result<SendRequest<UpBody>> {
    let io = connect_upstream(&ctx.upstream).await?;
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
    spawn_until_stopped(&ctx.stopped, async move {
        if let Err(error) = connection.await {
            tracing::debug!("upstream connection failed: {error}");
        }
    });
    Ok(sender)
}

/// WebSockets and other upgrades to api.anthropic.com: after the upstream
/// switches protocols, bytes are forwarded as they are, both ways.
async fn forward_upgrade(
    ctx: &Ctx,
    request: Request<UpBody>,
    client: OnUpgrade,
) -> anyhow::Result<Response<ProxyBody>> {
    // An upgraded connection is never reused, so it gets its own.
    let io = connect_upstream(&ctx.upstream).await?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
    spawn_until_stopped(&ctx.stopped, async move {
        let _ = connection.with_upgrades().await;
    });
    let mut response = sender.send_request(request).await?;
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Ok(response.map(|body| body.boxed_unsync()));
    }
    let upstream = hyper::upgrade::on(&mut response);
    spawn_until_stopped(&ctx.stopped, async move {
        if let (Ok(client), Ok(upstream)) = tokio::join!(client, upstream) {
            let _ = tunnel(TokioIo::new(client), TokioIo::new(upstream)).await;
        }
    });
    Ok(response.map(|_| empty()))
}

fn headers_of(headers: &HeaderMap) -> Headers {
    let mut seen = Headers::new();
    for (name, value) in headers {
        seen.entry(name.as_str().to_owned())
            .or_insert_with(|| String::from_utf8_lossy(value.as_bytes()).into_owned());
    }
    seen
}

fn ask_tap(tap: &Tap, seen: &Headers) -> Option<Box<dyn Sink>> {
    // A panicking tap leaves the request alone rather than taking the connection down.
    catch_unwind(AssertUnwindSafe(|| tap(seen))).unwrap_or_else(|_| {
        tracing::debug!("stream tap panicked");
        None
    })
}

fn is_upgrade(headers: &HeaderMap) -> bool {
    headers.contains_key(header::UPGRADE)
        && headers.get_all(header::CONNECTION).iter().any(|value| {
            value.to_str().is_ok_and(|value| {
                value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
            })
        })
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"))
}

fn empty() -> ProxyBody {
    Empty::<Bytes>::new()
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn status(code: StatusCode) -> Response<ProxyBody> {
    let mut response = Response::new(empty());
    *response.status_mut() = code;
    response
}

fn sink_event(sink: &mut Box<dyn Sink>, event: Value) {
    if catch_unwind(AssertUnwindSafe(|| sink.event(event))).is_err() {
        tracing::debug!("stream sink panicked");
    }
}

fn end_sink(mut sink: Box<dyn Sink>, aborted: bool) {
    let ended = catch_unwind(AssertUnwindSafe(move || {
        sink.end(aborted);
        drop(sink);
    }));
    if ended.is_err() {
        tracing::debug!("stream sink panicked");
    }
}

/// The body of a tapped event stream. Each chunk goes on to the client first
/// and is read on the next poll, so the sink never delays the bytes; the sink
/// hears the end once, from here or from `Drop` when the client goes away.
struct TapBody {
    inner: Incoming,
    sink: Option<Box<dyn Sink>>,
    parser: SseParser,
    /// The chunk last handed on, not yet read.
    unread: Option<Bytes>,
    /// The upstream body ended cleanly.
    complete: bool,
}

impl TapBody {
    fn new(inner: Incoming, sink: Box<dyn Sink>) -> Self {
        Self {
            inner,
            sink: Some(sink),
            parser: SseParser::default(),
            unread: None,
            complete: false,
        }
    }

    fn read_unread(&mut self) {
        if let (Some(chunk), Some(sink)) = (self.unread.take(), self.sink.as_mut()) {
            self.parser.push(&chunk, |event| sink_event(sink, event));
        }
    }

    fn finish(&mut self) {
        self.read_unread();
        if let Some(sink) = self.sink.take() {
            // A body of known length may be dropped without a last empty poll once it is all read.
            let aborted = !(self.complete || self.inner.is_end_stream());
            end_sink(sink, aborted);
        }
    }
}

impl Body for TapBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let this = &mut *self;
        this.read_unread();
        match ready!(Pin::new(&mut this.inner).poll_frame(cx)) {
            Some(Ok(frame)) => {
                if let Some(data) = frame.data_ref() {
                    this.unread = Some(data.clone());
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Some(Err(error)) => {
                this.finish();
                Poll::Ready(Some(Err(error)))
            }
            None => {
                this.complete = true;
                this.finish();
                Poll::Ready(None)
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for TapBody {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Splits a server-sent event stream into parsed `data:` payloads.
///
/// Events end at a blank line (`\r?\n\r?\n`); the `data:` lines of an event
/// are joined with `\n` and parsed as JSON. Anything else (comments, other
/// fields, `[DONE]`, data that is not JSON) is skipped. It works on bytes, so
/// a character split across chunks is whole by the time its event is parsed.
#[derive(Default)]
struct SseParser {
    buffer: Vec<u8>,
    /// Where the next search for a separator starts, so a long event is not rescanned per chunk.
    scanned: usize,
}

impl SseParser {
    fn push(&mut self, chunk: &[u8], mut on_data: impl FnMut(Value)) {
        self.buffer.extend_from_slice(chunk);
        let mut consumed = 0;
        while let Some((at, next)) = find_separator(&self.buffer, consumed, self.scanned) {
            if let Some(value) = parse_event(&self.buffer[consumed..at]) {
                on_data(value);
            }
            consumed = next;
            self.scanned = next;
        }
        self.buffer.drain(..consumed);
        // A separator may have begun in the last two bytes.
        self.scanned = self.buffer.len().saturating_sub(2);
        if self.buffer.len() > MAX_EVENT_BYTES {
            tracing::debug!("stream event too large; skipped");
            self.buffer.clear();
            self.scanned = 0;
        }
    }
}

/// Finds the first `\r?\n\r?\n` whose `\n` is at or after `from`; returns its start and end.
fn find_separator(buffer: &[u8], event_start: usize, from: usize) -> Option<(usize, usize)> {
    let from = from.max(event_start);
    let mut i = from + buffer.get(from..)?.iter().position(|&b| b == b'\n')?;
    loop {
        let end = match (buffer.get(i + 1), buffer.get(i + 2)) {
            (Some(b'\n'), _) => Some(i + 2),
            (Some(b'\r'), Some(b'\n')) => Some(i + 3),
            _ => None,
        };
        if let Some(end) = end {
            let start = if i > event_start && buffer[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            return Some((start, end));
        }
        i += 1 + buffer.get(i + 1..)?.iter().position(|&b| b == b'\n')?;
    }
}

fn parse_event(raw: &[u8]) -> Option<Value> {
    let mut data = Vec::new();
    let mut lines = 0;
    for line in raw.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(value) = line.strip_prefix(b"data:") {
            if lines > 0 {
                data.push(b'\n');
            }
            data.extend_from_slice(value.trim_ascii_start());
            lines += 1;
        }
    }
    if data.is_empty() {
        return None;
    }
    serde_json::from_slice(&data).ok()
}

/// The ring provider, built here rather than taken from a process default.
///
/// rustls deprecated it for lacking post-quantum key exchange, but it needs no
/// C toolchain, unlike aws-lc-rs; the upstream leg therefore uses classical
/// key exchange (X25519 or P-256).
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn client_config(roots: RootCertStore) -> anyhow::Result<Arc<ClientConfig>> {
    let mut config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

struct CertFiles {
    ca_crt: PathBuf,
    ca_key: PathBuf,
    leaf_crt: PathBuf,
    leaf_key: PathBuf,
}

impl CertFiles {
    fn new(dir: &Path) -> Self {
        Self {
            ca_crt: dir.join("ca.crt"),
            ca_key: dir.join("ca.key"),
            leaf_crt: dir.join("leaf.crt"),
            leaf_key: dir.join("leaf.key"),
        }
    }
}

fn load_certificates(files: &CertFiles) -> anyhow::Result<Certificates> {
    let ca = CertificateDer::from_pem_file(&files.ca_crt).context("reading ca.crt")?;
    PrivateKeyDer::from_pem_file(&files.ca_key).context("reading ca.key")?;
    let leaf = CertificateDer::from_pem_file(&files.leaf_crt).context("reading leaf.crt")?;
    let key = PrivateKeyDer::from_pem_file(&files.leaf_key).context("reading leaf.key")?;
    let provider = provider();
    // A key that is not the leaf's would fail every handshake.
    CertifiedKey::from_der(vec![leaf.clone()], key.clone_key(), &provider)
        .context("leaf.key does not match leaf.crt")?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    for at in [now, now + RENEW_BEFORE] {
        verify_leaf(&ca, &leaf, UnixTime::since_unix_epoch(at), &provider)
            .context("leaf.crt is not valid for the CA, now and for the next 30 days")?;
    }
    Ok(Certificates {
        ca_crt: files.ca_crt.clone(),
        cert_chain: vec![leaf],
        key,
    })
}

fn verify_leaf(
    ca: &CertificateDer<'static>,
    leaf: &CertificateDer<'_>,
    at: UnixTime,
    provider: &Arc<CryptoProvider>,
) -> anyhow::Result<()> {
    let mut roots = RootCertStore::empty();
    roots.add(ca.clone())?;
    let verifier =
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build()?;
    verifier.verify_server_cert(leaf, &[], &ServerName::try_from(UPSTREAM)?, &[], at)?;
    Ok(())
}

fn write_certificates(files: &CertFiles, leaf_lifetime: time::Duration) -> anyhow::Result<()> {
    let now = time::OffsetDateTime::now_utc();
    // A day of slack keeps a client whose clock runs a little behind from refusing them.
    let not_before = now - time::Duration::days(1);

    let ca_key = KeyPair::generate()?;
    let mut ca = CertificateParams::default();
    ca.distinguished_name = DistinguishedName::new();
    ca.distinguished_name.push(DnType::CommonName, CA_NAME);
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca.not_before = not_before;
    ca.not_after = now + CA_LIFETIME;
    let ca_cert = ca.self_signed(&ca_key)?;

    let leaf_key = KeyPair::generate()?;
    let mut leaf = CertificateParams::new(vec![UPSTREAM.to_owned()])?;
    leaf.distinguished_name = DistinguishedName::new();
    leaf.distinguished_name.push(DnType::CommonName, UPSTREAM);
    leaf.is_ca = IsCa::ExplicitNoCa;
    leaf.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.use_authority_key_identifier_extension = true;
    leaf.not_before = not_before;
    leaf.not_after = now + leaf_lifetime;
    let leaf_cert = leaf.signed_by(&leaf_key, &Issuer::new(ca, &ca_key))?;

    write_file(&files.ca_key, &ca_key.serialize_pem(), 0o600)?;
    write_file(&files.ca_crt, &ca_cert.pem(), 0o644)?;
    write_file(&files.leaf_key, &leaf_key.serialize_pem(), 0o600)?;
    write_file(&files.leaf_crt, &leaf_cert.pem(), 0o644)?;
    Ok(())
}

/// Writes through a new file renamed into place, so a reader never sees half a
/// file and a key is never readable by others, not even for a moment.
fn write_file(path: &Path, contents: &str, mode: u32) -> anyhow::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let _ = fs::remove_file(&temporary);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)
        .with_context(|| format!("creating {}", temporary.display()))?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::AtomicUsize;

    use http_body_util::Full;
    use http_body_util::channel::Channel;
    use tokio::sync::Notify;

    use super::*;

    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// An event stream cut mid-event and mid-character (the two bytes of "á").
    const STREAM: &[&[u8]] = &[
        b"event: message_start\r\ndata: {\"type\":\"message_start\"}\r\n\r\n: ping\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"Ol",
        b"\xc3",
        b"\xa1\"}}\n",
        b"\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\ndata: [DONE]\n\n",
    ];

    fn expected_events() -> Vec<Value> {
        vec![
            serde_json::json!({"type": "message_start"}),
            serde_json::json!({"type": "content_block_delta", "delta": {"text": "Olá"}}),
            serde_json::json!({"type": "message_stop"}),
        ]
    }

    fn parse_all(chunks: &[&[u8]]) -> Vec<Value> {
        let mut parser = SseParser::default();
        let mut events = Vec::new();
        for chunk in chunks {
            parser.push(chunk, |event| events.push(event));
        }
        events
    }

    #[test]
    fn sse_parser_reads_events_split_across_chunks() {
        assert_eq!(parse_all(STREAM), expected_events());
        let whole = STREAM.concat();
        for size in [1, 2, 3, 5, 7] {
            let chunks: Vec<&[u8]> = whole.chunks(size).collect();
            assert_eq!(parse_all(&chunks), expected_events(), "chunks of {size}");
        }
    }

    #[test]
    fn sse_parser_accepts_crlf_and_lf_separators() {
        let mixed: &[u8] =
            b"data: {\"a\":1}\n\ndata: {\"a\":2}\r\n\r\ndata: {\"a\":3}\r\n\ndata: {\"a\":4}\n\r\n";
        let expected: Vec<Value> = (1..=4).map(|a| serde_json::json!({"a": a})).collect();
        assert_eq!(parse_all(&[mixed]), expected);
        let split: Vec<&[u8]> = mixed.chunks(1).collect();
        assert_eq!(parse_all(&split), expected);
        // Without its blank line the last event is not over yet.
        assert_eq!(
            parse_all(&[b"data: {\"a\":1}\n\ndata: {\"a\":2}\r\n"]),
            expected[..1]
        );
    }

    #[test]
    fn sse_parser_joins_multiline_data() {
        let stream: &[u8] = b"event: x\ndata: {\"a\":\ndata:  [1,\r\ndata:2]}\n\n";
        assert_eq!(parse_all(&[stream]), vec![serde_json::json!({"a": [1, 2]})]);
    }

    #[test]
    fn sse_parser_skips_done_non_json_and_comments() {
        let stream: &[u8] = b": comment\n\ndata: [DONE]\n\ndata: not json\n\nevent: ping\n\ndata:\n\nid: 1\nretry: 10\n\n: {\"a\":1}\n\ndata: {\"b\":2}\n\n";
        assert_eq!(parse_all(&[stream]), vec![serde_json::json!({"b": 2})]);
    }

    #[test]
    fn sse_parser_drops_an_oversized_event() {
        let mut parser = SseParser::default();
        let mut events = Vec::new();
        let filler = vec![b'x'; 1 << 20];
        for _ in 0..=(MAX_EVENT_BYTES >> 20) {
            parser.push(&filler, |event| events.push(event));
        }
        assert!(parser.buffer.len() <= MAX_EVENT_BYTES);
        parser.push(b"\n\ndata: {\"a\":1}\n\n", |event| events.push(event));
        assert_eq!(events, vec![serde_json::json!({"a": 1})]);
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn read_files(dir: &Path) -> Vec<Vec<u8>> {
        ["ca.crt", "ca.key", "leaf.crt", "leaf.key"]
            .iter()
            .map(|name| fs::read(dir.join(name)).unwrap())
            .collect()
    }

    fn verifier_for(ca_crt: &Path) -> Arc<WebPkiServerVerifier> {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_file(ca_crt).unwrap())
            .unwrap();
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .unwrap()
    }

    fn unix_after(delay: Duration) -> UnixTime {
        UnixTime::since_unix_epoch(SystemTime::now().duration_since(UNIX_EPOCH).unwrap() + delay)
    }

    fn api_name() -> ServerName<'static> {
        ServerName::try_from(UPSTREAM).unwrap()
    }

    #[test]
    fn certificates_are_made_once_with_private_modes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("certs");
        let first = ensure_certificates(&dir).unwrap();
        assert_eq!(first.ca_crt, dir.join("ca.crt"));
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("ca.key")), 0o600);
        assert_eq!(mode(&dir.join("leaf.key")), 0o600);
        let pem = fs::read_to_string(&first.ca_crt).unwrap();
        assert!(pem.starts_with("-----BEGIN CERTIFICATE-----"));
        let ca = CertificateDer::from_pem_file(&first.ca_crt).unwrap();
        assert!(ca.windows(CA_NAME.len()).any(|w| w == CA_NAME.as_bytes()));

        let files = read_files(&dir);
        let second = ensure_certificates(&dir).unwrap();
        assert_eq!(read_files(&dir), files);
        assert_eq!(second.cert_chain, first.cert_chain);
        assert_eq!(second.key.secret_der(), first.key.secret_der());
        assert!(!dir.join("ca.key.tmp").exists());
    }

    #[test]
    fn certificates_are_remade_when_a_file_is_missing_or_broken() {
        let dir = tempfile::tempdir().unwrap();
        ensure_certificates(dir.path()).unwrap();
        let original = read_files(dir.path());

        fs::remove_file(dir.path().join("leaf.key")).unwrap();
        ensure_certificates(dir.path()).unwrap();
        let remade = read_files(dir.path());
        for (before, after) in original.iter().zip(&remade) {
            assert_ne!(before, after);
        }

        fs::write(dir.path().join("ca.crt"), "not a certificate").unwrap();
        let certificates = ensure_certificates(dir.path()).unwrap();
        assert_ne!(read_files(dir.path())[0], remade[0]);
        verifier_for(&certificates.ca_crt)
            .verify_server_cert(
                &certificates.cert_chain[0],
                &[],
                &api_name(),
                &[],
                unix_after(Duration::ZERO),
            )
            .unwrap();
    }

    #[test]
    fn certificates_are_remade_when_the_leaf_expires_soon() {
        let dir = tempfile::tempdir().unwrap();
        write_certificates(&CertFiles::new(dir.path()), time::Duration::days(10)).unwrap();
        let expiring = read_files(dir.path());
        let certificates = ensure_certificates(dir.path()).unwrap();
        assert_ne!(read_files(dir.path())[2], expiring[2]);
        verifier_for(&certificates.ca_crt)
            .verify_server_cert(
                &certificates.cert_chain[0],
                &[],
                &api_name(),
                &[],
                unix_after(RENEW_BEFORE + Duration::from_secs(86_400)),
            )
            .unwrap();
    }

    #[test]
    fn leaf_verifies_against_the_ca_for_the_api_name_only() {
        let dir = tempfile::tempdir().unwrap();
        let certificates = ensure_certificates(dir.path()).unwrap();
        let verifier = verifier_for(&certificates.ca_crt);
        let leaf = &certificates.cert_chain[0];
        let now = unix_after(Duration::ZERO);
        verifier
            .verify_server_cert(leaf, &[], &api_name(), &[], now)
            .unwrap();
        let other = ServerName::try_from("example.com").unwrap();
        assert!(
            verifier
                .verify_server_cert(leaf, &[], &other, &[], now)
                .is_err()
        );

        // Another CA does not vouch for it.
        let elsewhere = tempfile::tempdir().unwrap();
        let other_ca = ensure_certificates(elsewhere.path()).unwrap().ca_crt;
        assert!(
            verifier_for(&other_ca)
                .verify_server_cert(leaf, &[], &api_name(), &[], now)
                .is_err()
        );
    }

    // ---- Proxy ----

    #[derive(Clone, Default)]
    struct Record {
        events: Arc<Mutex<Vec<Value>>>,
        ends: Arc<Mutex<Vec<bool>>>,
        ended: Arc<Notify>,
        taps: Arc<Mutex<Vec<Headers>>>,
    }

    impl Record {
        fn events(&self) -> Vec<Value> {
            self.events.lock().unwrap().clone()
        }

        fn ends(&self) -> Vec<bool> {
            self.ends.lock().unwrap().clone()
        }

        fn taps(&self) -> Vec<Headers> {
            self.taps.lock().unwrap().clone()
        }

        async fn wait_end(&self) {
            tokio::time::timeout(Duration::from_secs(5), self.ended.notified())
                .await
                .expect("the sink was not ended");
        }
    }

    struct RecordSink(Record);

    impl Sink for RecordSink {
        fn event(&mut self, event: Value) {
            self.0.events.lock().unwrap().push(event);
        }

        fn end(&mut self, aborted: bool) {
            self.0.ends.lock().unwrap().push(aborted);
            self.0.ended.notify_one();
        }
    }

    struct PanickingSink(Arc<AtomicUsize>);

    impl Sink for PanickingSink {
        fn event(&mut self, _: Value) {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("test sink panics on purpose");
        }

        fn end(&mut self, _: bool) {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("test sink panics on purpose");
        }
    }

    /// Taps a request whose `x-tap` header is `yes`.
    fn recording_tap(record: &Record) -> Tap {
        let record = record.clone();
        Arc::new(move |headers: &Headers| {
            record.taps.lock().unwrap().push(headers.clone());
            (headers.get("x-tap").map(String::as_str) == Some("yes"))
                .then(|| Box::new(RecordSink(record.clone())) as Box<dyn Sink>)
        })
    }

    fn unreachable_upstream() -> Upstream {
        Upstream {
            addr: "127.0.0.1:1".to_owned(),
            name: api_name(),
            tls: client_config(RootCertStore::empty()).unwrap(),
        }
    }

    type TestBody = UnsyncBoxBody<Bytes, std::io::Error>;

    fn full(body: impl Into<Bytes>) -> TestBody {
        Full::new(body.into())
            .map_err(|never| match never {})
            .boxed_unsync()
    }

    /// A stand-in for api.anthropic.com, with a certificate from its own test CA.
    /// It reports what it received in `x-seen-*` headers.
    async fn test_upstream(dir: &Path) -> Upstream {
        let certificates = ensure_certificates(dir).unwrap();
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_file(&certificates.ca_crt).unwrap())
            .unwrap();
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certificates.cert_chain, certificates.key)
            .unwrap();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(tls), service_fn(upstream_handler))
                        .with_upgrades()
                        .await;
                });
            }
        });
        Upstream {
            addr: addr.to_string(),
            name: api_name(),
            tls: client_config(roots).unwrap(),
        }
    }

    /// `/v1/messages` streams `STREAM` (`?drop=1`: cut after two chunks;
    /// `?json=1`: JSON instead; `?length=1`: in one piece with a
    /// `content-length`), `/echo-upgrade` switches to an echo, and
    /// anything else answers JSON.
    async fn upstream_handler(
        mut request: Request<Incoming>,
    ) -> Result<Response<TestBody>, Infallible> {
        let header = |name: &str| {
            request
                .headers()
                .get(name)
                .map(|value| value.to_str().unwrap().to_owned())
        };
        let proxy_authorization = match header("proxy-authorization") {
            Some(_) => "present",
            None => "absent",
        };
        let seen = [
            (
                "x-seen-accept-encoding",
                header("accept-encoding").unwrap_or_default(),
            ),
            ("x-seen-host", header("host").unwrap_or_default()),
            ("x-seen-proxy-authorization", proxy_authorization.to_owned()),
            ("x-seen-path", request.uri().to_string()),
            (
                "x-seen-authorization",
                header("authorization").unwrap_or_default(),
            ),
        ];
        let path = request.uri().path().to_owned();
        let query = request.uri().query().unwrap_or_default().to_owned();
        let mut builder = Response::builder();
        for (name, value) in seen {
            builder = builder.header(name, value);
        }

        if path == "/echo-upgrade" {
            let client = hyper::upgrade::on(&mut request);
            tokio::spawn(async move {
                let mut io = TokioIo::new(client.await.unwrap());
                let mut buffer = [0u8; 1024];
                loop {
                    let n = io.read(&mut buffer).await.unwrap_or(0);
                    if n == 0 || io.write_all(&buffer[..n]).await.is_err() {
                        break;
                    }
                }
            });
            return Ok(builder
                .status(StatusCode::SWITCHING_PROTOCOLS)
                .header("connection", "upgrade")
                .header("upgrade", "test-echo")
                .body(full(""))
                .unwrap());
        }

        let body = request.into_body().collect().await.unwrap().to_bytes();
        builder = builder.header("x-seen-body", String::from_utf8(body.to_vec()).unwrap());
        if query == "limit=1" {
            return Ok(builder
                .status(StatusCode::TOO_MANY_REQUESTS)
                .header("content-type", "application/json")
                .header("anthropic-ratelimit-unified-status", "rejected")
                .header(
                    "anthropic-ratelimit-unified-representative-claim",
                    "five_hour",
                )
                .header("anthropic-ratelimit-unified-reset", "1900000000")
                .body(full(r#"{"type":"error"}"#))
                .unwrap());
        }
        if path != "/v1/messages" || query == "json=1" {
            return Ok(builder
                .header("content-type", "application/json")
                .body(full(r#"{"ok":true}"#))
                .unwrap());
        }
        if query == "length=1" {
            return Ok(builder
                .header("content-type", "text/event-stream")
                .header("content-length", STREAM.concat().len())
                .body(full(STREAM.concat()))
                .unwrap());
        }
        let drop_midway = query == "drop=1";
        let (mut sender, body) = Channel::<Bytes, std::io::Error>::new(1);
        tokio::spawn(async move {
            for (index, chunk) in STREAM.iter().enumerate() {
                if drop_midway && index == 2 {
                    sender.abort(std::io::Error::other("upstream drops the stream"));
                    return;
                }
                if sender.send_data(Bytes::from_static(chunk)).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        Ok(builder
            .header("content-type", "text/event-stream; charset=utf-8")
            .body(body.boxed_unsync())
            .unwrap())
    }

    fn proxy_addr(proxy: &Proxy) -> SocketAddr {
        proxy.url.strip_prefix("http://").unwrap().parse().unwrap()
    }

    async fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        String::from_utf8(head).unwrap()
    }

    async fn connect_through(proxy: &Proxy, target: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(proxy_addr(proxy)).await.unwrap();
        let request = format!("CONNECT {target} HTTP/1.1\r\nhost: {target}\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let head = read_head(&mut stream).await;
        // RFC 9110 forbids a body framing header on a 2xx answer to CONNECT.
        if head.starts_with("HTTP/1.1 200") {
            let lowercase = head.to_ascii_lowercase();
            assert!(!lowercase.contains("content-length"), "{head}");
            assert!(!lowercase.contains("transfer-encoding"), "{head}");
        }
        (stream, head)
    }

    /// A client that trusts only the proxy's CA, as `claude` does through `NODE_EXTRA_CA_CERTS`.
    async fn intercepted_client(proxy: &Proxy) -> SendRequest<Full<Bytes>> {
        let (stream, head) = connect_through(proxy, "api.anthropic.com:443").await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_file(&proxy.ca_crt).unwrap())
            .unwrap();
        let tls = TlsConnector::from(client_config(roots).unwrap())
            .connect(api_name(), stream)
            .await
            .unwrap();
        let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .unwrap();
        tokio::spawn(async move {
            let _ = connection.with_upgrades().await;
        });
        sender
    }

    fn messages_request(path: &str, tap: bool) -> Request<Full<Bytes>> {
        Request::post(path)
            .header("host", UPSTREAM)
            .header("content-type", "application/json")
            .header("accept-encoding", "gzip, br")
            .header("proxy-authorization", "Basic dGVzdDp0ZXN0")
            .header("X-Custom-Case", "first")
            .header("x-custom-case", "second")
            .header("x-tap", if tap { "yes" } else { "no" })
            .body(Full::new(Bytes::from_static(br#"{"model":"test"}"#)))
            .unwrap()
    }

    fn seen(response: &Response<Incoming>, name: &str) -> String {
        response.headers()[name].to_str().unwrap().to_owned()
    }

    async fn start_test_proxy(tap: Tap, upstream: Upstream) -> (Proxy, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let proxy = start_with_upstream(LOCAL, 0, &dir.path().join("proxy"), tap, None, upstream)
            .await
            .unwrap();
        (proxy, dir)
    }

    async fn start_with_test_upstream(tap: Tap) -> (Proxy, Vec<tempfile::TempDir>) {
        let upstream_dir = tempfile::tempdir().unwrap();
        let upstream = test_upstream(upstream_dir.path()).await;
        let (proxy, proxy_dir) = start_test_proxy(tap, upstream).await;
        (proxy, vec![upstream_dir, proxy_dir])
    }

    #[tokio::test]
    async fn other_targets_are_tunneled_byte_for_byte() {
        let echo = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = echo.accept().await.unwrap();
            let (mut read, mut write) = socket.split();
            tokio::io::copy(&mut read, &mut write).await.unwrap();
        });
        let record = Record::default();
        let (proxy, _dir) = start_test_proxy(recording_tap(&record), unreachable_upstream()).await;

        let (mut tunnel, head) = connect_through(&proxy, &echo_addr.to_string()).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let payload: Vec<u8> = (0..=255u8).cycle().take(256 * 1024).collect();
        let (mut read, mut write) = tunnel.split();
        let send = async {
            write.write_all(&payload).await.unwrap();
            write.shutdown().await.unwrap();
        };
        let mut echoed = Vec::new();
        let (_, received) = tokio::join!(send, read.read_to_end(&mut echoed));
        received.unwrap();
        assert_eq!(echoed, payload);
        assert!(record.taps().is_empty());
    }

    /// A tunnel between two pipes: the client's end, the server's end, and how it ended.
    fn piped_tunnel() -> (
        tokio::io::DuplexStream,
        tokio::io::DuplexStream,
        tokio::task::JoinHandle<std::io::Result<()>>,
    ) {
        let (client, client_end) = tokio::io::duplex(1024);
        let (target, target_end) = tokio::io::duplex(1024);
        (client, target, tokio::spawn(tunnel(client_end, target_end)))
    }

    /// How long until the tunnel ends, on the test's paused clock; a tunnel
    /// that never does fails here.
    async fn ends_after(
        tunnel: tokio::task::JoinHandle<std::io::Result<()>>,
    ) -> (Duration, std::io::Result<()>) {
        let start = tokio::time::Instant::now();
        let ended = tokio::time::timeout(Duration::from_secs(86_400), tunnel)
            .await
            .expect("the tunnel never ended")
            .unwrap();
        (start.elapsed(), ended)
    }

    #[tokio::test(start_paused = true)]
    async fn a_tunnel_ends_when_its_client_is_gone_and_the_server_says_nothing() {
        let (client, mut target, tunnel) = piped_tunnel();
        drop(client);
        let mut rest = Vec::new();
        // The server hears that the client finished, and leaves it at that.
        assert_eq!(target.read(&mut [0; 8]).await.unwrap(), 0);
        let (after, ended) = ends_after(tunnel).await;
        assert_eq!(after, HALF_CLOSED_IDLE);
        assert_eq!(ended.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        // Its connection is let go.
        target.read_to_end(&mut rest).await.unwrap();
        assert!(target.write_all(b"late").await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_tunnel_ends_when_its_server_is_gone_and_the_client_says_nothing() {
        let (mut client, target, tunnel) = piped_tunnel();
        drop(target);
        assert_eq!(client.read(&mut [0; 8]).await.unwrap(), 0);
        assert_eq!(ends_after(tunnel).await.0, HALF_CLOSED_IDLE);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_finished_sending_still_gets_a_slow_answer() {
        let (mut client, mut target, tunnel) = piped_tunnel();
        client.write_all(b"question").await.unwrap();
        client.shutdown().await.unwrap();
        let mut question = Vec::new();
        target.read_to_end(&mut question).await.unwrap();
        assert_eq!(question, b"question");
        // More than ten times the limit in all, and never the limit without a byte.
        for _ in 0..11 {
            tokio::time::sleep(HALF_CLOSED_IDLE - Duration::from_secs(1)).await;
            target.write_all(b"x").await.unwrap();
            assert_eq!(client.read_u8().await.unwrap(), b'x');
        }
        drop(target);
        let (after, ended) = ends_after(tunnel).await;
        assert_eq!(after, Duration::ZERO);
        ended.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_reads_slowly_still_gets_the_whole_answer() {
        // The client's pipe holds an eighth of what the tunnel reads at once, so
        // one such piece alone takes several times the limit to pass on.
        let (mut client, client_end) = tokio::io::duplex(1024);
        let (mut target, target_end) = tokio::io::duplex(64 * 1024);
        let tunnel = tokio::spawn(tunnel(client_end, target_end));
        client.shutdown().await.unwrap();
        let answer: Vec<u8> = (0..=u8::MAX).cycle().take(16 * 1024).collect();
        target.write_all(&answer).await.unwrap();
        drop(target);
        let mut taken = Vec::new();
        let mut piece = [0; 1024];
        loop {
            tokio::time::sleep(HALF_CLOSED_IDLE - Duration::from_secs(1)).await;
            match client.read(&mut piece).await.unwrap() {
                0 => break,
                read => taken.extend_from_slice(&piece[..read]),
            }
        }
        assert_eq!(taken.len(), answer.len());
        assert_eq!(taken, answer);
        tunnel.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_tunnel_with_both_sides_open_stays() {
        let (mut client, mut target, tunnel) = piped_tunnel();
        tokio::time::sleep(Duration::from_secs(86_400)).await;
        assert!(!tunnel.is_finished());
        client.write_all(b"still").await.unwrap();
        let mut heard = [0; 5];
        target.read_exact(&mut heard).await.unwrap();
        assert_eq!(&heard, b"still");
    }

    #[tokio::test(start_paused = true)]
    async fn a_tunnel_ends_when_the_side_left_open_stops_reading() {
        let (mut client, target, tunnel) = piped_tunnel();
        // More than the pipes hold, so the tunnel is left with bytes no one takes.
        let sender = tokio::spawn(async move {
            let _ = client.write_all(&[0; 64 * 1024]).await;
        });
        let (mut target_read, mut target_write) = tokio::io::split(target);
        target_write.shutdown().await.unwrap();
        assert_eq!(ends_after(tunnel).await.0, HALF_CLOSED_IDLE);
        sender.await.unwrap();
        let mut taken = Vec::new();
        target_read.read_to_end(&mut taken).await.unwrap();
        assert!(taken.len() < 64 * 1024, "{}", taken.len());
    }

    #[tokio::test]
    async fn an_unreachable_tunnel_target_is_a_502() {
        // Bound but not listening: connections are refused, and no other
        // test can take the port while it is held.
        let closed = tokio::net::TcpSocket::new_v4().unwrap();
        closed.bind((LOCAL, 0).into()).unwrap();
        let closed_addr = closed.local_addr().unwrap();
        let (proxy, _dir) =
            start_test_proxy(recording_tap(&Record::default()), unreachable_upstream()).await;
        let (_, head) = connect_through(&proxy, &closed_addr.to_string()).await;
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");
    }

    #[tokio::test]
    async fn plain_http_is_refused() {
        let (proxy, _dir) =
            start_test_proxy(recording_tap(&Record::default()), unreachable_upstream()).await;
        let mut stream = TcpStream::connect(proxy_addr(&proxy)).await.unwrap();
        stream
            .write_all(b"GET http://example.com/ HTTP/1.1\r\nhost: example.com\r\n\r\n")
            .await
            .unwrap();
        let head = read_head(&mut stream).await;
        assert!(head.starts_with("HTTP/1.1 405"), "{head}");
    }

    #[tokio::test]
    async fn a_tapped_stream_reaches_client_and_sink() {
        let record = Record::default();
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&record)).await;
        let mut client = intercepted_client(&proxy).await;

        let response = client
            .send_request(messages_request("/v1/messages?beta=true", true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(seen(&response, "x-seen-accept-encoding"), "identity");
        assert_eq!(seen(&response, "x-seen-host"), UPSTREAM);
        assert_eq!(seen(&response, "x-seen-proxy-authorization"), "absent");
        assert_eq!(seen(&response, "x-seen-path"), "/v1/messages?beta=true");
        assert_eq!(seen(&response, "x-seen-body"), r#"{"model":"test"}"#);
        assert_eq!(
            seen(&response, "content-type"),
            "text/event-stream; charset=utf-8"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, STREAM.concat());

        record.wait_end().await;
        assert_eq!(record.events(), expected_events());
        assert_eq!(record.ends(), vec![false]);
        let taps = record.taps();
        assert_eq!(taps.len(), 1);
        assert_eq!(taps[0]["x-custom-case"], "first");
        assert_eq!(taps[0]["accept-encoding"], "gzip, br");
        assert!(
            taps[0]
                .keys()
                .all(|name| *name == name.to_ascii_lowercase())
        );
    }

    #[tokio::test]
    async fn a_tapped_stream_of_known_length_ends_cleanly() {
        let record = Record::default();
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&record)).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(messages_request("/v1/messages?length=1", true))
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, STREAM.concat());
        record.wait_end().await;
        assert_eq!(record.events(), expected_events());
        assert_eq!(record.ends(), vec![false]);
    }

    #[tokio::test]
    async fn an_untapped_request_is_forwarded_without_reading() {
        let record = Record::default();
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&record)).await;
        let mut client = intercepted_client(&proxy).await;

        let response = client
            .send_request(messages_request("/v1/messages", false))
            .await
            .unwrap();
        assert_eq!(seen(&response, "x-seen-accept-encoding"), "gzip, br");
        assert_eq!(seen(&response, "x-seen-proxy-authorization"), "absent");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, STREAM.concat());
        assert_eq!(record.taps().len(), 1);

        // Only `POST /v1/messages` is offered to the tap; the connection is reused.
        for request in [
            messages_request("/v1/messages/count_tokens", true),
            Request::get("/v1/models")
                .header("host", UPSTREAM)
                .header("x-tap", "yes")
                .body(Full::new(Bytes::new()))
                .unwrap(),
        ] {
            let response = client.send_request(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_ne!(seen(&response, "x-seen-accept-encoding"), "identity");
            let body = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(body, r#"{"ok":true}"#);
        }

        assert_eq!(record.taps().len(), 1);
        assert!(record.events().is_empty());
        assert!(record.ends().is_empty());
    }

    #[tokio::test]
    async fn a_tapped_response_that_is_not_a_stream_ends_the_sink_as_aborted() {
        let record = Record::default();
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&record)).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(messages_request("/v1/messages?json=1", true))
            .await
            .unwrap();
        assert_eq!(seen(&response, "x-seen-accept-encoding"), "identity");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, r#"{"ok":true}"#);
        record.wait_end().await;
        assert!(record.events().is_empty());
        assert_eq!(record.ends(), vec![true]);
    }

    #[tokio::test]
    async fn an_upstream_that_drops_midway_ends_the_sink_as_aborted() {
        let record = Record::default();
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&record)).await;
        let mut client = intercepted_client(&proxy).await;

        let response = client
            .send_request(messages_request("/v1/messages?drop=1", true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.into_body().collect().await.is_err());

        record.wait_end().await;
        assert_eq!(record.events(), expected_events()[..1]);
        assert_eq!(record.ends(), vec![true]);
    }

    #[tokio::test]
    async fn a_panicking_sink_does_not_break_the_connection() {
        let calls = Arc::new(AtomicUsize::new(0));
        let sink_calls = calls.clone();
        let tap: Tap = Arc::new(move |_: &Headers| {
            Some(Box::new(PanickingSink(sink_calls.clone())) as Box<dyn Sink>)
        });
        let (proxy, _dirs) = start_with_test_upstream(tap).await;
        let mut client = intercepted_client(&proxy).await;

        for _ in 0..2 {
            let response = client
                .send_request(messages_request("/v1/messages", true))
                .await
                .unwrap();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(body, STREAM.concat());
        }
        // Three events and one end per stream, each of them a caught panic.
        tokio::time::timeout(Duration::from_secs(5), async {
            while calls.load(Ordering::SeqCst) < 8 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn an_upgrade_is_forwarded_byte_for_byte() {
        let (proxy, _dirs) = start_with_test_upstream(recording_tap(&Record::default())).await;
        let mut client = intercepted_client(&proxy).await;

        let request = Request::get("/echo-upgrade")
            .header("host", UPSTREAM)
            .header("connection", "upgrade")
            .header("upgrade", "test-echo")
            .body(Full::new(Bytes::new()))
            .unwrap();
        let mut response = client.send_request(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        assert_eq!(seen(&response, "upgrade"), "test-echo");
        let mut io = TokioIo::new(hyper::upgrade::on(&mut response).await.unwrap());
        let payload: Vec<u8> = (0..=255u8).collect();
        io.write_all(&payload).await.unwrap();
        let mut echoed = vec![0u8; payload.len()];
        io.read_exact(&mut echoed).await.unwrap();
        assert_eq!(echoed, payload);
    }

    #[tokio::test]
    async fn an_unreachable_upstream_is_a_502_and_ends_the_sink() {
        let record = Record::default();
        let (proxy, _dir) = start_test_proxy(recording_tap(&record), unreachable_upstream()).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(messages_request("/v1/messages", true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        record.wait_end().await;
        assert_eq!(record.ends(), vec![true]);
    }

    // Prevents: a chat that hangs for minutes after sleep or a change of Wi-Fi,
    // its request sent into a connection that is dead with nobody told.
    #[tokio::test]
    async fn a_connection_idle_for_long_gets_no_request() {
        let dir = tempfile::tempdir().unwrap();
        let no_certificate = Arc::new(rustls::server::ResolvesServerCertUsingSni::new());
        let server = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(no_certificate);
        let (_stop, stopped) = watch::channel(false);
        let mut ctx = Ctx {
            acceptor: TlsAcceptor::from(Arc::new(server)),
            upstream: test_upstream(dir.path()).await,
            tap: recording_tap(&Record::default()),
            signer: None,
            stopped,
        };
        let lane = Lane::default();
        lane.keep(lane.sender(&ctx).await.unwrap());
        // From here on only the kept connection works.
        ctx.upstream = unreachable_upstream();
        lane.keep(lane.sender(&ctx).await.expect("a fresh one is used again"));
        let long_ago = now_ms() - REUSE_WITHIN.as_millis() as u64;
        lane.heard.store(long_ago, Ordering::Relaxed);
        assert!(lane.sender(&ctx).await.is_err());
    }

    #[tokio::test]
    async fn a_connection_that_went_silent_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let upstream = test_upstream(dir.path()).await;
        let tls = connect_upstream(&upstream).await.unwrap();
        let socket = SockRef::from(tls.get_ref().0);
        assert!(socket.keepalive().unwrap());
        assert_eq!(socket.tcp_keepalive_time().unwrap(), PROBE_AFTER);
        #[cfg(target_os = "linux")]
        assert_eq!(socket.tcp_user_timeout().unwrap(), Some(UNCONFIRMED));
    }

    // Prevents: no connection at all where the first of a server's addresses
    // is dead and another one answers.
    #[tokio::test]
    async fn the_next_address_is_tried() {
        let listener = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let alive = listener.local_addr().unwrap();
        // Nothing listens on port 1.
        let dead = SocketAddr::new(alive.ip(), 1);
        let tcp = reach(vec![dead, alive]).await.unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), alive);
        assert!(reach(vec![dead]).await.is_err());
        assert!(reach(Vec::new()).await.is_err());
    }

    // Prevents: a request that waits for a server that takes the connection
    // and then says nothing.
    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_the_handshake_is_given_up() {
        let listener = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let upstream = Upstream {
            addr: listener.local_addr().unwrap().to_string(),
            ..unreachable_upstream()
        };
        let connected = tokio::time::timeout(CONNECT_TIMEOUT * 2, connect_upstream(&upstream));
        assert!(connected.await.expect("it gives up by itself").is_err());
    }

    #[tokio::test]
    async fn close_stops_the_listener() {
        let (proxy, _dir) =
            start_test_proxy(recording_tap(&Record::default()), unreachable_upstream()).await;
        let addr = proxy_addr(&proxy);
        TcpStream::connect(addr).await.unwrap();
        proxy.close();
        tokio::time::timeout(Duration::from_secs(5), async {
            while TcpStream::connect(addr).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the proxy still accepts connections");
    }

    #[derive(Default)]
    struct TestSigner {
        answer: Mutex<Option<Signing>>,
        answered: Mutex<Vec<(u16, Option<String>)>>,
    }

    impl Signer for TestSigner {
        fn sign<'a>(&'a self, _: &'a Headers) -> futures::future::BoxFuture<'a, Signing> {
            let answer = self
                .answer
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(Signing::AsSent);
            Box::pin(async move { answer })
        }

        fn answered(&self, _: &Headers, status: u16, response: &HeaderMap) {
            let limit = response
                .get("anthropic-ratelimit-unified-status")
                .map(|value| value.to_str().unwrap().to_owned());
            self.answered.lock().unwrap().push((status, limit));
        }
    }

    async fn start_signed(signing: Signing) -> (Proxy, Arc<TestSigner>, Vec<tempfile::TempDir>) {
        let upstream_dir = tempfile::tempdir().unwrap();
        let upstream = test_upstream(upstream_dir.path()).await;
        let signer = Arc::new(TestSigner::default());
        *signer.answer.lock().unwrap() = Some(signing);
        let dir = tempfile::tempdir().unwrap();
        let proxy = start_with_upstream(
            LOCAL,
            0,
            &dir.path().join("proxy"),
            recording_tap(&Record::default()),
            Some(signer.clone() as Arc<dyn Signer>),
            upstream,
        )
        .await
        .unwrap();
        (proxy, signer, vec![upstream_dir, dir])
    }

    fn signed_request(path: &str) -> Request<Full<Bytes>> {
        Request::post(path)
            .header("host", UPSTREAM)
            .header("content-type", "application/json")
            .header("authorization", "Bearer own-token")
            .body(Full::new(Bytes::from_static(
                br#"{"model":"m","metadata":{"user_id":"own-account"}}"#,
            )))
            .unwrap()
    }

    #[tokio::test]
    async fn a_request_signed_for_another_account_carries_its_token_and_no_user_id() {
        let (proxy, signer, _dirs) = start_signed(Signing::Bearer("other-token".into())).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(signed_request("/v1/messages?json=1"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            seen(&response, "x-seen-authorization"),
            "Bearer other-token"
        );
        assert_eq!(seen(&response, "x-seen-body"), r#"{"model":"m"}"#);
        assert_eq!(*signer.answered.lock().unwrap(), vec![(200, None)]);
    }

    #[tokio::test]
    async fn a_request_as_sent_keeps_its_sign_in_and_body() {
        let (proxy, signer, _dirs) = start_signed(Signing::AsSent).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(signed_request("/v1/messages/count_tokens"))
            .await
            .unwrap();
        assert_eq!(seen(&response, "x-seen-authorization"), "Bearer own-token");
        assert_eq!(
            seen(&response, "x-seen-body"),
            r#"{"model":"m","metadata":{"user_id":"own-account"}}"#
        );
        assert_eq!(signer.answered.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_refused_request_never_reaches_the_upstream() {
        let (proxy, signer, _dirs) =
            start_signed(Signing::Refuse("No token for this account.".into())).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(signed_request("/v1/messages?beta=true"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(response.headers().get("x-seen-path").is_none());
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["message"], "No token for this account.");
        assert!(signer.answered.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_signer_reads_a_usage_limit_answer_and_other_paths_pass_untouched() {
        let (proxy, signer, _dirs) = start_signed(Signing::Bearer("other-token".into())).await;
        let mut client = intercepted_client(&proxy).await;
        let response = client
            .send_request(signed_request("/v1/messages?limit=1"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let _ = response.into_body().collect().await;
        // Not the Messages API: as Claude Code sent it, and not reported.
        let response = client
            .send_request(signed_request("/api/oauth/usage"))
            .await
            .unwrap();
        assert_eq!(seen(&response, "x-seen-authorization"), "Bearer own-token");
        assert_eq!(
            *signer.answered.lock().unwrap(),
            vec![(429, Some("rejected".to_owned()))]
        );
    }

    #[test]
    fn only_a_json_body_with_a_user_id_is_rewritten() {
        assert_eq!(
            without_user_id(br#"{"a":1,"metadata":{"user_id":"x","other":2}}"#).unwrap(),
            Bytes::from_static(br#"{"a":1,"metadata":{"other":2}}"#)
        );
        assert_eq!(
            without_user_id(br#"{"metadata":{"user_id":"x"},"a":1}"#).unwrap(),
            Bytes::from_static(br#"{"a":1}"#)
        );
        assert!(without_user_id(br#"{"a":1}"#).is_none());
        assert!(without_user_id(b"not json").is_none());
    }
}
