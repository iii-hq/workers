//! Which inputs a provider build maps, published where a reader finds the
//! build that serves a call: the stream function's registration metadata,
//! which `engine::functions::info` returns per function id (README § Input
//! kinds).
//!
//! A declaration is a provider's claim about its own wire mapping, so each
//! provider tests it against that mapping with [`probe`]. The probe checks
//! text, images and audio (each also in a function result), a file
//! reference, video and a document. The wire must carry declared kinds as
//! parts of their own and omit the reference and undeclared media.
//! A request schema cannot show this. One provider's schema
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

/// The kinds and transports the router accepts in a request today, so the
/// only ones a provider may declare. Audio is accepted per attempt, for a
/// model and a build that both take it (see [`usable`]). The router has
/// video and document blocks too, but refuses them at ingress (see
/// [`uncarried_media`]) until a serving mapping for them is agreed, so a
/// declaration naming one would claim a mapping no request through the
/// router can reach.
pub const ROUTER_CARRIES: &[(InputKind, InputTransport)] = &[
    (InputKind::Text, InputTransport::Inline),
    (InputKind::Image, InputTransport::Inline),
    (InputKind::Audio, InputTransport::Inline),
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

/// The tag of each media block that is sent only where the serving build
/// declares it, with its input kind. `document` is the `file` kind sent as
/// bytes, apart from the legacy byte-less `file` block, which every mapping
/// drops.
pub const MEDIA_BLOCKS: &[(&str, InputKind)] = &[
    ("audio", InputKind::Audio),
    ("video", InputKind::Video),
    ("document", InputKind::File),
];

/// How deep `function_result` blocks may nest inside one another before the
/// walk stops reading and refuses the request.
pub const MAX_RESULT_DEPTH: usize = 4;

/// Why a request holding media is refused. Paths and fixed reasons only: no
/// part of the request's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRefusal {
    /// Where the block sits, as `messages[i].content[j]`, with
    /// `.content[k]` for each function result it is inside.
    pub path: String,
    pub reason: MediaProblem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaProblem {
    Unsupported(InputKind),
    TooDeep,
    InvalidShape,
}

impl std::fmt::Display for MediaRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.reason {
            MediaProblem::Unsupported(kind) => {
                let kind = serde_json::to_value(kind).expect("kind serializes");
                write!(
                    f,
                    "{}: {} input is not accepted",
                    self.path,
                    kind.as_str().unwrap_or("media")
                )
            }
            MediaProblem::InvalidShape => write!(
                f,
                "{}: expected a message or content block with named fields",
                self.path
            ),
            MediaProblem::TooDeep => write!(
                f,
                "{}: function results nest deeper than {MAX_RESULT_DEPTH} levels",
                self.path
            ),
        }
    }
}

/// The first media block in `messages` (the request's `messages` array, as
/// JSON) whose kind `declared` does not list inline on any route. It reads
/// each message's `content` and, inside a `function_result` block, that
/// block's `content`, and nothing else: never a function call's arguments,
/// tool definitions or metadata, so JSON that only looks like a block there
/// is not media. Refuse results nested past [`MAX_RESULT_DEPTH`] and
/// messages or blocks without named fields. A kind declared on one route
/// passes here whatever route the call takes: only the provider knows that
/// route, so a provider that maps a kind on some of its routes refuses it on
/// the others itself, before it sends anything.
pub fn undeclared_media(messages: &Value, declared: &[InputMapping]) -> Option<MediaRefusal> {
    media_refusal(messages, &|kind| {
        declared
            .iter()
            .any(|m| m.kind == kind && m.transport == InputTransport::Inline)
    })
}

/// The first media block in `messages` of a kind the router sends to no
/// provider ([`ROUTER_CARRIES`]), found as [`undeclared_media`] finds one.
pub fn uncarried_media(messages: &Value) -> Option<MediaRefusal> {
    media_refusal(messages, &|kind| {
        ROUTER_CARRIES.contains(&(kind, InputTransport::Inline))
    })
}

