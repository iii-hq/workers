//! The data plane: one outbound engine WebSocket per inbound connection, with
//! the RBAC [`Interceptor`](crate::interceptor) spliced into each pump half.
//!
//! This is the [`ade`](../../ade) `src/proxy.rs` pattern — `tokio::
//! select!` on the two pump halves, 1:1 frame conversion between
//! [`axum::extract::ws::Message`] and [`tokio_tungstenite::tungstenite::
//! Message`] — except: the upgrade is **authenticated first** (no upstream is
//! opened on a rejected connection), and each Text frame is routed through the
//! interceptor instead of being shuttled blindly.
//!
//! A single writer task owns each socket's sink and drains an `mpsc`, so the
//! two pump directions (and synthesized replies) never contend for a sink.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use axum::extract::ws::{CloseFrame as AxumCloseFrame, Message as AxumMessage, WebSocket};
use axum::http::{HeaderMap, Uri};
use futures_util::sink::SinkExt;
use futures_util::stream::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as TungMessage;
use tokio_tungstenite::tungstenite::protocol::CloseFrame as TungCloseFrame;
use uuid::Uuid;

use crate::interceptor::{DownstreamAction, Interceptor, Settled, UpstreamAction};
use crate::rbac::{self, ProxySession};
use crate::server::ProxyState;

/// The close code of a session the proxy ends at `rbac.session_max_age_ms`.
/// An application code (4000-4999): 1008 (policy violation) says the client
/// broke a rule, and the proxy already sends it for an endpoint a reload
/// withdrew; 1012 (service restart) says the server is restarting, and the
/// proxy already sends it when a reload changes an id it calls. A client
/// tells this one apart and reconnects at once.
pub const SESSION_EXPIRED_CLOSE_CODE: u16 = 4001;
/// The close reason sent with [`SESSION_EXPIRED_CLOSE_CODE`].
pub const SESSION_EXPIRED_REASON: &str = "session expired";

/// The close code of a session ended by `rbac-proxy::end-sessions`: its
/// credential was taken back, so signing in again is refused.
pub const SESSION_ENDED_CLOSE_CODE: u16 = 4003;
/// The close reason sent with [`SESSION_ENDED_CLOSE_CODE`].
pub const SESSION_ENDED_REASON: &str = "session ended";

/// When a session authenticated at `authenticated` must end under `rbac`:
/// `None` when no bound is set, or when it lies beyond what the clock can
/// represent.
pub fn session_deadline(rbac: &crate::rbac::RbacConfig, authenticated: Instant) -> Option<Instant> {
    rbac.session_max_age()
        .and_then(|age| authenticated.checked_add(age))
}

