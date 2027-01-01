//! Audio in a chat request: the Responses `input_audio` part, and the check
//! that refuses audio this provider cannot send before anything leaves.
//! OpenAI documents it for the models `curated::enrich` lists with audio,
//! on api.openai.com's Responses route only. The operator can list other
//! addresses that pass requests on to it (`relay_urls`).
//! https://developers.openai.com/api/docs/guides/audio-understanding
use crate::config::{ApiMode, OpenaiConfig};
use llm_router::provider_scaffold::http::is_relay;
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind};
use llm_router::types::messages::AgentMessage;
use serde_json::{Value, json};

/// The containers sent, by the media type the guide names. It lists
/// `audio/pcm` too, which needs a sample rate the audio block has no field
/// for.
pub const TYPES: [&str; 5] = [
    "audio/wav",
    "audio/mpeg",
    "audio/mp4",
    "audio/webm",
    "audio/ogg",
];

/// Largest inline recording: the data URL, prefix and base64 included.
pub const MAX_DATA_URL_BYTES: u64 = 50 * 1024 * 1024;

/// The documented media type `mime` names, its parameters
/// (`audio/webm;codecs=opus`) and case aside.
fn media_type(mime: &str) -> Option<&'static str> {
    let bare = mime.split(';').next().unwrap_or_default().trim();
    TYPES.into_iter().find(|t| t.eq_ignore_ascii_case(bare))
}

/// OpenAI's own Responses endpoint, the one the guide documents.
fn is_documented_endpoint(api_url: &str) -> bool {
    reqwest::Url::parse(api_url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("api.openai.com")
            && url.port().is_none()
            && url.path().trim_end_matches('/') == "/v1/responses"
    })
}

/// Whether `api_url` is sent audio: OpenAI's own Responses endpoint, or one
/// the operator lists as passing requests on to it.
pub fn is_taken_at(api_url: &str, relay_urls: &[String]) -> bool {
    is_documented_endpoint(api_url)
        || (ApiMode::from_url(api_url) == ApiMode::Responses && is_relay(api_url, relay_urls))
}

fn data_url_prefix(media_type: &str) -> String {
    format!("data:{media_type};base64,")
}

/// The Responses content part for one recording; `None` for a type
/// [`refusal`] refuses.
pub fn responses_part(mime: &str, data: &str) -> Option<Value> {
    let prefix = data_url_prefix(media_type(mime)?);
    Some(json!({ "type": "input_audio", "audio_url": prefix + data }))
}

/// A message's blocks, and whether the wire maps them: those a user message
/// or a function result holds itself, not what sits in a result nested inside
/// them.
fn content_of(message: &AgentMessage) -> (&[ContentBlock], bool) {
    match message {
        AgentMessage::User(m) => (&m.content, true),
        AgentMessage::FunctionResult(m) => (&m.content, true),
        AgentMessage::Assistant(m) => (&m.content, false),
        AgentMessage::Custom(m) => (&m.content, false),
    }
}

/// Whether any block of `messages` is audio, however deep.
pub fn is_held(messages: &[AgentMessage]) -> bool {
    fn holds(blocks: &[ContentBlock]) -> bool {
        blocks.iter().any(|block| match block {
            ContentBlock::Audio { .. } => true,
            ContentBlock::FunctionResult { content, .. } => holds(content),
            _ => false,
        })
    }
    messages.iter().any(|message| holds(content_of(message).0))
}

/// Why a request holding audio cannot be sent with `cfg`; `None` when it
/// holds none or all of it can. Names the message and a fixed reason, never
/// content.
pub fn refusal(
    messages: &[AgentMessage],
    cfg: &OpenaiConfig,
    relay_urls: &[String],
) -> Option<String> {
    let taken = is_taken_at(&cfg.api_url, relay_urls);
    messages.iter().enumerate().find_map(|(i, message)| {
        let (content, mapped) = content_of(message);
        let reason = content
            .iter()
            .find_map(|block| block_problem(block, mapped, taken, &cfg.model))?;
        Some(format!("messages[{i}]: {reason}"))
    })
}