fn media_refusal(messages: &Value, allows: &dyn Fn(InputKind) -> bool) -> Option<MediaRefusal> {
    fn walk(
        blocks: &Value,
        path: &str,
        depth: usize,
        allows: &dyn Fn(InputKind) -> bool,
    ) -> Option<MediaRefusal> {
        for (j, block) in blocks.as_array()?.iter().enumerate() {
            let here = format!("{path}.content[{j}]");
            // Serde also accepts positional variants. Only a named tag
            // tells this walk which fields hold content.
            let Some(tag) = block.get("type").and_then(Value::as_str) else {
                return Some(MediaRefusal {
                    path: here,
                    reason: MediaProblem::InvalidShape,
                });
            };
            if let Some((_, kind)) = MEDIA_BLOCKS.iter().find(|(t, _)| *t == tag) {
                if !allows(*kind) {
                    return Some(MediaRefusal {
                        path: here,
                        reason: MediaProblem::Unsupported(*kind),
                    });
                }
            } else if tag == "function_result" {
                if depth >= MAX_RESULT_DEPTH {
                    return Some(MediaRefusal {
                        path: here,
                        reason: MediaProblem::TooDeep,
                    });
                }
                if let Some(refusal) = block
                    .get("content")
                    .and_then(|c| walk(c, &here, depth + 1, allows))
                {
                    return Some(refusal);
                }
            }
        }
        None
    }
    messages
        .as_array()?
        .iter()
        .enumerate()
        .find_map(|(i, message)| {
            if !message.is_object() {
                return Some(MediaRefusal {
                    path: format!("messages[{i}]"),
                    reason: MediaProblem::InvalidShape,
                });
            }
            message
                .get("content")
                .and_then(|content| walk(content, &format!("messages[{i}]"), 0, allows))
        })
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

/// The mappings of `declared`, the serving build's list, that `model`'s
/// catalog entry documents on the same route: what a request to that model
/// and build may hold. Nothing when either side is unknown.
pub fn usable(model: Option<&Model>, declared: Option<&[InputMapping]>) -> Vec<InputMapping> {
    let (Some(model), Some(declared)) = (model, declared) else {
        return Vec::new();
    };
    declared
        .iter()
        .filter(|m| documented(model, &m.route, m.kind, m.transport) == Support::Yes)
        .cloned()
        .collect()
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
    /// Base64 of `iii-probe-audio`.
    pub const AUDIO_DATA: &str = "aWlpLXByb2JlLWF1ZGlv";
    /// Base64 of `iii-probe-result-audio`.
    pub const RESULT_AUDIO_DATA: &str = "aWlpLXByb2JlLXJlc3VsdC1hdWRpbw==";
    /// Base64 of `iii-probe-video` and `iii-probe-document`: the bytes of the
    /// media blocks no build may declare yet.
    pub const UNDECLARED_MEDIA: [&str; 2] = ["aWlpLXByb2JlLXZpZGVv", "aWlpLXByb2JlLWRvY3VtZW50"];

    /// A user message with a text, an image, a file reference, an audio, a
    /// video and a document block, then a function call and its result,
    /// which holds an image and an audio block.
    pub fn messages() -> Vec<AgentMessage> {
        serde_json::from_value(json!([
            { "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": TEXT },
                { "type": "image", "mime": "image/png", "data": IMAGE_DATA },
                { "type": "file", "attachment_id": FILE_ATTACHMENT_ID,
                  "name": "probe.pdf", "mime": "application/pdf", "size": 1 },
                { "type": "audio", "mime": "audio/wav", "data": AUDIO_DATA },
                { "type": "video", "mime": "video/mp4", "data": UNDECLARED_MEDIA[0] },
                { "type": "document", "mime": "application/pdf", "data": UNDECLARED_MEDIA[1] },
            ] },
            { "role": "assistant", "timestamp": 2, "stop_reason": "function_call",
              "model": "probe", "provider": "probe", "content": [
                { "type": "function_call", "id": "call-1", "function_id": "probe::look",
                  "arguments": {} },
            ] },
            { "role": "function_result", "timestamp": 3, "function_call_id": "call-1",
              "function_id": "probe::look", "details": {}, "is_error": false, "content": [
                { "type": "image", "mime": "image/png", "data": RESULT_IMAGE_DATA },
                { "type": "audio", "mime": "audio/wav", "data": RESULT_AUDIO_DATA },
            ] },
        ]))
        .expect("probe messages decode")
    }

    /// Panics unless every mapping is one the router accepts.
    pub fn assert_carried(mappings: &[InputMapping]) {
        for m in mappings {
            assert!(
                ROUTER_CARRIES.contains(&(m.kind, m.transport)),
                "{m:?} names an input the router does not accept"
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
    /// text when declared, each image and each audio block (the user's and
    /// the function result's) as a part of its own exactly when that kind is
    /// declared inline on that route, and never the file. `unproven` names kinds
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
        for marker in [AUDIO_DATA, RESULT_AUDIO_DATA] {
            if declares(InputKind::Audio) {
                assert!(
                    carried_as_part(wire, marker),
                    "on {route}, Audio is declared but the wire does not carry {marker} as a part: {text}"
                );
            } else {
                assert!(
                    !text.contains(marker),
                    "on {route}, Audio is not declared but the wire carries {marker}: {text}"
                );
            }
        }
        assert!(
            !text.contains(FILE_ATTACHMENT_ID),
            "on {route}, the wire carries a file block no provider maps: {text}"
        );
        for marker in UNDECLARED_MEDIA {
            assert!(
                !text.contains(marker),
                "on {route}, the wire carries media no build may declare yet: {text}"
            );
        }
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

    fn user(content: Value) -> Value {
        json!({ "role": "user", "timestamp": 1, "content": content })
    }

    #[test]
    fn each_media_tag_is_the_tag_its_block_serializes_with() {
        use crate::types::content::ContentBlock;
        let blocks = [
            (
                ContentBlock::Audio {
                    mime: "audio/wav".into(),
                    data: "AA==".into(),
                },
                InputKind::Audio,
            ),
            (
                ContentBlock::Video {
                    mime: "video/mp4".into(),
                    data: "AA==".into(),
                },
                InputKind::Video,
            ),
            (
                ContentBlock::Document {
                    mime: "application/pdf".into(),
                    data: "AA==".into(),
                    name: None,
                },
                InputKind::File,
            ),
        ];
        for (block, kind) in blocks {
            let tag = serde_json::to_value(&block).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string();
            assert_eq!(
                MEDIA_BLOCKS
                    .iter()
                    .find(|(t, _)| *t == tag)
                    .map(|(_, k)| *k),
                Some(kind),
                "{tag}"
            );
        }
    }

    #[test]
    fn media_is_refused_by_path_with_a_fixed_reason() {
        let messages = json!([
            user(json!([{ "type": "text", "text": "listen" }])),
            user(json!([
                { "type": "text", "text": "and this" },
                { "type": "audio", "mime": "audio/wav", "data": "c2VjcmV0" },
            ])),
        ]);
        let refusal = undeclared_media(&messages, &[]).expect("audio refused");
        assert_eq!(refusal.path, "messages[1].content[1]");
        assert_eq!(refusal.reason, MediaProblem::Unsupported(InputKind::Audio));
        let said = refusal.to_string();
        assert_eq!(said, "messages[1].content[1]: audio input is not accepted");
        assert!(!said.contains("c2VjcmV0") && !said.contains("listen"));
        // a document is the file kind, apart from the byte-less legacy file block
        let document = json!([user(
            json!([{ "type": "document", "mime": "application/pdf", "data": "AA==" }])
        )]);
        assert_eq!(
            undeclared_media(&document, &[]).unwrap().reason,
            MediaProblem::Unsupported(InputKind::File)
        );
        let legacy = json!([user(
            json!([{ "type": "file", "attachment_id": "a", "name": "n", "mime": "m", "size": 1 }])
        )]);
        assert_eq!(undeclared_media(&legacy, &[]), None);
    }

    #[test]
    fn media_inside_a_function_result_is_found() {
        let messages = json!([
            { "role": "function_result", "timestamp": 1, "function_call_id": "c", "function_id": "f",
              "details": {}, "is_error": false,
              "content": [{ "type": "video", "mime": "video/mp4", "data": "AA==" }] },
            { "role": "assistant", "timestamp": 2, "content": [
                { "type": "function_result", "function_call_id": "c", "content": [
                    { "type": "text", "text": "ok" },
                    { "type": "function_result", "function_call_id": "d", "content": [
                        { "type": "document", "mime": "application/pdf", "data": "AA==" },
                    ] },
                ] },
            ] },
        ]);
        let first = undeclared_media(&messages, &[]).unwrap();
        assert_eq!(
            (first.path.as_str(), first.reason),
            (
                "messages[0].content[0]",
                MediaProblem::Unsupported(InputKind::Video)
            )
        );
        let nested = undeclared_media(&json!([messages[1].clone()]), &[]).unwrap();
        assert_eq!(nested.path, "messages[0].content[0].content[1].content[0]");
        assert_eq!(nested.reason, MediaProblem::Unsupported(InputKind::File));
    }

    #[test]
    fn results_nested_past_the_bound_are_refused_not_read() {
        let mut block = json!({ "type": "text", "text": "deep" });
        for _ in 0..=MAX_RESULT_DEPTH {
            block =
                json!({ "type": "function_result", "function_call_id": "c", "content": [block] });
        }
        let refusal = undeclared_media(&json!([user(json!([block]))]), &[]).expect("too deep");
        assert_eq!(refusal.reason, MediaProblem::TooDeep);
        assert!(refusal.to_string().contains("nest deeper than"));
        // results nested exactly to the bound are read normally
        let mut ok = json!({ "type": "text", "text": "fine" });
        for _ in 0..MAX_RESULT_DEPTH {
            ok = json!({ "type": "function_result", "function_call_id": "c", "content": [ok] });
        }
        assert_eq!(undeclared_media(&json!([user(json!([ok]))]), &[]), None);
    }

    #[test]
    fn lookalike_media_outside_message_content_is_not_media() {
        // a function call's arguments, a result's details and unknown fields
        // can hold JSON shaped like a block; none of it is read
        let messages = json!([
            { "role": "assistant", "timestamp": 1, "content": [
                { "type": "function_call", "id": "c", "function_id": "f",
                  "arguments": { "type": "audio", "data": "AA==",
                                 "content": [{ "type": "video", "data": "AA==" }] } },
            ] },
            { "role": "function_result", "timestamp": 2, "function_call_id": "c", "function_id": "f",
              "details": { "type": "document", "content": [{ "type": "audio" }] }, "is_error": false,
              "content": [{ "type": "text", "text": "{\"type\":\"audio\"}" }] },
            { "role": "user", "timestamp": 3, "metadata": { "type": "video" },
              "content": [{ "type": "image", "mime": "image/png", "data": "AA==" }] },
        ]);
        assert_eq!(undeclared_media(&messages, &[]), None);
        // nor is anything that is not a messages array
        assert_eq!(undeclared_media(&json!({ "type": "audio" }), &[]), None);
    }

    #[test]
    fn a_declared_kind_passes_and_others_are_still_refused() {
        const AUDIO: &[InputMapping] = &[InputMapping::new(
            "responses",
            InputKind::Audio,
            InputTransport::Inline,
        )];
        let messages = json!([user(json!([
            { "type": "audio", "mime": "audio/wav", "data": "AA==" },
            { "type": "video", "mime": "video/mp4", "data": "AA==" },
        ]))]);
        let refusal = undeclared_media(&messages, AUDIO).unwrap();
        assert_eq!(refusal.reason, MediaProblem::Unsupported(InputKind::Video));
        // a transport other than inline is no declaration of inline bytes
        const BY_URL: &[InputMapping] = &[InputMapping::new(
            "responses",
            InputKind::Audio,
            InputTransport::Url,
        )];
        assert_eq!(
            undeclared_media(&messages, BY_URL).unwrap().reason,
            MediaProblem::Unsupported(InputKind::Audio)
        );
    }

    #[test]
    fn audio_passes_the_routers_door_and_video_and_documents_do_not() {
        let holding = |tag: &str| {
            uncarried_media(&json!([user(
                json!([{ "type": tag, "mime": "m", "data": "AA==" }])
            )]))
            .map(|refusal| refusal.reason)
        };
        assert_eq!(holding("audio"), None);
        assert_eq!(
            holding("video"),
            Some(MediaProblem::Unsupported(InputKind::Video))
        );
        assert_eq!(
            holding("document"),
            Some(MediaProblem::Unsupported(InputKind::File))
        );
    }

    #[test]
    fn a_kind_is_usable_only_where_documented_and_declared_on_one_route() {
        let audio = |route| InputMapping::new(route, InputKind::Audio, InputTransport::Inline);
        let model = |inputs: Value| -> Model {
            serde_json::from_value(json!({
                "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
                "inputs": inputs,
            }))
            .unwrap()
        };
        let on = |route: &str, supported: &str| {
            model(
                json!({ route: { "kinds": { "audio": { "inline": { "supported": supported } } } } }),
            )
        };
        let documented = on("responses", "yes");
        let declared = [audio("chat_completions"), audio("responses")];
        assert_eq!(
            usable(Some(&documented), Some(&declared)),
            [audio("responses")]
        );
        // documented on one route and declared on another
        assert_eq!(usable(Some(&documented), Some(&declared[..1])), []);
        // either side unknown, or the vendor says no
        assert_eq!(usable(Some(&documented), None), []);
        assert_eq!(usable(None, Some(&declared)), []);
        assert_eq!(usable(Some(&model(Value::Null)), Some(&declared)), []);
        for supported in ["no", "unknown"] {
            assert_eq!(
                usable(Some(&on("responses", supported)), Some(&declared)),
                []
            );
        }
    }

    #[test]
    #[should_panic(expected = "the router does not accept")]
    fn a_declaration_of_video_is_refused_while_the_router_rejects_video() {
        probe::assert_carried(&[InputMapping::new(
            "responses",
            InputKind::Video,
            InputTransport::Inline,
        )]);
    }
}
