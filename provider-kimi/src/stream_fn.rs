//! The `provider::kimi::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::config_from_resolve;
use crate::errors::classify_bus_error;
use crate::request::{BodyArgs, build_body, build_headers};
use crate::sse::synthetic_error_event;
use crate::upstream::{UpstreamArgs, spawn_upstream};
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::derive_affinity_id;
use llm_router::provider_scaffold::effort;
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::pump_abortable;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind};
use llm_router::types::router::{PromptCacheIntent, ProviderStreamInput, ProviderStreamOutput};
use std::time::Duration;
use tokio::sync::mpsc;

/// Heartbeat cadence while the upstream is silent (spec: at least every 30s).
pub const PING_INTERVAL: Duration = Duration::from_secs(30);

/// Body cache key: a caller override, else the shared profile surface (every
/// session on the same frozen prefix routes to one cache shard), else the
/// session itself.
fn resolve_prompt_cache_key(
    provider_options: Option<&serde_json::Value>,
    cache_intent: Option<&PromptCacheIntent>,
    session_id: Option<&str>,
) -> Option<String> {
    provider_options
        .and_then(|options| options.get("prompt_cache_key"))
        .and_then(serde_json::Value::as_str)
        .filter(|key| !key.trim().is_empty())
        .map(str::to_string)
        .or_else(|| cache_intent.and_then(|intent| derive_affinity_id(&intent.surface_digest)))
        .or_else(|| session_id.and_then(derive_affinity_id))
}

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
    aborts: StreamAborts,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, aborts) = (iii.clone(), http.clone(), aborts.clone());
        Box::pin(async move {
            // Register BEFORE the first await: an abort landing while the sink
            // opens must latch, not hit an unknown id. The RAII guard
            // deregisters on every exit — early returns and an executor
            // cancelling this future mid-await alike.
            let abort_reg = input
                .resolution_key
                .as_ref()
                .map(|rid| aborts.register(rid));
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream_call(&iii, http, abort_reg.as_ref(), input, sink.as_ref()).await;
            sink.close();
            // ProviderStreamOutput (spec § stream contract)
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

fn send_event(sink: &dyn FrameSink, ev: &AssistantMessageEvent) -> Result<(), ()> {
    let frame = serde_json::to_string(ev).expect("serializable event");
    sink.send(&frame).map_err(|_| ())
}

async fn run_stream_call(
    iii: &IIIClient,
    http: reqwest::Client,
    abort_reg: Option<&AbortGuard>,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone();
    let mut warnings = Vec::new();

    let token = state::load_token(iii).await;
    let resolved = match router_client::resolve(iii, token.as_deref()).await {
        Ok(r) => r,
        Err(e) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(
                    &format!("router::provider::resolve failed: {e}"),
                    &model,
                    classify_bus_error(&e),
                ),
            );
            return;
        }
    };
    let cfg = match config_from_resolve(&model, input.max_output_tokens, &resolved) {
        Ok(c) => c,
        Err(_) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(
                    "provider kimi not configured (no api_key in the llm-router entry and MOONSHOT_API_KEY unset)",
                    &model,
                    ErrorKind::Permanent,
                ),
            );
            return;
        }
    };
    if let Err(refused) = require_local(input.local_only, &cfg.api_url) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }

    // Only a model whose row lists levels takes one (the K3 series). The
    // others decide alone whether they think, and stream it back as
    // `reasoning_content` (see sse.rs): there a level is advisory.
    let row = input.model_meta.as_ref();
    let options = input.provider_options.as_ref();
    let exact = match effort::exact(input.thinking_level, options, row) {
        Ok(exact) => exact,
        Err(message) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&message, &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    let nearest = || effort::nearest(input.thinking_level?, row);
    let reasoning_effort = exact.filter(|_| effort::lists(row)).or_else(nearest);

    // Moonshot supports only json_object mode, not strict json_schema. A
    // requested schema is mapped to json_object (request.rs) and reported here.
    if input
        .response_format
        .as_ref()
        .and_then(|rf| rf.schema.as_ref())
        .is_some()
    {
        warnings.push(
            "response_format json_schema degraded to json_object: Moonshot supports json_object mode only"
                .to_string(),
        );
    }

    let body = build_body(&BodyArgs {
        model: cfg.model.clone(),
        max_tokens: cfg.max_tokens,
        system_prompt: input.system_prompt.unwrap_or_default(),
        messages: input.messages,
        tools: input.tools.unwrap_or_default(),
        response_format: input.response_format,
        prompt_cache_key: resolve_prompt_cache_key(
            input.provider_options.as_ref(),
            input.cache_intent.as_ref(),
            input.session_id.as_deref(),
        ),
        reasoning_effort,
    });
    let headers = build_headers(&cfg);

    // Aborted while we were setting up — never start the upstream request.
    if abort_reg.is_some_and(|g| g.is_fired()) {
        return;
    }
    let rx = spawn_upstream(
        http,
        UpstreamArgs {
            api_url: cfg.api_url.clone(),
            model,
            body,
            headers,
            warnings,
        },
    );
    // kimi discards the terminal error_kind (no cached credential to drop).
    match abort_reg {
        Some(g) => {
            pump_abortable(rx, sink, PING_INTERVAL, g.watch()).await;
        }
        None => pump(rx, sink, PING_INTERVAL).await,
    }
}

