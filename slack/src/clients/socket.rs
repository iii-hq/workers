//! Slack Socket Mode: dial out to Slack over a WebSocket and receive events with
//! no public URL. Selected when `app_token` (`xapp-`) is configured. Each frame
//! is acknowledged within Slack's 3-second window, then routed through the same
//! `dispatch` handlers as the HTTP ingress.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::errors::Error;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use crate::catch_up;
use crate::deps::Deps;
use crate::dispatch;
use crate::ingress::SocketIdentity;
use crate::types::{EventCallback, InteractionPayload, SlackEvent};

#[derive(Debug, Deserialize)]
struct SocketFrame {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    envelope_id: Option<String>,
    #[serde(default)]
    payload: Option<Value>,
}

/// Run the Socket Mode loop for `identity` until cancelled, reconnecting with
/// backoff while the configuration still asks for that connection.
pub async fn run(deps: Arc<Deps>, cancel: CancellationToken, identity: SocketIdentity) {
    let mut backoff = 1u64;
    // Of every connection: an event can outlast the one it came by.
    let mut threads = Threads::default();
    loop {
        if cancel.is_cancelled() {
            return;
        }
        // Configured away (another workspace, app token or API root, or Socket Mode
        // off): its replacement connects, not this loop. Look again shortly rather
        // than wait for a stop: a reload that is reverted before its apply leaves
        // this loop running and still asked for.
        if !wanted(&deps, &identity).await {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = sleep(Duration::from_secs(1)) => {}
            }
            continue;
        }
        match connect_once(&deps, &cancel, &identity, &mut threads).await {
            Ok(()) => backoff = 1, // clean disconnect — reconnect promptly
            Err(e) => {
                tracing::warn!(error = %e, backoff, "socket mode connection failed");
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = sleep(Duration::from_secs(backoff)) => {}
                }
                backoff = (backoff * 2).min(30);
            }
        }
    }
}

/// Whether the configuration still asks for the connection `identity` names.
async fn wanted(deps: &Deps, identity: &SocketIdentity) -> bool {
    SocketIdentity::of(&*deps.cfg().await).as_ref() == Some(identity)
}

async fn connect_once(
    deps: &Arc<Deps>,
    cancel: &CancellationToken,
    identity: &SocketIdentity,
    threads: &mut Threads,
) -> Result<(), Error> {
    let connect = async {
        let url = open_connection(deps, identity).await?;
        tokio_tungstenite::connect_async(&url)
            .await
            .map_err(|e| Error::Handler(format!("socket connect: {e}")))
    };
    let (ws, _) = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        connected = connect => connected?,
    };
    tracing::info!("socket mode connected");
    let (mut write, mut read) = ws.split();

    loop {
        tokio::select! {
            // A replaced or disabled connection stops before it reads another frame.
            biased;
            _ = cancel.cancelled() => {
                // Replaced or disabled: close now rather than wait for Slack.
                // Bounded: a full send buffer must not keep the old socket's task alive.
                let _ = tokio::time::timeout(Duration::from_secs(1), write.send(Message::Close(None))).await;
                return Ok(());
            }
            msg = read.next() => {
                let Some(msg) = msg else { return Ok(()); };
                let msg = msg.map_err(|e| Error::Handler(format!("socket read: {e}")))?;
                let Message::Text(text) = msg else {
                    if matches!(msg, Message::Close(_)) { return Ok(()); }
                    continue;
                };
                let frame: SocketFrame = match serde_json::from_str(&text) {
                    Ok(f) => f,
                    Err(e) => { tracing::warn!(error = %e, "socket frame parse"); continue; }
                };

                match frame.kind.as_deref() {
                    Some("hello") => {
                        tracing::info!("socket mode hello");
                        // What was said while there was no connection is not sent again.
                        catch_up::look(deps);
                    }
                    Some("disconnect") => {
                        tracing::info!("socket mode disconnect frame; reconnecting");
                        return Ok(());
                    }
                    _ => {}
                }

                // Acknowledge first (3s rule), then dispatch.
                if let Some(id) = &frame.envelope_id {
                    // A frame for a connection the configuration has moved away from
                    // is left unacknowledged, so Slack delivers it again, to the
                    // connection now asked for, instead of it being handled under
                    // another workspace's settings while this one waits to be stopped.
                    if !wanted(deps, identity).await {
                        tracing::info!("socket mode frame left unacknowledged: this connection is being replaced");
                        continue;
                    }
                    let ack = json!({ "envelope_id": id }).to_string();
                    // A full send buffer must not keep a replaced connection's task alive.
                    let sent = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Ok(()),
                        sent = write.send(Message::Text(ack.into())) => sent,
                    };
                    if let Err(e) = sent {
                        tracing::warn!(error = %e, "socket ack failed");
                        return Ok(());
                    }
                    // Acknowledged: Slack will not send it again, so it is handled.
                    dispatch_frame(deps, threads, &frame);
                }
            }
        }
    }
}

