//! Audio in a chat request: the Responses `input_audio` part, and the check
//! that refuses audio this provider cannot send before anything leaves.
//! OpenAI documents it for the models `curated::enrich` lists with audio,
//! on api.openai.com's Responses route only.
//! https://developers.openai.com/api/docs/guides/audio-understanding
use crate::config::OpenaiConfig;
use llm_router::types::content::ContentBlock;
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

fn data_url_prefix(media_type: &str) -> String {
    format!("data:{media_type};base64,")
}

/// The Responses content part for one recording; `None` for a type
/// [`refusal`] refuses.
pub fn responses_part(mime: &str, data: &str) -> Option<Value> {
    let prefix = data_url_prefix(media_type(mime)?);
    Some(json!({ "type": "input_audio", "audio_url": prefix + data }))
}

/// Why a request holding audio cannot be sent with `cfg`; `None` when it
/// holds none or all of it can. Names the message and a fixed reason, never
/// content.
pub fn refusal(messages: &[AgentMessage], cfg: &OpenaiConfig) -> Option<String> {
    messages.iter().enumerate().find_map(|(i, message)| {
        // The wire maps the blocks a user message or a function result holds
        // itself, not what sits in a result nested inside them.
        let (content, mapped) = match message {
            AgentMessage::User(m) => (&m.content, true),
            AgentMessage::FunctionResult(m) => (&m.content, true),
            AgentMessage::Assistant(m) => (&m.content, false),
            AgentMessage::Custom(m) => (&m.content, false),
        };
        let reason = content
            .iter()
            .find_map(|block| block_problem(block, mapped, cfg))?;
        Some(format!("messages[{i}]: {reason}"))
    })
}

fn block_problem(block: &ContentBlock, mapped: bool, cfg: &OpenaiConfig) -> Option<String> {
    let (mime, data) = match block {
        ContentBlock::Audio { mime, data } => (mime, data),
        ContentBlock::FunctionResult { content, .. } => {
            return content
                .iter()
                .find_map(|inner| block_problem(inner, false, cfg));
        }
        _ => return None,
    };
    if !is_documented_endpoint(&cfg.api_url) {
        return Some("audio input is only sent to OpenAI's own Responses endpoint".into());
    }
    if !crate::curated::takes_audio(&cfg.model) {
        return Some(format!(
            "OpenAI documents no audio input for model {}",
            cfg.model
        ));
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
    use crate::config::ApiMode;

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
        let said = refusal(messages, &cfg(model, api_url)).expect("refused");
        assert!(!said.contains("c2VjcmV0"), "echoes content: {said}");
        said
    }

    #[test]
    fn audio_goes_out_only_on_the_documented_model_and_route() {
        let messages = [message("user", json!([audio("audio/wav")]))];
        let astra = "gpt-6.3-astra";
        assert_eq!(refusal(&messages, &cfg(astra, RESPONSES)), None);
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
        assert_eq!(refusal(&text, &cfg("m", "https://gateway.test/v1")), None);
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
        assert_eq!(refusal(&direct, &cfg("gpt-6.3-astra", RESPONSES)), None);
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
        assert_eq!(refusal(&of(room), &cfg), None);
        let said = refusal(&of(room + 1), &cfg).expect("one byte over is refused");
        assert!(said.contains("at most"), "{said}");
    }
}