/// Forward upstream events to the sink; ping through silence; stop on the
/// terminal event or on a failed write (caller gone → dropping `rx` aborts
/// the upstream task and its in-flight HTTP request).
/// Verbatim copy of provider-anthropic's pump — shared extraction into
/// llm-router is a listed follow-up.
pub async fn pump(
    mut rx: mpsc::Receiver<AssistantMessageEvent>,
    sink: &dyn FrameSink,
    ping_interval: Duration,
) {
    loop {
        match tokio::time::timeout(ping_interval, rx.recv()).await {
            Ok(Some(ev)) => {
                let terminal = ev.is_terminal();
                if send_event(sink, &ev).is_err() {
                    return;
                }
                if terminal {
                    return;
                }
            }
            // Upstream task ended without a terminal (panic/abort): the
            // router synthesizes the terminal frame — never two terminals.
            Ok(None) => return,
            // Silent stretch: heartbeat (also probes for a gone caller).
            Err(_elapsed) => {
                if send_event(sink, &AssistantMessageEvent::Ping).is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::empty_assistant;
    use llm_router::chat::relay::RelayRead;
    use llm_router::testkit::fake_channels::FakeChannel;
    use serde_json::Value;

    fn done_event() -> AssistantMessageEvent {
        AssistantMessageEvent::Done {
            message: empty_assistant("gpt-test"),
        }
    }

    #[test]
    fn prompt_cache_key_prefers_an_explicit_option_then_shared_surface_then_session() {
        let options = serde_json::json!({ "prompt_cache_key": "caller-key" });
        let intent = PromptCacheIntent {
            surface_digest: "sha256:abc".into(),
        };
        assert_eq!(
            resolve_prompt_cache_key(Some(&options), Some(&intent), Some("s_conversation"))
                .as_deref(),
            Some("caller-key")
        );
        assert_eq!(
            resolve_prompt_cache_key(None, Some(&intent), Some("s_conversation")),
            llm_router::provider_scaffold::cache::derive_affinity_id("sha256:abc"),
            "a shared surface outranks the session"
        );
        assert_eq!(
            resolve_prompt_cache_key(None, None, Some("s_conversation")),
            llm_router::provider_scaffold::cache::derive_affinity_id("s_conversation")
        );
        for blank in ["", "   "] {
            let options = serde_json::json!({ "prompt_cache_key": blank });
            assert_eq!(
                resolve_prompt_cache_key(Some(&options), None, Some("s_conversation")),
                llm_router::provider_scaffold::cache::derive_affinity_id("s_conversation")
            );
        }
        assert_eq!(resolve_prompt_cache_key(None, None, Some("   ")), None);
        assert_eq!(resolve_prompt_cache_key(None, None, None), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forwards_events_and_stops_at_terminal() {
        let ch = FakeChannel::new();
        let (tx, rx) = mpsc::channel(8);
        tx.send(AssistantMessageEvent::Start {
            partial: empty_assistant("m"),
        })
        .await
        .unwrap();
        tx.send(done_event()).await.unwrap();
        // a frame after the terminal must never be forwarded
        tx.send(AssistantMessageEvent::Ping).await.unwrap();
        drop(tx);

        pump(rx, &ch.writer, Duration::from_secs(30)).await;
        ch.writer.close();

        let mut frames = Vec::new();
        let mut reader = ch.reader;
        while let llm_router::chat::relay::ReadEvent::Msg(m) =
            reader.next(Duration::from_millis(100)).await
        {
            frames.push(m);
        }
        assert_eq!(frames.len(), 2);
        let last: Value = serde_json::from_str(&frames[1]).unwrap();
        assert_eq!(last["type"], "done");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pings_through_silence() {
        let ch = FakeChannel::new();
        let (tx, rx) = mpsc::channel::<AssistantMessageEvent>(8);
        // hold tx open, send nothing for > 2 ping intervals, then terminate
        let pump_task = {
            let writer = ch.writer.clone();
            tokio::spawn(async move { pump(rx, &writer, Duration::from_millis(50)).await })
        };
        tokio::time::sleep(Duration::from_millis(140)).await;
        tx.send(done_event()).await.unwrap();
        drop(tx);
        pump_task.await.unwrap();
        ch.writer.close();

        let mut frames = Vec::new();
        let mut reader = ch.reader;
        while let llm_router::chat::relay::ReadEvent::Msg(m) =
            reader.next(Duration::from_millis(100)).await
        {
            frames.push(m);
        }
        let pings = frames
            .iter()
            .filter(|f| serde_json::from_str::<Value>(f).unwrap()["type"] == "ping")
            .count();
        assert!(
            pings >= 2,
            "want >=2 pings through 140ms of silence, got {pings}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(frames.last().unwrap()).unwrap()["type"],
            "done"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reader_close_stops_the_pump_and_drops_the_receiver() {
        let ch = FakeChannel::new();
        ch.reader.close(); // caller gone before anything is written
        let (tx, rx) = mpsc::channel(8);
        tx.send(AssistantMessageEvent::Start {
            partial: empty_assistant("m"),
        })
        .await
        .unwrap();
        pump(rx, &ch.writer, Duration::from_secs(30)).await; // returns immediately
        // the receiver was consumed and dropped by pump → upstream send fails
        assert!(tx.send(done_event()).await.is_err());
    }
}