/// Resolves at `deadline`; never without one.
pub(crate) async fn session_expired(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Relay an authenticated `/otel` socket to the engine as is. The server
/// authenticated it before the upgrade, at `deadline`'s start. Relayed
/// telemetry is not attributed: the engine names it by the `service.name`
/// inside it (see the README). The client's query is not forwarded: it could
/// add to the upstream's own query (a namespace) and carries the proxy's
/// credentials.
pub async fn telemetry_relay(
    client: WebSocket,
    state: ProxyState,
    uri: Uri,
    deadline: Option<Instant>,
) {
    let cfg = state.config.read().await.clone();
    let target = telemetry_target(&cfg.engine_url, uri.path());
    crate::channels::relay(
        client,
        state,
        uri.path().to_string(),
        target,
        "engine dial failed",
        deadline,
    )
    .await
}

/// The upstream URL of a telemetry socket: the configured engine URL and the
/// path, never the client's query.
fn telemetry_target(engine_url: &str, path: &str) -> String {
    crate::endpoints::upstream_url(engine_url, path, None)
}

#[cfg(test)]
mod telemetry_tests {
    use super::telemetry_target;

    #[test]
    fn the_clients_query_is_not_forwarded_on_otel() {
        assert_eq!(
            telemetry_target("ws://e:1/?ns=ns-1", "/otel"),
            "ws://e:1/otel?ns=ns-1"
        );
    }
}

/// Decrement the live-connection gauge when a connection ends.
pub(crate) struct ActiveGuard(pub(crate) Arc<AtomicU32>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub async fn handle_connection(
    client: WebSocket,
    state: ProxyState,
    peer: SocketAddr,
    uri: Uri,
    headers: HeaderMap,
) {
    // Snapshot the config at the upgrade. The connection keeps these
    // boundaries for its lifetime; a hot reload affects only later upgrades.
    let cfg = state.config.read().await.clone();
    let ip = peer.ip().to_string();

    let since = state.sessions.moment();

    // 1. Authenticate (control connection). Reject → error frame + Close,
    //    upstream is never opened.
    let rbac::SignedIn { session, key } = match rbac::resolve_session(
        &state.iii,
        Some(&cfg.rbac),
        &headers,
        query_to_multi_map(uri.query()),
        ip,
        rbac::peer_address(&peer),
        "/",
    )
    .await
    {
        Ok(signed_in) => signed_in,
        Err(rej) => {
            reject(client, &rej.code, &rej.message).await;
            return;
        }
    };
    let session = Arc::new(session);
    // The session's age counts from its authentication: the grants are the
    // auth function's answer of this moment.
    let deadline = session_deadline(&cfg.rbac, Instant::now());
    let mut entered = state.sessions.enter(key.as_deref(), since);

    // 2. Dial the upstream engine listener.
    // Nagle off toward the engine too (small frames, see server.rs).
    let (mut engine, _resp) =
        match tokio_tungstenite::connect_async_with_config(cfg.engine_url.as_str(), None, true)
            .await
        {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!(
                    error = %crate::dial_error_kind(&e),
                    engine_url = %crate::url_shape(&cfg.engine_url),
                    "failed to dial upstream engine; closing downstream"
                );
                let mut client = client;
                let _ = client
                    .send(AxumMessage::Close(Some(AxumCloseFrame {
                        code: 1011, // internal error
                        reason: "engine WS dial failed".into(),
                    })))
                    .await;
                return;
            }
        };

    state.active.fetch_add(1, Ordering::Relaxed);
    let _guard = ActiveGuard(state.active.clone());
    // The granted worker names this session holds go with the connection.
    let _names = rbac::WorkerNamesGuard(session.session_id);

    // Out-of-band reply channel for spawned middleware results (see the
    // Interceptor's `reply_tx` — spawning avoids a head-of-line deadlock).
    let (reply_tx, mut reply_rx) = mpsc::channel::<String>(128);

    let admitted = session.clone();
    let interceptor = Arc::new(Interceptor::new(
        state.iii.clone(),
        cfg.clone(),
        state.catalog.clone(),
        session,
        reply_tx,
    ));

    // Declared and answered before the pumps start. The engine keeps the
    // first namespace a connection declares, so a session that registers and
    // then stays silent past the grace window cannot land in `default`. The
    // engine runs each declaration as its own task, and every one rewrites the
    // runtime, version and telemetry: waiting for the answer keeps this one
    // from landing after the worker's own and wiping them. No `name` and no
    // `features`: the worker's own declaration sets them.
    let mut early = Vec::new();
    if let Some((id, frame)) = interceptor.pin_declaration()
        && let Err(error) = declare_pin(&mut engine, id, frame, &mut early).await
    {
        tracing::warn!(%error, "the engine did not take the session's namespace; closing downstream");
        let mut client = client;
        let _ = client
            .send(AxumMessage::Close(Some(AxumCloseFrame {
                code: 1011, // internal error
                reason: "engine did not take the namespace".into(),
            })))
            .await;
        return;
    }

    let (mut client_sink, mut client_rx) = client.split();
    let (mut engine_sink, engine_rx) = engine.split();
    // What the engine sent before its answer (its `workerregistered`) still
    // reaches the client first.
    let mut engine_rx = futures_util::stream::iter(early.into_iter().map(Ok)).chain(engine_rx);

    // One writer per socket; both pump directions (and the reply forwarder)
    // feed the client writer.
    let (client_out, mut client_out_rx) = mpsc::channel::<AxumMessage>(128);
    let (engine_out, mut engine_out_rx) = mpsc::channel::<TungMessage>(128);

    // The writer stops after a Close, so the proxy-initiated close below can
    // wait for it to flush what was queued before it.
    let mut client_writer = tokio::spawn(async move {
        while let Some(m) = client_out_rx.recv().await {
            let is_close = matches!(m, AxumMessage::Close(_));
            if client_sink.send(m).await.is_err() || is_close {
                break;
            }
        }
        let _ = client_sink.close().await;
    });

    // Forward spawned middleware replies to the client writer.
    let reply_client_out = client_out.clone();
    let reply_forwarder = tokio::spawn(async move {
        while let Some(text) = reply_rx.recv().await {
            if reply_client_out
                .send(AxumMessage::Text(text.into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    let engine_writer = tokio::spawn(async move {
        while let Some(m) = engine_out_rx.recv().await {
            if engine_sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = engine_sink.close().await;
    });

    // Direction A: downstream worker → engine (intercept Text frames).
    // Resolves to `true` when the proxy itself closed the connection.
    let a_int = interceptor.clone();
    let a_client_out = client_out.clone();
    let a_engine_out = engine_out.clone();
    let client_to_engine = async move {
        // What waited for the connection's namespace goes before anything the
        // worker sends next.
        let mut released = VecDeque::new();
        loop {
            let msg = match released.pop_front() {
                Some(text) => AxumMessage::Text(String::into(text)),
                None => tokio::select! {
                    biased;
                    settled = a_int.settled() => match settled {
                        Settled::Replay(frames) => {
                            released.extend(frames);
                            continue;
                        }
                        Settled::Inherited => {
                            let Some(refused) = a_int.refuse_inherited().await else {
                                let _ = a_client_out.send(AxumMessage::Close(None)).await;
                                return true;
                            };
                            for frame in refused {
                                if a_engine_out
                                    .send(TungMessage::Text(frame.into()))
                                    .await
                                    .is_err()
                                {
                                    return false;
                                }
                            }
                            continue;
                        }
                        Settled::Close => {
                            let _ = a_client_out.send(AxumMessage::Close(None)).await;
                            return true;
                        }
                    },
                    msg = client_rx.next() => match msg {
                        Some(Ok(msg)) => msg,
                        _ => break,
                    },
                },
            };
            let is_close = matches!(msg, AxumMessage::Close(_));
            match msg {
                AxumMessage::Text(t) => match a_int.handle_downstream(t.as_str()).await {
                    DownstreamAction::Forward(out) => {
                        if a_engine_out
                            .send(TungMessage::Text(out.into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    DownstreamAction::ReplyToClient(reply) => {
                        if a_client_out
                            .send(AxumMessage::Text(reply.into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    DownstreamAction::ForwardThenReply(out, reply) => {
                        if a_engine_out
                            .send(TungMessage::Text(out.into()))
                            .await
                            .is_err()
                            || a_client_out
                                .send(AxumMessage::Text(reply.into()))
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                    DownstreamAction::ForwardAll(frames) => {
                        for frame in frames {
                            if a_engine_out
                                .send(TungMessage::Text(frame.into()))
                                .await
                                .is_err()
                            {
                                return false;
                            }
                        }
                    }
                    DownstreamAction::Drop => {}
                    DownstreamAction::Close(replies) => {
                        for reply in replies {
                            if a_client_out
                                .send(AxumMessage::Text(reply.into()))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        let _ = a_client_out.send(AxumMessage::Close(None)).await;
                        return true;
                    }
                },
                other => {
                    if let Some(out) = client_frame_to_engine(other)
                        && a_engine_out.send(out).await.is_err()
                    {
                        break;
                    }
                }
            }
            if is_close {
                break;
            }
        }
        false
    };

    // Direction B: engine → downstream worker (rewrite Text frames).
    let b_int = interceptor.clone();
    let b_client_out = client_out.clone();
    let b_engine_out = engine_out.clone();
    let engine_to_client = async move {
        while let Some(msg) = engine_rx.next().await {
            let Ok(msg) = msg else { break };
            let is_close = matches!(msg, TungMessage::Close(_));
            match msg {
                TungMessage::Text(t) => {
                    let (to_engine, frames) = match b_int.handle_upstream(t.as_str()).await {
                        UpstreamAction::Forward(out) => (None, vec![out]),
                        UpstreamAction::ForwardAll(frames) => (None, frames),
                        UpstreamAction::ReplyThenForwardAll(reply, frames) => (Some(reply), frames),
                        UpstreamAction::Drop => (None, Vec::new()),
                    };
                    if let Some(reply) = to_engine
                        && b_engine_out
                            .send(TungMessage::Text(reply.into()))
                            .await
                            .is_err()
                    {
                        break;
                    }
                    let mut sent = true;
                    for out in frames {
                        if b_client_out
                            .send(AxumMessage::Text(out.into()))
                            .await
                            .is_err()
                        {
                            sent = false;
                            break;
                        }
                    }
                    if !sent {
                        break;
                    }
                }
                other => {
                    if let Some(out) = tungstenite_to_axum(other)
                        && b_client_out.send(out).await.is_err()
                    {
                        break;
                    }
                }
            }
            if is_close {
                break;
            }
        }
    };

    // As without a bound: whichever ends first, in no fixed order.
    let relayed = async {
        tokio::select! {
            closed = client_to_engine => closed,
            _ = engine_to_client => false,
            _ = called_id_added(&state, &cfg, &admitted) => {
                tracing::info!("a reload made the proxy call an id this session may host; closing it");
                // The engine drops the session's functions with its connection:
                // that one goes first. `try_send`: a client that stopped reading
                // must not keep them alive.
                engine_writer.abort();
                let _ = client_out.try_send(AxumMessage::Close(Some(AxumCloseFrame {
                    code: 1012, // service restart: the worker reconnects
                    reason: "configuration changed".into(),
                })));
                true
            }
        }
    };
    // The expiry is looked at first on every wake, so neither direction can hold it off.
    let closed_by_proxy = tokio::select! {
        biased;
        () = entered.ended() => {
            tracing::info!("the session was ended; closing it");
            // As at the expiry below: the engine connection goes first.
            engine_writer.abort();
            let _ = client_out.try_send(AxumMessage::Close(Some(AxumCloseFrame {
                code: SESSION_ENDED_CLOSE_CODE,
                reason: SESSION_ENDED_REASON.into(),
            })));
            true
        }
        _ = session_expired(deadline) => {
            tracing::info!("the session reached rbac.session_max_age_ms; closing it");
            // The engine connection goes first, as above: what the session has
            // queued is not kept for it. `try_send`: a client that stopped
            // reading must not keep the session open.
            engine_writer.abort();
            let _ = client_out.try_send(AxumMessage::Close(Some(AxumCloseFrame {
                code: SESSION_EXPIRED_CLOSE_CODE,
                reason: SESSION_EXPIRED_REASON.into(),
            })));
            true
        }
        closed = relayed => closed,
    };

    // A proxy-initiated close queued its answer and a Close: let the writer
    // flush them (bounded) before the sockets are dropped.
    if closed_by_proxy {
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut client_writer).await;
    }

    // One side closed: tear the connection down promptly. Aborting the writers
    // drops their socket sinks (closing both sockets); the engine then tears
    // down this connection's functions and observers via its existing
    // per-connection cleanup. Any in-flight spawned middleware task finishes
    // on its own — its reply send fails harmlessly once the forwarder is gone.
    client_writer.abort();
    engine_writer.abort();
    reply_forwarder.abort();
    // _guard (ActiveGuard) drops here → live-connection gauge decremented.
}

/// Resolves when a reload makes the proxy call an id that `admitted` does not
/// name and `session` may host. A session admitted under `admitted` was never
/// refused that id: it may hold it, and its stale snapshot would still let it
/// register it. Never resolves for any other session.
/// It subscribes before the first check, so a reload during the upgrade counts.
// shortcut: the engine drops a closed session's functions a moment after the new ids apply, so a call made in between can still reach one; make the reload wait for these closes if ids are ever renamed under hostile sessions.
async fn called_id_added(
    state: &ProxyState,
    admitted: &crate::config::WorkerConfig,
    session: &ProxySession,
) {
    let mut changes = crate::configuration::config_changes();
    let refused = admitted.called_ids();
    loop {
        let live = state.config.read().await.clone();
        if live
            .called_ids()
            .iter()
            .any(|id| !refused.contains(id) && id.is_some_and(|id| session.may_host(id)))
        {
            return;
        }
        if changes.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// How long the engine may take to answer a pin declaration.
const PIN_ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

type EngineSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Send the pin declaration `frame` and wait for the engine's successful
/// answer to `id`. Frames the engine sends meanwhile go to `early`, in order.
async fn declare_pin(
    engine: &mut EngineSocket,
    id: Uuid,
    frame: String,
    early: &mut Vec<TungMessage>,
) -> Result<(), String> {
    let id = id.to_string();
    let answer = async {
        engine
            .send(TungMessage::Text(frame.into()))
            .await
            .map_err(|e| e.to_string())?;
        while let Some(msg) = engine.next().await {
            let msg = msg.map_err(|e| e.to_string())?;
            if let TungMessage::Text(t) = &msg
                && let Ok(v) = serde_json::from_str::<Value>(t.as_str())
                && v["type"] == "invocationresult"
                && v["invocation_id"] == id
            {
                return if v["result"]["success"] == true {
                    Ok(())
                } else {
                    Err(v.to_string())
                };
            }
            early.push(msg);
        }
        Err("the engine closed the connection".to_string())
    };
    tokio::time::timeout(PIN_ANSWER_TIMEOUT, answer)
        .await
        .map_err(|_| format!("no answer in {PIN_ANSWER_TIMEOUT:?}"))?
}

/// Send the engine's out-of-band rejection frame, then Close — the exact shape
/// and ordering the engine uses on a failed RBAC handshake (engine/mod.rs:
/// 1446-1455), which SDK clients special-case. The upstream is never opened.
async fn reject(client: WebSocket, code: &str, message: &str) {
    let mut client = client;
    let frame = serde_json::json!({
        "type": "error",
        "error": { "code": code, "message": message }
    });
    let _ = client
        .send(AxumMessage::Text(frame.to_string().into()))
        .await;
    let _ = client.send(AxumMessage::Close(None)).await;
}

/// Build the `AuthInput.headers` map (`Record<string, string>`). Header names
/// are already lowercased by axum; non-UTF-8 values are skipped.
pub(crate) fn headers_to_map(headers: &HeaderMap) -> HashMap<String, String> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|v| (name.as_str().to_string(), v.to_string()))
        })
        .collect()
}

/// Build the `AuthInput.query_params` map (`Record<string, string[]>`),
/// preserving repeated keys, with values URL-decoded.
pub(crate) fn query_to_multi_map(query: Option<&str>) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(q) = query {
        for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
            map.entry(k.into_owned()).or_default().push(v.into_owned());
        }
    }
    map
}

/// A non-text frame from the downstream worker, as it may reach the engine.
/// Binary is dropped: only text frames pass the interceptor, and the engine
/// decodes a binary frame as a protocol message, so one would reach the
/// trusted listener with no RBAC and no middleware.
pub(crate) fn client_frame_to_engine(msg: AxumMessage) -> Option<TungMessage> {
    if matches!(msg, AxumMessage::Binary(_)) {
        tracing::warn!("dropping a binary frame from the downstream worker");
        return None;
    }
    axum_to_tungstenite(msg)
}

/// Convert an axum `Message` into a tungstenite `Message` (verbatim from
/// `ade`). Returns `None` when the variant has no useful equivalent.
pub(crate) fn axum_to_tungstenite(msg: AxumMessage) -> Option<TungMessage> {
    Some(match msg {
        AxumMessage::Text(t) => TungMessage::Text(t.as_str().into()),
        AxumMessage::Binary(b) => TungMessage::Binary(b),
        AxumMessage::Ping(p) => TungMessage::Ping(p),
        AxumMessage::Pong(p) => TungMessage::Pong(p),
        AxumMessage::Close(frame) => TungMessage::Close(frame.map(|f| TungCloseFrame {
            code: f.code.into(),
            reason: f.reason.as_str().into(),
        })),
    })
}

/// Convert a tungstenite `Message` into an axum `Message` (verbatim from
/// `ade`). Returns `None` for raw `Frame`.
pub(crate) fn tungstenite_to_axum(msg: TungMessage) -> Option<AxumMessage> {
    Some(match msg {
        TungMessage::Text(t) => AxumMessage::Text(t.as_str().into()),
        TungMessage::Binary(b) => AxumMessage::Binary(b),
        TungMessage::Ping(p) => AxumMessage::Ping(p),
        TungMessage::Pong(p) => AxumMessage::Pong(p),
        TungMessage::Close(frame) => AxumMessage::Close(frame.map(|f| AxumCloseFrame {
            code: u16::from(f.code),
            reason: f.reason.as_str().into(),
        })),
        TungMessage::Frame(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_multi_map_preserves_repeated_keys_and_decodes() {
        let m = query_to_multi_map(Some("a=1&a=2&b=hello%20world"));
        assert_eq!(m.get("a"), Some(&vec!["1".to_string(), "2".to_string()]));
        assert_eq!(m.get("b"), Some(&vec!["hello world".to_string()]));
    }

    /// A one-connection engine: it sends `workerregistered`, then answers the
    /// first frame with `result` and `error`.
    async fn fake_engine(result: Value, error: Value) -> EngineSocket {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(TungMessage::text(r#"{"type":"workerregistered"}"#))
                .await
                .unwrap();
            let Some(Ok(TungMessage::Text(t))) = ws.next().await else {
                return;
            };
            let call: Value = serde_json::from_str(t.as_str()).unwrap();
            let answer = serde_json::json!({ "type": "invocationresult",
                "invocation_id": call["invocation_id"], "result": result, "error": error });
            ws.send(TungMessage::text(answer.to_string()))
                .await
                .unwrap();
            while ws.next().await.is_some() {}
        });
        tokio_tungstenite::connect_async(url).await.unwrap().0
    }

    #[tokio::test]
    async fn a_pin_declaration_waits_for_the_engine_to_take_it() {
        let id = Uuid::new_v4();
        let frame = serde_json::json!({ "invocation_id": id.to_string() }).to_string();
        let mut early = Vec::new();
        let mut engine = fake_engine(serde_json::json!({ "success": true }), Value::Null).await;
        declare_pin(&mut engine, id, frame.clone(), &mut early)
            .await
            .unwrap();
        // The frame the engine sent first still reaches the client; the answer does not.
        assert_eq!(early, [TungMessage::text(r#"{"type":"workerregistered"}"#)]);

        let refused = serde_json::json!({ "code": "INVALID_NAMESPACE", "message": "blank" });
        let mut engine = fake_engine(Value::Null, refused).await;
        let error = declare_pin(&mut engine, id, frame, &mut Vec::new())
            .await
            .unwrap_err();
        assert!(error.contains("INVALID_NAMESPACE"), "{error}");
    }

    #[tokio::test]
    async fn a_reload_that_adds_a_called_id_ends_the_wait_of_a_session_that_may_host_it() {
        use crate::config::WorkerConfig;
        let admitted = WorkerConfig {
            middleware_function_id: Some("mesh::middleware".into()),
            ..WorkerConfig::default()
        };
        let iii = Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ));
        let cell = Arc::new(tokio::sync::RwLock::new(Arc::new(admitted.clone())));
        let state = ProxyState::new(cell.clone(), iii);
        let open = ProxySession::permissive("1.2.3.4".into());
        let caller_only = ProxySession {
            allow_function_registration: false,
            ..open.clone()
        };
        let prefixed = ProxySession {
            function_registration_prefix: Some("tenant".into()),
            ..open.clone()
        };
        let wait = called_id_added(&state, &admitted, &open);
        let no_wait = called_id_added(&state, &admitted, &caller_only);
        let prefixed_wait = called_id_added(&state, &admitted, &prefixed);
        tokio::pin!(wait, no_wait, prefixed_wait);

        // Dropping an id, or a key that names none, leaves the session open.
        let mut next = admitted.clone();
        next.middleware_function_id = None;
        next.expose_worker_internals = true;
        crate::configuration::apply_config(&cell, next.clone()).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut wait)
                .await
                .is_err()
        );

        // An id the session was never refused closes it.
        next.middleware_function_id = Some("probe::next-mw".into());
        crate::configuration::apply_config(&cell, next).await;
        tokio::time::timeout(Duration::from_secs(5), &mut wait)
            .await
            .expect("the renamed middleware ends the wait");

        // Sessions that cannot register that id stay open.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut no_wait)
                .await
                .is_err()
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut prefixed_wait)
                .await
                .is_err()
        );
    }

    #[test]
    fn a_deadline_follows_the_bound_and_never_overflows() {
        let mut rbac = crate::rbac::RbacConfig::default();
        let now = Instant::now();
        assert_eq!(session_deadline(&rbac, now), None);
        rbac.session_max_age_ms = Some(0);
        assert_eq!(session_deadline(&rbac, now), None);
        rbac.session_max_age_ms = Some(1500);
        assert_eq!(
            session_deadline(&rbac, now),
            Some(now + Duration::from_millis(1500))
        );
        // The largest bound lies ages away, or past what the clock holds:
        // no bound then, never a panic or an early end.
        rbac.session_max_age_ms = Some(u64::MAX);
        let century = Duration::from_secs(100 * 365 * 24 * 3600);
        assert!(session_deadline(&rbac, now).is_none_or(|end| end > now + century));
    }

    #[tokio::test]
    async fn no_deadline_never_expires() {
        let wait = session_expired(None);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), wait)
                .await
                .is_err()
        );
        let past = Instant::now();
        tokio::time::timeout(Duration::from_secs(1), session_expired(Some(past)))
            .await
            .expect("a passed deadline resolves at once");
    }

    #[test]
    fn query_multi_map_empty() {
        assert!(query_to_multi_map(None).is_empty());
        assert!(query_to_multi_map(Some("")).is_empty());
    }

    #[test]
    fn text_roundtrips_both_directions() {
        let original = AxumMessage::Text("hello".into());
        let tung = axum_to_tungstenite(original).unwrap();
        assert!(matches!(&tung, TungMessage::Text(s) if s.as_str() == "hello"));
        let back = tungstenite_to_axum(tung).unwrap();
        assert!(matches!(&back, AxumMessage::Text(s) if s.as_str() == "hello"));
    }

    #[test]
    fn client_binary_never_reaches_the_engine() {
        let frame = br#"{"type":"invokefunction","invocation_id":"x","function_id":"engine::functions::list","data":{}}"#;
        assert!(client_frame_to_engine(AxumMessage::Binary(frame.to_vec().into())).is_none());
        let ping = client_frame_to_engine(AxumMessage::Ping(vec![1].into())).unwrap();
        assert!(matches!(ping, TungMessage::Ping(_)));
    }

    #[test]
    fn close_preserves_code_and_reason() {
        let original = AxumMessage::Close(Some(AxumCloseFrame {
            code: 1001,
            reason: "going away".into(),
        }));
        let tung = axum_to_tungstenite(original).unwrap();
        let frame = match tung {
            TungMessage::Close(f) => f.unwrap(),
            _ => panic!("expected close"),
        };
        assert_eq!(u16::from(frame.code), 1001);
        assert_eq!(&*frame.reason, "going away");
    }

    /// Non-text frames keep their kind, payload, close code and close reason in
    /// both directions (the engine-bound side drops only downstream Binary,
    /// covered by `client_binary_never_reaches_the_engine`).
    #[test]
    fn non_text_frames_roundtrip_both_directions() {
        let payload: &[u8] = &[0, 1, 2, 0xff];
        for (axum, tung) in [
            (
                AxumMessage::Binary(payload.to_vec().into()),
                TungMessage::Binary(payload.to_vec().into()),
            ),
            (
                AxumMessage::Ping(payload.to_vec().into()),
                TungMessage::Ping(payload.to_vec().into()),
            ),
            (
                AxumMessage::Pong(payload.to_vec().into()),
                TungMessage::Pong(payload.to_vec().into()),
            ),
            (
                AxumMessage::Close(Some(AxumCloseFrame {
                    code: 4001,
                    reason: "policy: d\u{e9}j\u{e0} vu".into(),
                })),
                TungMessage::Close(Some(TungCloseFrame {
                    code: 4001.into(),
                    reason: "policy: d\u{e9}j\u{e0} vu".into(),
                })),
            ),
            (AxumMessage::Close(None), TungMessage::Close(None)),
        ] {
            assert_eq!(axum_to_tungstenite(axum.clone()), Some(tung.clone()));
            assert_eq!(tungstenite_to_axum(tung), Some(axum));
        }
    }
}
