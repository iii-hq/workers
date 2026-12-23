//! Which inputs a provider build maps, published where a reader finds the
//! build that serves a call: the stream function's registration metadata,
//! which `engine::functions::info` returns per function id (README § Input
//! kinds).
//!
//! A declaration is a provider's claim about its own wire mapping, so each
//! provider tests it against that mapping with [`probe`]: the wire it builds
//! from a text, an image and a file block, and from an image inside a
//! function result, must carry a declared kind as a part of its own and
//! never a file. A request schema cannot do this; one provider's schema
//! takes image blocks its mapper replaces with a marker. The probe shows
//! what a build sends, not that the vendor accepts that shape: a route whose
//! shape is unproven is left undeclared, which reads as `no`.
//!
//! New kinds or transports need the router (and every reader) upgraded
//! before a provider declares or documents them: an older reader cannot
//! parse a value it does not know, so it reads that whole declaration, or
//! that catalog entry's `inputs`, as nothing known.

use serde_json::{Map, Value};

use crate::types::inputs::{InputKind, InputMapping, InputTransport, Support};
use crate::types::model::Model;

/// The registration-metadata key under which a stream function lists its
/// mappings.
pub const METADATA_KEY: &str = "chat_inputs";

/// The kinds and transports the router's own content blocks carry. A
/// declaration naming anything else claims a mapping no request can reach.
pub const ROUTER_CARRIES: &[(InputKind, InputTransport)] = &[
    (InputKind::Text, InputTransport::Inline),
    (InputKind::Image, InputTransport::Inline),
];

