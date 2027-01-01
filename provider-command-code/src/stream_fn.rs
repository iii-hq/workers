use crate::config::config_from_resolve;
use crate::errors::classify_bus_error;
use crate::request::{EMPTY_MESSAGES_ERROR, RequestArgs, build_request};
use crate::sse::synthetic_error;
use crate::upstream::{UpstreamArgs, spawn_upstream};
use crate::{PROVIDER_ID, STATE_SCOPE};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::{ScaffoldCache, derive_affinity_id};
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::router::{ProviderStreamInput, ProviderStreamOutput};

/// The conversation's id, derived so the caller's own session id stays here.
/// A call without a session is a conversation of its own, named after the
/// router's request, which keeps its key when it is retried, or after the
/// channel when the caller sends no key.
fn conversation_id(input: &ProviderStreamInput) -> Option<String> {
    [&input.session_id, &input.resolution_key]
        .into_iter()
        .flatten()
        .find_map(|id| derive_affinity_id(id))
        .or_else(|| derive_affinity_id(&input.writer_ref.channel_id))
}

fn request_args(input: ProviderStreamInput) -> RequestArgs {
    RequestArgs {
        conversation_id: conversation_id(&input),
        system_prompt: input.system_prompt.unwrap_or_default(),
        messages: input.messages,
        tools: input.tools.unwrap_or_default(),
        response_format: input.response_format,
    }
}

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
    cache: ScaffoldCache,
    aborts: StreamAborts,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, cache, aborts) = (iii.clone(), http.clone(), cache.clone(), aborts.clone());
        Box::pin(async move {
            let abort = input
                .resolution_key
                .as_ref()
                .map(|request_id| aborts.register(request_id));
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream(&iii, http, &cache, abort.as_ref(), input, sink.as_ref()).await;
            sink.close();
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

async fn run_stream(
    iii: &IIIClient,
    http: reqwest::Client,
    cache: &ScaffoldCache,
    abort: Option<&AbortGuard>,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone();
    if input.messages.is_empty() {
        let _ = send_event(
            sink,
            &synthetic_error(&model, EMPTY_MESSAGES_ERROR, ErrorKind::Permanent),
        );
        return;
    }

    let token = cache.load_token(iii, STATE_SCOPE).await;
    let resolved = match cache
        .resolve(
            iii,
            PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await
    {
        Ok(resolved) => resolved,
        Err(error) => {
            let kind = classify_bus_error(&error);
            let _ = send_event(
                sink,
                &synthetic_error(
                    &model,
                    format!("router::provider::resolve failed: {error}"),
                    kind,
                ),
            );
            return;
        }
    };
    let config = match config_from_resolve(&model, input.max_output_tokens, &resolved) {
        Ok(config) => config,
        Err(error) => {
            let _ = send_event(
                sink,
                &synthetic_error(&model, error.to_string(), ErrorKind::Permanent),
            );
            return;
        }
    };
    if let Err(refused) = require_local(input.local_only, &config.base_url) {
        let _ = send_event(
            sink,
            &synthetic_error(&model, refused, ErrorKind::Permanent),
        );
        return;
    }

    let mut warnings = Vec::new();
    if input.thinking_level.is_some() {
        warnings.push(
            "thinking_level ignored: the Command Code catalog does not report a portable reasoning-control capability"
                .to_string(),
        );
    }
    let request = match build_request(&config, &request_args(input), &mut warnings) {
        Ok(request) => request,
        Err(message) => {
            let _ = send_event(
                sink,
                &synthetic_error(&model, message, ErrorKind::Permanent),
            );
            return;
        }
    };
    if abort.is_some_and(AbortGuard::is_fired) {
        return;
    }
    let receiver = spawn_upstream(
        http,
        UpstreamArgs {
            url: request.url,
            model,
            dialect: request.dialect,
            body: request.body,
            headers: request.headers,
            warnings,
        },
    );
    let kind = match abort {
        Some(abort) => pump_abortable(receiver, sink, PING_INTERVAL, abort.watch()).await,
        None => pump(receiver, sink, PING_INTERVAL).await,
    };
    if kind == Some(ErrorKind::AuthExpired) {
        cache.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The conversation id of the request built from a router input.
    fn sent(session_id: Option<&str>, resolution_key: Option<&str>, channel: &str) -> String {
        let input = serde_json::from_value(json!({
            "writer_ref": { "channel_id": channel, "access_key": "key", "direction": "write" },
            "session_id": session_id,
            "resolution_key": resolution_key,
            "model": "command-code/gpt-5.4",
            "messages": [],
        }))
        .expect("provider input");
        request_args(input).conversation_id.expect("an id")
    }

    #[test]
    fn a_conversation_keeps_its_id_across_calls() {
        let id = sent(Some("s_1"), Some("request-1"), "channel-1");
        assert_eq!(id, sent(Some("s_1"), Some("request-2"), "channel-2"));
        assert_ne!(id, sent(Some("s_2"), Some("request-1"), "channel-1"));
        assert_ne!(id, "s_1");
    }

    #[test]
    fn a_call_without_a_session_keeps_its_id_when_retried() {
        for none in [None, Some(""), Some("  ")] {
            let id = sent(none, Some("request-1"), "channel-1");
            assert_eq!(id, sent(none, Some("request-1"), "channel-2"));
            assert_ne!(id, sent(none, Some("request-2"), "channel-1"));
        }
        assert_ne!(sent(None, None, "channel-1"), sent(None, None, "channel-2"));
    }
}
