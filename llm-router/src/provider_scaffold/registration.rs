//! Typed registration helpers shared by router provider workers.
//!
//! iii-sdk 0.23 maps typed payload deserialization failures to its generic
//! `invocation_failed` wire error. Providers have an older, stable
//! `provider/invalid_request` contract. This adapter keeps the SDK's generated
//! request and response schemas while letting each provider map malformed
//! payloads to its public error code.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::types::model::AgentFunction;
use crate::types::router::{
    ProviderDeclaration, ProviderStreamInput, ProviderStreamOutput, ToolChoice,
};

/// Register a provider stream. Direct calls skip the router. Check media
/// before decoding, then check tool choice before opening the writer.
pub fn typed_stream<F, Fut, B, X>(
    provider: ProviderDeclaration,
    handler: F,
    on_bad_request: B,
    on_refused: X,
    declared: &'static [crate::types::inputs::InputMapping],
) -> RegisterFunction
where
    F: Fn(ProviderStreamInput) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ProviderStreamOutput, Error>> + Send + 'static,
    B: Fn(serde_json::Error) -> Error + Send + Sync + 'static,
    X: Fn(serde_json::Error) -> Error + Send + Sync + 'static,
{
    typed_async_with_inputs(
        move |input: ProviderStreamInput| {
            let call = check_tool_choice(&provider, &input).map(|()| handler(input));
            async move { call?.await }
        },
        on_bad_request,
        on_refused,
        declared,
    )
}

fn check_tool_choice(
    provider: &ProviderDeclaration,
    input: &ProviderStreamInput,
) -> Result<(), Error> {
    let choice = input.tool_choice.as_ref();
    let tools = input.tools.as_deref();
    let has_tools = tools.is_some_and(|tools| !tools.is_empty());
    if let Some(message) = choice.and_then(|c| c.unsupported_by(provider, has_tools)) {
        return Err(invalid_choice(message));
    }
    check_offered_tools(choice, tools)
}

/// Check a direct stream or token count against the caller's functions.
/// A named choice must still select exactly that function on the wire.
pub fn check_offered_tools(
    choice: Option<&ToolChoice>,
    tools: Option<&[AgentFunction]>,
) -> Result<(), Error> {
    let names = tools
        .unwrap_or_default()
        .iter()
        .map(|tool| tool.name.as_str());
    match choice.and_then(|c| c.problem(names)) {
        Some(message) => Err(invalid_choice(message)),
        None => Ok(()),
    }
}

fn invalid_choice(message: String) -> Error {
    Error::Remote {
        code: "provider/invalid_request".into(),
        message,
        stacktrace: None,
    }
}

/// Register a typed async handler with a caller-owned deserialization error.
pub fn typed_async_with_bad_request<F, T, Fut, R, B>(
    handler: F,
    on_bad_request: B,
) -> RegisterFunction
where
    F: Fn(T) -> Fut + Send + Sync + 'static,
    T: DeserializeOwned + JsonSchema + Send + 'static,
    Fut: Future<Output = Result<R, Error>> + Send + 'static,
    R: Serialize + JsonSchema + Send + 'static,
    B: Fn(serde_json::Error) -> Error + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let on_bad_request = Arc::new(on_bad_request);
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let handler = Arc::clone(&handler);
        let on_bad_request = Arc::clone(&on_bad_request);
        async move {
            let input = serde_json::from_value(payload).map_err(|error| on_bad_request(error))?;
            handler(input).await
        }
    });

    let request_format = serde_json::to_value(
        schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<T>(),
    )
    .expect("typed request schema serializes");

    registration.request_format(request_format)
}

/// [`typed_async_with_bad_request`] behind the media guard: before the
/// payload is decoded, a request whose `messages` hold an audio, video or
/// document block the build does not declare
/// ([`super::inputs::undeclared_media`]) is refused through `on_refused`,
/// without reaching `handler`. The refusal carries the block's path and a
/// fixed reason, never content. `on_bad_request` keeps mapping decode
/// failures as the registration did before; [`sdk_decode_error`] is what the
/// SDK's own typed registration returns.
pub fn typed_async_with_inputs<F, T, Fut, R, B, X>(
    handler: F,
    on_bad_request: B,
    on_refused: X,
    declared: &'static [crate::types::inputs::InputMapping],
) -> RegisterFunction
where
    F: Fn(T) -> Fut + Send + Sync + 'static,
    T: DeserializeOwned + JsonSchema + Send + 'static,
    Fut: Future<Output = Result<R, Error>> + Send + 'static,
    R: Serialize + JsonSchema + Send + 'static,
    B: Fn(serde_json::Error) -> Error + Send + Sync + 'static,
    X: Fn(serde_json::Error) -> Error + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let on_bad_request = Arc::new(on_bad_request);
    let on_refused = Arc::new(on_refused);
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let handler = Arc::clone(&handler);
        let on_bad_request = Arc::clone(&on_bad_request);
        let on_refused = Arc::clone(&on_refused);
        async move {
            let input = decode_guarded(payload, declared, &*on_bad_request, &*on_refused)?;
            handler(input).await
        }
    });
    registration.request_format(schema_of::<T>())
}