/// `event` with an error's message replaced by what failed in our own words
/// and the upstream's error code, when the message is its whole answer and
/// the code a plain word. The rest of the upstream's text is dropped: it could
/// quote the recording it refuses.
pub fn in_our_words(event: AssistantMessageEvent) -> AssistantMessageEvent {
    let AssistantMessageEvent::Error { mut error } = event else {
        return event;
    };
    let what = match error.error_kind {
        Some(ErrorKind::AuthExpired) => "OpenAI refused this account's credential",
        Some(ErrorKind::RateLimited) => "This OpenAI account has reached a limit",
        Some(ErrorKind::ContextOverflow) => {
            "The conversation with the recording is too long for the model"
        }
        Some(ErrorKind::Transient) => "The request with the recording was not finished",
        _ => "The model didn't take the recording",
    };
    let code = error.error_message.as_deref().and_then(error_code);
    let what = match code.as_deref() {
        _ if error.is_usage_limit() => "This OpenAI account has reached its usage limit",
        Some("insufficient_quota" | "credit_balance_exhausted") => {
            "This OpenAI account has no credit left"
        }
        _ => what,
    };
    error.error_message = Some(match code {
        Some(code) => format!("{what} ({code})."),
        None => format!("{what}."),
    });
    AssistantMessageEvent::Error { error }
}

/// The `code`, else the `type`, of an OpenAI error envelope, when it is a
/// short word such as `audio_too_large`.
fn error_code(body: &str) -> Option<String> {
    let body: Value = serde_json::from_str(body).ok()?;
    let word = |key: &str| {
        let word = body.get("error")?.get(key)?.as_str()?;
        let plain = word.len() <= 48
            && word.starts_with(|c: char| c.is_ascii_lowercase())
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '_');
        plain.then(|| word.to_string())
    };
    word("code").or_else(|| word("type"))
}