/// Channel and thread -> the last event of it that is being handled.
type Threads = HashMap<(String, String), JoinHandle<()>>;

/// Handle an event after those before it in its thread. Not in the loop that
/// reads the socket: a file sent with a message can take a while to read, and
/// every other thread, a click and Slack's pings would wait for it.
fn in_turn(
    threads: &mut Threads,
    thread: (String, String),
    work: impl Future<Output = ()> + Send + 'static,
) {
    threads.retain(|_, last| !last.is_finished());
    let before = threads.remove(&thread);
    let handled = tokio::spawn(async move {
        if let Some(before) = before {
            let _ = before.await;
        }
        work.await;
    });
    threads.insert(thread, handled);
}

fn dispatch_frame(deps: &Arc<Deps>, threads: &mut Threads, frame: &SocketFrame) {
    let Some(payload) = frame.payload.clone() else {
        return;
    };
    match frame.kind.as_deref() {
        Some("events_api") => match serde_json::from_value::<EventCallback>(payload) {
            Ok(cb) => {
                let deps = deps.clone();
                in_turn(threads, thread_of(&cb.event), async move {
                    dispatch::process_event(&deps, cb).await
                });
            }
            Err(e) => tracing::warn!(error = %e, "socket events_api payload"),
        },
        Some("interactive") => match serde_json::from_value::<InteractionPayload>(payload) {
            // Not in line with the messages: a decision can take a while.
            Ok(p) => {
                let deps = deps.clone();
                tokio::spawn(async move { dispatch::process_interaction(&deps, p).await });
            }
            Err(e) => tracing::warn!(error = %e, "socket interactive payload"),
        },
        _ => {}
    }
}

fn thread_of(event: &SlackEvent) -> (String, String) {
    match event {
        SlackEvent::AppMention(m) | SlackEvent::Message(m) => (
            m.channel.clone().unwrap_or_default(),
            m.thread_ts
                .clone()
                .or_else(|| m.ts.clone())
                .unwrap_or_default(),
        ),
        _ => Default::default(),
    }
}

/// `apps.connections.open` with the app-level token returns a fresh wss URL. A
/// `secret://` app token is resolved on each connect.
async fn open_connection(deps: &Arc<Deps>, identity: &SocketIdentity) -> Result<String, Error> {
    // One snapshot for the check and the token, so a reload between them cannot
    // open this connection with another configuration's app token.
    let cfg = deps.cfg().await;
    if SocketIdentity::of(&cfg).as_ref() != Some(identity) {
        return Err(Error::Handler(
            "socket mode: the configuration no longer asks for this connection".into(),
        ));
    }
    let token = deps
        .secret("app_token", cfg.app_token.as_deref())
        .await
        .map_err(|reason| Error::Handler(format!("socket mode: {reason}")))?
        .ok_or_else(|| Error::Handler("socket mode: app_token not configured".into()))?;
    let base = cfg.default_ws().api_base().map_err(Error::Handler)?;
    let answer = deps
        .http
        .post(format!("{base}/apps.connections.open"))
        .bearer_auth(&token)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| Error::Handler(format!("apps.connections.open http: {}", e.without_url())))?;
    let status = answer.status();
    let resp: Value = answer.json().await.map_err(|e| {
        Error::Handler(format!(
            "apps.connections.open json (HTTP {}): {}",
            status.as_u16(),
            e.without_url()
        ))
    })?;
    // No socket is opened from an answer that is not a success, whatever its body says.
    if !status.is_success() && resp.get("ok").and_then(Value::as_bool) == Some(true) {
        return Err(Error::Handler(format!(
            "apps.connections.open failed: HTTP {}",
            status.as_u16()
        )));
    }
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        return Err(Error::Handler(format!(
            "apps.connections.open failed: {err}"
        )));
    }
    resp.get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Handler("apps.connections.open: missing url".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn a_slow_message_holds_only_its_own_thread() {
        let (tell, mut told) = mpsc::unbounded_channel();
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let mut threads = Threads::default();
        let thread = |ts: &str| ("C1".to_string(), ts.to_string());
        let say = |what: &'static str| {
            let tell = tell.clone();
            async move { tell.send(what).unwrap() }
        };
        let slow = say("slow");
        in_turn(&mut threads, thread("1"), async move {
            wait.await.unwrap();
            slow.await;
        });
        in_turn(&mut threads, thread("1"), say("after it"));
        in_turn(&mut threads, thread("2"), say("elsewhere"));
        assert_eq!(told.recv().await, Some("elsewhere"));
        go.send(()).unwrap();
        assert_eq!(told.recv().await, Some("slow"));
        assert_eq!(told.recv().await, Some("after it"));
    }
}