/// The guard and the decode [`typed_async_with_inputs`] runs before its
/// handler: a payload whose `messages` hold an undeclared media block is
/// refused through `on_refused`; otherwise it is decoded, a failure going
/// through `on_bad_request`.
pub fn decode_guarded<T: DeserializeOwned>(
    payload: Value,
    declared: &[crate::types::inputs::InputMapping],
    on_bad_request: &dyn Fn(serde_json::Error) -> Error,
    on_refused: &dyn Fn(serde_json::Error) -> Error,
) -> Result<T, Error> {
    if !payload.is_object() {
        return Err(on_bad_request(
            <serde_json::Error as serde::de::Error>::custom("expected a request with named fields"),
        ));
    }
    if let Some(refusal) = payload
        .get("messages")
        .and_then(|messages| super::inputs::undeclared_media(messages, declared))
    {
        return Err(on_refused(<serde_json::Error as serde::de::Error>::custom(
            refusal.to_string(),
        )));
    }
    serde_json::from_value(payload).map_err(on_bad_request)
}

/// The draft-07 schema the SDK's typed registration publishes for `T`, for a
/// registration that sets its formats itself.
pub fn schema_of<T: JsonSchema>() -> Value {
    serde_json::to_value(
        schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<T>(),
    )
    .expect("typed schema serializes")
}

/// The error the SDK's typed registration returns for a payload it cannot
/// decode, for a registration moved onto [`typed_async_with_inputs`] that
/// keeps that answer.
pub fn sdk_decode_error(error: serde_json::Error) -> Error {
    Error::Serde(error.to_string())
}

#[cfg(test)]
mod media_guard_tests {
    use super::*;
    use crate::types::inputs::{InputKind, InputMapping, InputTransport};
    use serde_json::json;

    #[derive(Debug, serde::Deserialize)]
    struct Probe {
        #[allow(dead_code)]
        messages: Vec<Value>,
    }

    fn refused(error: serde_json::Error) -> Error {
        Error::Handler(format!("refused: {error}"))
    }

    fn decode(declared: &[InputMapping], payload: Value) -> Result<Probe, Error> {
        decode_guarded(payload, declared, &sdk_decode_error, &refused)
    }

    fn with(blocks: Value) -> Value {
        json!({ "messages": [{ "role": "user", "timestamp": 1, "content": blocks }] })
    }

    #[test]
    fn an_undeclared_media_block_is_refused_by_path_only() {
        let error = decode(
            &[],
            with(json!([
                { "type": "text", "text": "hi" },
                { "type": "audio", "mime": "audio/wav", "data": "c2VjcmV0" },
            ])),
        )
        .unwrap_err();
        let said = format!("{error:?}");
        assert!(
            said.contains("refused: messages[0].content[1]: audio input is not accepted"),
            "{said}"
        );
        assert!(!said.contains("c2VjcmV0"), "{said}");
    }

    #[test]
    fn text_images_and_references_decode_as_before() {
        decode(
            &[],
            with(json!([
                { "type": "text", "text": "hi" },
                { "type": "image", "mime": "image/png", "data": "AA==" },
                { "type": "file", "attachment_id": "a", "name": "n", "mime": "m", "size": 1 },
            ])),
        )
        .expect("decodes");
    }

    #[test]
    fn a_declared_kind_decodes() {
        const AUDIO: &[InputMapping] = &[InputMapping::new(
            "responses",
            InputKind::Audio,
            InputTransport::Inline,
        )];
        decode(
            AUDIO,
            with(json!([{ "type": "audio", "mime": "audio/wav", "data": "AA==" }])),
        )
        .expect("declared audio decodes");
    }

    #[test]
    fn a_payload_that_does_not_decode_keeps_its_old_error() {
        let error = decode(&[], json!({ "messages": "not a list" })).unwrap_err();
        assert!(matches!(error, Error::Serde(_)), "{error:?}");
    }

    #[test]
    fn direct_calls_require_named_fields_for_requests_and_messages() {
        #[derive(Debug, serde::Deserialize)]
        struct Request {
            messages: Vec<crate::types::messages::AgentMessage>,
        }
        let audio = json!({ "type": "audio", "mime": "audio/wav", "data": "AA==" });
        for payload in [
            json!([[{ "role": "user", "timestamp": 1, "content": [audio] }]]),
            json!({ "messages": [["user", [audio], 1]] }),
            with(json!([["audio", "audio/wav", "AA=="]])),
            with(json!([{ "type": "function_result", "function_call_id": "c",
                          "content": [["video", "video/mp4", "AA=="]] }])),
        ] {
            // Serde also accepts positional structs. The object-only walk
            // must not silently skip the content in that representation.
            let decoded: Request = serde_json::from_value(payload.clone()).unwrap();
            assert_eq!(decoded.messages.len(), 1);
            assert!(decode_guarded::<Request>(payload, &[], &sdk_decode_error, &refused).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn direct_stream_checks_the_offered_tools_even_with_choice_support() {
        let provider = serde_json::from_value(json!({
            "id": "example", "supports_tool_choice": true
        }))
        .unwrap();
        let mut input: ProviderStreamInput = serde_json::from_value(json!({
            "writer_ref": {"channel_id": "c", "access_key": "k", "direction": "write"},
            "model": "sample", "messages": [],
            "tools": [{"name": "todo::add", "description": "Add", "parameters": {}}],
            "tool_choice": {"function_id": "todo::add"}
        }))
        .unwrap();
        check_tool_choice(&provider, &input).unwrap();
        input.tool_choice = Some(ToolChoice::function("todo::remove"));
        assert!(check_tool_choice(&provider, &input).is_err());
        input.tool_choice = Some(ToolChoice::REQUIRED);
        check_tool_choice(&provider, &input).unwrap();
        input.tools = None;
        assert!(check_tool_choice(&provider, &input).is_err());
    }
}