/// `metadata` with `mappings` listed under [`METADATA_KEY`]. A non-object
/// `metadata` is replaced by an object holding only the list.
pub fn with_mappings(metadata: Value, mappings: &[InputMapping]) -> Value {
    let mut object = match metadata {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    object.insert(
        METADATA_KEY.into(),
        serde_json::to_value(mappings).expect("input mappings serialize"),
    );
    Value::Object(object)
}

/// The mappings a function's registration metadata declares. `None` when it
/// declares none, as a build older than declarations does, or when the list
/// cannot be read: either way nothing is known about that build.
pub fn declared(metadata: Option<&Value>) -> Option<Vec<InputMapping>> {
    serde_json::from_value(metadata?.get(METADATA_KEY)?.clone()).ok()
}

/// What `model`'s catalog entry documents for `kind` over `transport` on
/// `route`. Anything not listed is [`Support::Unknown`].
pub fn documented(
    model: &Model,
    route: &str,
    kind: InputKind,
    transport: InputTransport,
) -> Support {
    model
        .inputs
        .as_ref()
        .and_then(|routes| routes.get(route))
        .and_then(|route| route.kinds.get(&kind))
        .and_then(|transports| transports.get(&transport))
        .map_or(Support::Unknown, |support| support.supported)
}

/// Whether iii can send `kind` over `transport` on `route`: `yes` only when
/// the vendor documents it and the serving build declares it; `no` when the
/// vendor documents `no` or the build declares and leaves it out; otherwise
/// `unknown`, which callers treat as `no`. Text is sent as always; this
/// answer is for what else a caller may hand a model. The route is the
/// caller's to know: a provider's route for a call is its own choice and is
/// not published, so a caller that cannot tell it takes the answer for every
/// route the provider might use.
pub fn effective(
    documented: Support,
    declared: Option<&[InputMapping]>,
    route: &str,
    kind: InputKind,
    transport: InputTransport,
) -> Support {
    if documented == Support::No {
        return Support::No;
    }
    let Some(declared) = declared else {
        return Support::Unknown;
    };
    let maps = declared
        .iter()
        .any(|m| m.route == route && m.kind == kind && m.transport == transport);
    match (maps, documented) {
        (false, _) => Support::No,
        (true, Support::Yes) => Support::Yes,
        (true, _) => Support::Unknown,
    }
}

/// Marked messages and the check that a provider's wire carries what it
/// declares, as a part of its own. For provider tests.
pub mod probe {
    use serde_json::{Value, json};

    use super::{InputKind, InputMapping, InputTransport, ROUTER_CARRIES};
    use crate::types::messages::AgentMessage;

    pub const TEXT: &str = "iii-probe-text";
    /// Base64 of `iii-probe-image`.
    pub const IMAGE_DATA: &str = "aWlpLXByb2JlLWltYWdl";
    /// Base64 of `iii-probe-result-image`.
    pub const RESULT_IMAGE_DATA: &str = "aWlpLXByb2JlLXJlc3VsdC1pbWFnZQ==";
    pub const FILE_ATTACHMENT_ID: &str = "iii-probe-file";

    /// A user message with a text, an image and a file block, then a
    /// function call and its result, which holds an image.
    pub fn messages() -> Vec<AgentMessage> {
        serde_json::from_value(json!([
            { "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": TEXT },
                { "type": "image", "mime": "image/png", "data": IMAGE_DATA },
                { "type": "file", "attachment_id": FILE_ATTACHMENT_ID,
                  "name": "probe.pdf", "mime": "application/pdf", "size": 1 },
            ] },
            { "role": "assistant", "timestamp": 2, "stop_reason": "function_call",
              "model": "probe", "provider": "probe", "content": [
                { "type": "function_call", "id": "call-1", "function_id": "probe::look",
                  "arguments": {} },
            ] },
            { "role": "function_result", "timestamp": 3, "function_call_id": "call-1",
              "function_id": "probe::look", "details": {}, "is_error": false, "content": [
                { "type": "image", "mime": "image/png", "data": RESULT_IMAGE_DATA },
            ] },
        ]))
        .expect("probe messages decode")
    }

    /// Panics unless every mapping is one the router's blocks can carry.
    pub fn assert_carried(mappings: &[InputMapping]) {
        for m in mappings {
            assert!(
                ROUTER_CARRIES.contains(&(m.kind, m.transport)),
                "{m:?} names an input no router content block carries"
            );
        }
    }

    /// Whether `s` is `marker` as bytes on their own: the bare base64, or a
    /// `data:` URL holding only it. Base64 pasted into prose is neither.
    fn is_bytes(s: &str, marker: &str) -> bool {
        s == marker || (s.starts_with("data:") && s.ends_with(&format!(";base64,{marker}")))
    }

    /// Where in `wire` `marker` sits as bytes on their own: the object keys
    /// it is found under.
    fn keys_holding(wire: &Value, marker: &str, key: &str, out: &mut Vec<String>) {
        match wire {
            Value::String(s) if is_bytes(s, marker) => out.push(key.to_string()),
            Value::Array(items) => items.iter().for_each(|v| keys_holding(v, marker, key, out)),
            Value::Object(map) => map
                .iter()
                .for_each(|(k, v)| keys_holding(v, marker, k, out)),
            _ => {}
        }
    }

    /// Whether `marker` is carried as a part of its own: as bytes on their
    /// own, in a field that is not a text field.
    fn carried_as_part(wire: &Value, marker: &str) -> bool {
        let mut keys = Vec::new();
        keys_holding(wire, marker, "", &mut keys);
        keys.iter()
            .any(|k| !matches!(k.as_str(), "text" | "content" | "output" | ""))
    }

    /// Panics unless `wire`, built on `route` from [`messages`], carries the
    /// text when declared, each image (the user's and the function
    /// result's) as a part of its own exactly when an inline image is
    /// declared on that route, and never the file. `unproven` names kinds
    /// the route sends although the build does not declare them, because
    /// the vendor's acceptance of that shape is not shown, and the check
    /// holds that they are sent; an undeclared kind reads as `no`, so naming
    /// one there can only narrow what callers send. Only `Image` is read
    /// from it.
    pub fn assert_matches(
        route: &str,
        mappings: &[InputMapping],
        wire: &Value,
        unproven: &[InputKind],
    ) {
        assert_carried(mappings);
        let text = serde_json::to_string(wire).expect("wire serializes");
        let declares = |kind| {
            mappings.iter().any(|m| {
                m.route == route && m.kind == kind && m.transport == InputTransport::Inline
            })
        };
        assert_eq!(
            text.contains(TEXT),
            declares(InputKind::Text),
            "on {route}, the text is {} but the wire {} it: {text}",
            if declares(InputKind::Text) {
                "declared"
            } else {
                "not declared"
            },
            if text.contains(TEXT) {
                "carries"
            } else {
                "drops"
            },
        );
        for marker in [IMAGE_DATA, RESULT_IMAGE_DATA] {
            let carried = carried_as_part(wire, marker);
            if declares(InputKind::Image) {
                assert!(
                    carried,
                    "on {route}, Image is declared but the wire does not carry {marker} as a part: {text}"
                );
            } else if unproven.contains(&InputKind::Image) {
                assert!(
                    carried,
                    "on {route}, Image is named unproven but the wire does not carry {marker}: {text}"
                );
            } else {
                assert!(
                    !carried,
                    "on {route}, Image is not declared but the wire carries {marker} as a part: {text}"
                );
            }
        }
        assert!(
            !text.contains(FILE_ATTACHMENT_ID),
            "on {route}, the wire carries a file block no provider maps: {text}"
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bytes_pasted_into_text_are_not_a_part() {
            let pasted =
                json!([{ "role": "user", "content": [{ "type": "text", "text": IMAGE_DATA }] }]);
            assert!(!carried_as_part(&pasted, IMAGE_DATA));
            let flat = json!([{ "role": "user", "content": format!("see {IMAGE_DATA}") }]);
            assert!(!carried_as_part(&flat, IMAGE_DATA));
            // prose under any other key is not a part either
            let instructions = json!({ "instructions": format!("see {IMAGE_DATA}") });
            assert!(!carried_as_part(&instructions, IMAGE_DATA));
            let anthropic = json!([{ "source": { "type": "base64", "data": IMAGE_DATA } }]);
            assert!(carried_as_part(&anthropic, IMAGE_DATA));
            let part = json!([{ "content": [{ "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{IMAGE_DATA}") } }] }]);
            assert!(carried_as_part(&part, IMAGE_DATA));
        }

        #[test]
        fn the_probe_messages_decode() {
            assert_eq!(messages().len(), 3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::inputs::{RouteInputs, TransportSupport};
    use serde_json::json;
    use std::collections::BTreeMap;

    const OPENAI_LIKE: &[InputMapping] = &[
        InputMapping::new("chat_completions", InputKind::Text, InputTransport::Inline),
        InputMapping::new("chat_completions", InputKind::Image, InputTransport::Inline),
    ];

    #[test]
    fn mappings_go_beside_the_existing_metadata_and_read_back() {
        let metadata = with_mappings(json!({ "internal": true }), OPENAI_LIKE);
        assert_eq!(metadata["internal"], true);
        assert_eq!(declared(Some(&metadata)).as_deref(), Some(OPENAI_LIKE));
    }

    #[test]
    fn a_build_that_declares_nothing_is_unknown_not_text_only() {
        assert_eq!(declared(None), None);
        assert_eq!(declared(Some(&json!({ "internal": true }))), None);
        // an unreadable list is no declaration either
        assert_eq!(declared(Some(&json!({ METADATA_KEY: "image" }))), None);
        assert_eq!(
            declared(Some(
                &json!({ METADATA_KEY: [{ "route": "x", "kind": "smell", "transport": "inline" }] })
            )),
            None
        );
    }

    #[test]
    fn support_is_yes_only_when_documented_and_declared() {
        let image = |documented, declared| {
            effective(
                documented,
                declared,
                "chat_completions",
                InputKind::Image,
                InputTransport::Inline,
            )
        };
        assert_eq!(image(Support::Yes, Some(OPENAI_LIKE)), Support::Yes);
        assert_eq!(image(Support::Unknown, Some(OPENAI_LIKE)), Support::Unknown);
        assert_eq!(image(Support::No, Some(OPENAI_LIKE)), Support::No);
        // an older build that declares nothing
        assert_eq!(image(Support::Yes, None), Support::Unknown);
        assert_eq!(image(Support::No, None), Support::No);
        // a build that declares, but not this kind, route or transport
        assert_eq!(image(Support::Yes, Some(&OPENAI_LIKE[..1])), Support::No);
        let audio = effective(
            Support::Yes,
            Some(OPENAI_LIKE),
            "chat_completions",
            InputKind::Audio,
            InputTransport::Inline,
        );
        assert_eq!(audio, Support::No);
        let other_route = effective(
            Support::Yes,
            Some(OPENAI_LIKE),
            "responses",
            InputKind::Image,
            InputTransport::Inline,
        );
        assert_eq!(other_route, Support::No);
        let by_url = effective(
            Support::Yes,
            Some(OPENAI_LIKE),
            "chat_completions",
            InputKind::Image,
            InputTransport::Url,
        );
        assert_eq!(by_url, Support::No);
    }

    #[test]
    fn a_catalog_entry_without_inputs_documents_nothing() {
        let mut model: Model = serde_json::from_value(json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
        }))
        .unwrap();
        let image = |model: &Model| {
            documented(
                model,
                "chat_completions",
                InputKind::Image,
                InputTransport::Inline,
            )
        };
        assert_eq!(image(&model), Support::Unknown);
        let mut kinds = BTreeMap::new();
        kinds.insert(
            InputKind::Image,
            BTreeMap::from([(
                InputTransport::Inline,
                TransportSupport {
                    supported: Support::Yes,
                    limits: None,
                    evidence: vec![],
                },
            )]),
        );
        model.inputs = Some(BTreeMap::from([(
            "chat_completions".to_string(),
            RouteInputs {
                request_limits: None,
                kinds,
            },
        )]));
        assert_eq!(image(&model), Support::Yes);
        assert_eq!(
            documented(
                &model,
                "responses",
                InputKind::Image,
                InputTransport::Inline
            ),
            Support::Unknown
        );
        assert_eq!(
            documented(
                &model,
                "chat_completions",
                InputKind::Image,
                InputTransport::Url
            ),
            Support::Unknown
        );
    }

    #[test]
    fn a_catalog_entry_whose_inputs_this_router_cannot_read_keeps_the_rest() {
        let model: Model = serde_json::from_value(json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
            "supports_vision": true,
            "inputs": { "chat_completions": { "kinds": { "hologram": {} } } },
        }))
        .expect("an unknown kind does not fail the entry");
        assert_eq!(model.inputs, None);
        assert_eq!(model.supports_vision, Some(true));
    }

    #[test]
    #[should_panic(expected = "no router content block carries")]
    fn a_declaration_of_audio_is_refused_while_the_router_has_no_audio_block() {
        probe::assert_carried(&[InputMapping::new(
            "responses",
            InputKind::Audio,
            InputTransport::Inline,
        )]);
    }
}