fn block_problem(block: &ContentBlock, mapped: bool, taken: bool, model: &str) -> Option<String> {
    let (mime, data) = match block {
        ContentBlock::Audio { mime, data } => (mime, data),
        ContentBlock::FunctionResult { content, .. } => {
            return content
                .iter()
                .find_map(|inner| block_problem(inner, false, taken, model));
        }
        _ => return None,
    };
    if !taken {
        return Some(
            "audio input is only sent to OpenAI's own Responses endpoint, or to one listed under relay_urls"
                .into(),
        );
    }
    if !crate::curated::takes_audio(model) {
        return Some(format!("OpenAI documents no audio input for model {model}"));
    }
    if !mapped {
        return Some(
            "audio is only sent from a user message or directly inside a function result".into(),
        );
    }
    let Some(media_type) = media_type(mime) else {
        return Some(format!(
            "this audio type is not accepted; use one of {}",
            TYPES.join(", ")
        ));
    };
    let bytes = (data_url_prefix(media_type).len() + data.len()) as u64;
    (bytes > MAX_DATA_URL_BYTES).then(|| {
        format!(
            "the recording is {bytes} bytes as a data URL; OpenAI takes {MAX_DATA_URL_BYTES} at most"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESPONSES: &str = "https://api.openai.com/v1/responses";

    fn cfg(model: &str, api_url: &str) -> OpenaiConfig {
        OpenaiConfig {
            credential_value: "sk-test".into(),
            model: model.into(),
            max_tokens: None,
            api_url: api_url.into(),
            api_mode: ApiMode::from_url(api_url),
        }
    }

    fn message(role: &str, content: Value) -> AgentMessage {
        let mut message = json!({ "role": role, "timestamp": 1, "content": content });
        let extra = match role {
            "assistant" => json!({ "stop_reason": "end", "model": "m", "provider": "openai" }),
            "function_result" => json!({ "function_call_id": "c", "function_id": "f",
                                         "details": {}, "is_error": false }),
            "custom" => json!({ "custom_type": "note" }),
            _ => json!({}),
        };
        message
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(message).expect("message decodes")
    }

    fn audio(mime: &str) -> Value {
        json!({ "type": "audio", "mime": mime, "data": "c2VjcmV0" })
    }

    fn refused(messages: &[AgentMessage], model: &str, api_url: &str) -> String {
        let said = refusal(messages, &cfg(model, api_url), &[]).expect("refused");
        assert!(!said.contains("c2VjcmV0"), "echoes content: {said}");
        said
    }

    #[test]
    fn audio_goes_out_only_on_the_documented_model_and_route() {
        let messages = [message("user", json!([audio("audio/wav")]))];
        let astra = "gpt-6.3-astra";
        assert_eq!(refusal(&messages, &cfg(astra, RESPONSES), &[]), None);
        for elsewhere in [
            "https://api.openai.com/v1/chat/completions",
            "https://gateway.test/v1/responses",
            "http://api.openai.com/v1/responses",
            "https://api.openai.com:8443/v1/responses",
            "https://api.openai.com/other/responses",
        ] {
            let said = refused(&messages, astra, elsewhere);
            assert!(said.contains("own Responses endpoint"), "{said}");
        }
        let said = refused(&messages, "gpt-6.2-astra", RESPONSES);
        assert!(said.contains("gpt-6.2-astra"), "{said}");
        // no audio, no refusal, wherever it goes
        let text = [message("user", json!([{ "type": "text", "text": "hi" }]))];
        let gateway = cfg("m", "https://gateway.test/v1");
        assert_eq!(refusal(&text, &gateway, &[]), None);
    }

    #[test]
    fn a_listed_relay_is_sent_audio_and_no_other_address() {
        const RELAY: &str = "http://127.0.0.1:8317/v1/responses";
        let messages = [message("user", json!([audio("audio/wav")]))];
        let said = |api_url: &str, relays: &[&str]| {
            let relays: Vec<String> = relays.iter().map(ToString::to_string).collect();
            let said = refusal(&messages, &cfg("gpt-6.3-astra", api_url), &relays);
            assert!(
                !said.as_deref().unwrap_or("").contains("c2VjcmV0"),
                "{said:?}"
            );
            said
        };
        assert_eq!(said(RELAY, &[RELAY]), None);
        assert_eq!(said(&format!("{RELAY}/"), &["http://x", RELAY]), None);
        // the list adds to OpenAI's own address, it does not replace it
        assert_eq!(said(RESPONSES, &[RELAY]), None);
        for other in [
            "http://127.0.0.1:8318/v1/responses",
            "https://127.0.0.1:8317/v1/responses",
            "http://127.0.0.1:8317/other/responses",
            "http://127.0.0.1:8317/v1/responses?to=x",
            "http://127.0.0.1:8317/v1/chat/completions",
        ] {
            assert!(said(other, &[RELAY]).is_some(), "{other}");
            assert!(said(RELAY, &[other]).is_some(), "{other}");
        }
        // a listed address of another route carries no audio part
        let chat = "http://127.0.0.1:8317/v1/chat/completions";
        assert!(said(chat, &[chat]).is_some());
        assert!(said(RELAY, &["", "not a url"]).is_some());
    }

    #[test]
    fn an_error_keeps_its_kind_and_code_and_drops_the_upstreams_words() {
        let said = |kind: ErrorKind, message: &str| {
            let event = crate::sse::synthetic_error_event(message, "m", kind);
            let AssistantMessageEvent::Error { error } = in_our_words(event) else {
                panic!("stays an error");
            };
            assert_eq!(error.error_kind, Some(kind));
            error.error_message.expect("has a message")
        };
        let body = |code: &str| {
            json!({ "error": { "message": "got 'data:audio/wav;base64,c2VjcmV0'",
                               "type": "invalid_request_error", "code": code } })
            .to_string()
        };
        assert_eq!(
            said(ErrorKind::Permanent, &body("audio_too_large")),
            "The model didn't take the recording (audio_too_large)."
        );
        assert_eq!(
            said(ErrorKind::Permanent, &body("insufficient_quota")),
            "This OpenAI account has no credit left (insufficient_quota)."
        );
        // a code that is no plain word is dropped as well
        assert_eq!(
            said(ErrorKind::Permanent, &body("c2VjcmV0")),
            "The model didn't take the recording (invalid_request_error)."
        );
        for kind in [
            ErrorKind::Permanent,
            ErrorKind::ContextOverflow,
            ErrorKind::RateLimited,
            ErrorKind::AuthExpired,
            ErrorKind::Transient,
        ] {
            let said = said(kind, "bad audio 'c2VjcmV0'");
            assert!(!said.contains("c2VjcmV0"), "{said}");
            assert!(said.ends_with('.') && !said.contains('('), "{said}");
        }
    }

    #[test]
    fn audio_is_found_however_deep() {
        let deep = json!([{ "type": "function_result", "function_call_id": "c", "content": [
            { "type": "function_result", "function_call_id": "d", "content": [audio("audio/wav")] },
        ] }]);
        assert!(is_held(&[message("assistant", deep)]));
        let text = json!([{ "type": "text", "text": "{\"type\":\"audio\"}" }]);
        assert!(!is_held(&[message("user", text)]));
    }

    #[test]
    fn audio_the_wire_would_drop_is_refused() {
        let nested = json!([{ "type": "function_result", "function_call_id": "c",
                              "content": [audio("audio/wav")] }]);
        for (role, content) in [
            ("assistant", json!([audio("audio/wav")])),
            ("custom", json!([audio("audio/wav")])),
            ("user", nested.clone()),
            ("function_result", nested),
        ] {
            let messages = [
                message("user", json!([audio("audio/wav")])),
                message(role, content),
            ];
            let said = refused(&messages, "gpt-6.3-astra", RESPONSES);
            assert!(said.starts_with("messages[1]: "), "{role}: {said}");
            assert!(said.contains("only sent from"), "{role}: {said}");
        }
        let direct = [message("function_result", json!([audio("audio/ogg")]))];
        let cfg = cfg("gpt-6.3-astra", RESPONSES);
        assert_eq!(refusal(&direct, &cfg, &[]), None);
    }

    #[test]
    fn types_are_the_documented_ones_with_parameters_dropped() {
        assert_eq!(
            responses_part("Audio/WebM; codecs=opus", "AA=="),
            Some(json!({ "type": "input_audio", "audio_url": "data:audio/webm;base64,AA==" }))
        );
        for mime in ["audio/pcm", "audio/flac", "video/mp4", ""] {
            assert_eq!(responses_part(mime, "AA=="), None, "{mime}");
            let said = refused(
                &[message("user", json!([audio(mime)]))],
                "gpt-6.3-astra",
                RESPONSES,
            );
            assert!(said.contains("audio/mpeg"), "{said}");
        }
    }

    #[test]
    fn the_size_limit_counts_the_whole_data_url() {
        let of = |bytes: usize| {
            [message(
                "user",
                json!([{ "type": "audio", "mime": "audio/wav", "data": "A".repeat(bytes) }]),
            )]
        };
        let room = MAX_DATA_URL_BYTES as usize - "data:audio/wav;base64,".len();
        let cfg = cfg("gpt-6.3-astra", RESPONSES);
        assert_eq!(refusal(&of(room), &cfg, &[]), None);
        let said = refusal(&of(room + 1), &cfg, &[]).expect("one byte over is refused");
        assert!(said.contains("at most"), "{said}");
    }
}
