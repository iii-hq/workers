//! The providers that speak Anthropic's Messages, each in Rust and in iii side by side: each on an engine of its own, with the
//! same calls made up at random, the same answers from a made-up Anthropic, and the same asked of both: what Anthropic gets, and
//! what the router hears.
//!
//! `SAME`: how many calls of each kind (400), `SEED`: which ones. The environment of both decides the rest, such as
//! `PROVIDER_ANTHROPIC_CACHE_MESSAGES_TTL=1h`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient, RegisterFunction, errors::Error, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

// ── chance

struct Rng(u64);
impl Rng {
    fn n(&mut self, most: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545F4914F6CDD1D) >> 33) % most
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.n(n) == 0
    }
    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.n(all.len() as u64) as usize]
    }
    fn many<T>(&mut self, most: u64, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.n(most + 1)).map(|_| f(self)).collect()
    }
    /// One more field, now and then.
    fn maybe(&mut self, to: &mut Value, n: u64, name: &str, f: impl FnOnce(&mut Self) -> Value) {
        if self.one_in(n) {
            to[name] = f(self)
        }
    }
}

const WORDS: &[&str] = &[
    "hi",
    "",
    " ",
    "what is\nthis?",
    "héllo wörld",
    "日本語 🙂",
    "a \"quoted\" \\ text",
    "\u{0}\u{1f}",
    "data: x\n\n",
    "{\"a\":1}",
    "a longer text that goes on for a while, so that a split can fall into the middle of it",
];
const MODELS: &[&str] = &[
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
    "claude-sonnet-5",
    "claude-sonnet-4-6",
    "claude-haiku-5-5",
    "claude-haiku-4-5-20251001",
    "claude-fable-5-1",
    "claude-opus-4-8",
    "claude-opus-4-7",
    "claude-opus-4-6",
    "claude-sonnet-5.5",
    "claude-mystery-9",
    "anthropic/claude-opus-5",
    "claude-opus-5-preview",
];
fn word(r: &mut Rng) -> Value {
    json!(r.of(WORDS))
}
fn any_json(r: &mut Rng, deep: u64) -> Value {
    match r.n(if deep == 0 { 6 } else { 9 }) {
        0 => Value::Null,
        1 => json!(r.one_in(2)),
        2 => json!(r.n(1000)),
        3 => json!(r.n(1000) as f64 / 8.0 - 20.0),
        4 | 5 => word(r),
        6 => Value::Array(r.many(3, |r| any_json(r, deep - 1))),
        _ => any_object(r, deep - 1),
    }
}
fn any_object(r: &mut Rng, deep: u64) -> Value {
    let names = ["a", "b", "path", "ünï", "type", "command", ""];
    let all = r.many(4, |r| (r.of(&names).to_string(), any_json(r, deep)));
    Value::Object(all.into_iter().collect())
}

// ── a call

const IDS: &[&str] = &["toolu_1", "toolu_2", "toolu_3", "c-4"];
const NAMES: &[&str] = &[
    "shell::run",
    "state::get",
    "web::search",
    "plain",
    "a_b::c-d",
];
fn words(r: &mut Rng) -> Value {
    json!({"type": "text", "text": word(r)})
}
fn picture(r: &mut Rng) -> Value {
    json!({"type": "image", "mime": r.of(&["image/png", "image/jpeg"]), "data": "aGVsbG8="})
}
fn user_part(r: &mut Rng) -> Value {
    match r.n(40) {
        0 => json!({"type": r.of(&["audio", "video", "document"]), "mime": "x/y", "data": "eA=="}),
        1 => {
            json!({"type": "function_result", "function_call_id": r.of(IDS), "content": r.many(2, words)})
        }
        2 => {
            json!({"type": "function_result", "function_call_id": r.of(IDS), "content": r.many(2, picture), "is_error": r.one_in(2)})
        }
        3..10 => picture(r),
        _ => words(r),
    }
}
fn thought(r: &mut Rng) -> Value {
    let mut t = json!({"type": "thinking", "text": word(r)});
    if !r.one_in(3) {
        t["signature"] = json!(r.of(&["c2ln", "", "YWJj"]));
    }
    t
}
fn model_part(r: &mut Rng) -> Value {
    match r.n(12) {
        0..3 => thought(r),
        3 => json!({"type": "redacted_thinking", "data": r.of(&["eHl6", ""])}),
        4..8 => {
            json!({"type": "function_call", "id": r.of(IDS), "function_id": r.of(NAMES), "arguments": if r.one_in(6) { any_json(r, 2) } else { any_object(r, 2) }})
        }
        _ => words(r),
    }
}
fn message(r: &mut Rng, at: usize) -> Value {
    let mut m = match r.n(12) {
        0..4 => json!({"role": "user", "content": r.many(3, user_part)}),
        4..8 => json!({
            "role": "assistant", "content": r.many(4, model_part), "stop_reason": r.of(&["end", "function_call", "length"]),
            "model": "claude-opus-5", "provider": if r.one_in(5) { "openai" } else { "anthropic" },
        }),
        8..11 => {
            let content = r.many(3, |r| if r.one_in(4) { picture(r) } else { words(r) });
            let mut m = json!({"role": "function_result", "function_call_id": r.of(IDS), "function_id": r.of(NAMES), "content": content, "is_error": r.one_in(4)});
            m["details"] = Value::Null;
            r.maybe(&mut m, 2, "details", |r| {
                if r.one_in(2) {
                    json!({"status": "denied", "reason": word(r)})
                } else {
                    any_json(r, 2)
                }
            });
            m
        }
        _ => {
            json!({"role": "custom", "custom_type": "note", "content": [words(r)], "display": "x", "details": {"a": 1}})
        }
    };
    m["timestamp"] = json!(at);
    m
}
fn schema(r: &mut Rng, deep: u64) -> Value {
    let mut s = match r.n(if deep == 0 { 4 } else { 8 }) {
        0 => json!({"type": "string"}),
        1 => json!({"type": ["integer", "null"]}),
        2 => json!({"enum": ["a", "b"]}),
        3 => {
            if r.one_in(4) {
                json!({"type": "object"})
            } else {
                json!({"type": "number", "const": 4})
            }
        }
        4 => json!({"type": "array", "items": schema(r, deep - 1)}),
        5 => {
            json!({r.of(&["anyOf", "allOf", "oneOf"]).to_string(): [schema(r, deep - 1), schema(r, deep - 1)]})
        }
        _ => {
            let mut o = json!({"type": "object", "properties": {"minimum": schema(r, deep - 1), "b/c~d": schema(r, deep - 1)}});
            r.maybe(&mut o, 3, "additionalProperties", |r| {
                if r.one_in(3) {
                    schema(r, 0)
                } else {
                    json!(r.one_in(2))
                }
            });
            r.maybe(&mut o, 3, "required", |_| json!(["minimum"]));
            r.maybe(&mut o, 4, "$defs", |r| json!({"x": schema(r, deep - 1)}));
            o
        }
    };
    for name in [
        "minimum",
        "maxLength",
        "minItems",
        "maxItems",
        "multipleOf",
        "exclusiveMaximum",
    ] {
        r.maybe(&mut s, 9, name, |r| json!(r.n(4)));
    }
    r.maybe(&mut s, 5, "description", word);
    r.maybe(&mut s, 9, "title", word);
    r.maybe(&mut s, 12, "default", |r| any_json(r, 1));
    s
}
fn reply_as(r: &mut Rng) -> Value {
    let mut f = json!({"type": "json"});
    if !r.one_in(8) {
        f["schema"] = schema(r, 3);
    }
    f
}
fn function(r: &mut Rng) -> Value {
    json!({"name": r.of(NAMES), "description": word(r), "parameters": if r.one_in(5) { any_json(r, 1) } else { schema(r, 2) }})
}
fn known(r: &mut Rng, id: &str) -> Value {
    let mut m = json!({"id": id, "provider": "anthropic", "context_window": 200000, "max_output_tokens": 64000});
    for name in [
        "supports_thinking",
        "supports_xhigh",
        "supports_thinking_off",
    ] {
        if !r.one_in(3) {
            m[name] = json!(!r.one_in(3));
        }
    }
    r.maybe(&mut m, 2, "reasoning_efforts", |r| {
        let all = ["low", "medium", "high", "xhigh", "max", "ultra"];
        json!(
            all.iter()
                .filter(|_| !r.one_in(3))
                .map(|e| json!({"effort": e}))
                .collect::<Vec<_>>()
        )
    });
    r.maybe(&mut m, 2, "speeds", |r| {
        json!(r.many(
            2,
            |r| json!({"speed": r.of(&["fast", "turbo"]), "pricing": {"input": 1.0, "output": 2.0}})
        ))
    });
    m
}
/// The Rust worker has one result for two calls of the same id. Each has its own in iii, as Anthropic wants it, so no id comes
/// again here. One that stays away from its call stays as it is. A message of the model that says nothing and calls nothing
/// leaves two of the user in a row there, which are one here, so there is none.
fn each_call_its_own_id(mut all: Vec<Value>) -> Vec<Value> {
    let says = |b: &Value| b["type"] == "function_call" || b["type"] == "text" && b["text"] != "";
    all.retain(|m| m["role"] != "assistant" || m["content"].as_array().unwrap().iter().any(says));
    let mut last = std::collections::HashMap::new();
    for (i, m) in all.iter_mut().enumerate() {
        if m["role"] == "assistant" {
            for (k, b) in m["content"].as_array_mut().unwrap().iter_mut().enumerate() {
                if b["type"] == "function_call" {
                    let id = b["id"].as_str().unwrap().to_string();
                    b["id"] = json!(format!("{id}-{i}-{k}"));
                    last.insert(id, b["id"].clone());
                }
            }
        } else if let Some(id) = m["function_call_id"].as_str().and_then(|id| last.get(id)) {
            m["function_call_id"] = id.clone();
        }
    }
    all
}
fn a_call(r: &mut Rng, at: usize) -> Value {
    let model = *r.of(MODELS);
    let n = 1 + r.n(7) as usize;
    let messages: Vec<Value> = if r.one_in(40) {
        vec![]
    } else {
        (0..n).map(|i| message(r, i)).collect()
    };
    let mut c = json!({"model": model, "messages": each_call_its_own_id(messages)});
    r.maybe(&mut c, 2, "system_prompt", word);
    r.maybe(&mut c, 3, "system_sections", |r| {
        json!(r.many(6, |r| {
            let mut s = json!({"text": word(r)});
            r.maybe(&mut s, 2, "cache_boundary", |r| json!(!r.one_in(4)));
            s
        }))
    });
    r.maybe(&mut c, 2, "tools", |r| json!(r.many(4, function)));
    r.maybe(&mut c, 4, "response_format", reply_as);
    r.maybe(&mut c, 2, "thinking_level", |r| {
        json!(r.of(&["off", "minimal", "low", "medium", "high", "xhigh"]))
    });
    r.maybe(&mut c, 3, "max_output_tokens", |r| json!(1 + r.n(9000)));
    r.maybe(&mut c, 2, "provider_options", |r| {
        let mut o = json!({});
        r.maybe(&mut o, 2, "reasoning_effort", |r| {
            json!(r.of(&[
                "max", " HIGH ", "default", "", "off", "none", "xhigh", "ultra", "hihg", "minimal"
            ]))
        });
        r.maybe(&mut o, 2, "speed", |r| {
            json!(r.of(&["fast", "fast", "standard", "turbo", "", " fast "]))
        });
        o
    });
    r.maybe(&mut c, 2, "model_meta", |r| known(r, model));
    r.maybe(&mut c, 2, "session_id", |_| json!("s_1"));
    r.maybe(&mut c, 2, "resolution_key", |_| json!(format!("run-{at}")));
    r.maybe(&mut c, 20, "local_only", |r| json!(r.one_in(2)));
    r.maybe(
        &mut c,
        9,
        "cache_intent",
        |_| json!({"surface_digest": "sha256:abc"}),
    );
    c
}

// ── an answer of Anthropic's

#[derive(Clone)]
struct Reply {
    pieces: Vec<Vec<u8>>,
    close: bool,
    /// It says nothing more after them, for this long.
    then_waits: Duration,
}
fn counts(r: &mut Rng) -> Value {
    let mut c = json!({});
    for name in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ] {
        if !r.one_in(3) {
            c[name] = json!(r.n(150000));
        }
    }
    r.maybe(
        &mut c,
        3,
        "cache_creation",
        |r| json!({"ephemeral_1h_input_tokens": r.n(5000), "ephemeral_5m_input_tokens": 1}),
    );
    r.maybe(&mut c, 3, "speed", |r| json!(r.of(&["fast", "standard"])));
    c
}
fn dropped(r: &mut Rng) -> Value {
    json!(r.many(
        2,
        |r| json!({"type": "thinking_dropped", "message_index": r.n(3)})
    ))
}
fn events(r: &mut Rng) -> Vec<(String, Value)> {
    let mut out: Vec<Value> = vec![];
    if !r.one_in(20) {
        let mut m = json!({"id": "msg_1", "usage": counts(r)});
        r.maybe(&mut m, 8, "input_transformations", dropped);
        out.push(json!({"type": "message_start", "message": m}));
    }
    for i in 0..r.n(5) {
        let at = if r.one_in(25) { json!(5000) } else { json!(i) };
        let (block, deltas): (Value, Vec<Value>) = match r.n(9) {
            0..4 => (
                json!({"type": "text", "text": ""}),
                r.many(6, |r| json!({"type": "text_delta", "text": word(r)})),
            ),
            4 | 5 => {
                let whole = any_object(r, 2).to_string();
                let cut = r.n(whole.len() as u64 + 1) as usize;
                let cut = (0..=cut)
                    .rev()
                    .find(|c| whole.is_char_boundary(*c))
                    .unwrap();
                let end = if r.one_in(6) { cut } else { whole.len() };
                (
                    json!({"type": "tool_use", "id": r.of(IDS), "name": r.of(NAMES).replace("::", "__"), "input": {}}),
                    vec![
                        json!({"type": "input_json_delta", "partial_json": &whole[..cut]}),
                        json!({"type": "input_json_delta", "partial_json": &whole[cut..end.max(cut)]}),
                    ],
                )
            }
            6 => {
                let mut all = r.many(
                    3,
                    |r| json!({"type": "thinking_delta", "thinking": word(r)}),
                );
                all.push(json!({"type": "signature_delta", "signature": "c2ln"}));
                (json!({"type": "thinking", "thinking": ""}), all)
            }
            7 => (json!({"type": "redacted_thinking", "data": "eHl6"}), vec![]),
            _ => (
                json!({"type": "server_tool_use", "id": "x", "name": "y"}),
                vec![json!({"type": "input_json_delta", "partial_json": "{}"})],
            ),
        };
        out.push(json!({"type": "content_block_start", "index": at, "content_block": block}));
        for d in deltas {
            out.push(json!({"type": "content_block_delta", "index": at, "delta": d}));
            if r.one_in(10) {
                out.push(json!({"type": "ping"}));
            }
        }
        if !r.one_in(12) {
            out.push(json!({"type": "content_block_stop", "index": at}));
        }
    }
    if r.one_in(15) {
        out.push(json!({"type": "error", "error": {"type": r.of(&["overloaded_error", "invalid_request_error", "odd"]), "message": r.of(&["Overloaded", "prompt is too long: 9", ""])}}));
    }
    let mut d = json!({"type": "message_delta", "delta": {"stop_reason": r.of(&["end_turn", "tool_use", "max_tokens", "refusal", "pause_turn"])}, "usage": counts(r)});
    r.maybe(&mut d, 8, "input_transformations", dropped);
    out.push(d);
    if !r.one_in(15) {
        out.push(json!({"type": "message_stop"}));
    }
    out.into_iter()
        .map(|e| (e["type"].as_str().unwrap().to_string(), e))
        .collect()
}
/// The same bytes, cut anywhere.
fn cut_up(r: &mut Rng, all: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let mut at = 0;
    while at < all.len() {
        let n = 1 + if r.one_in(3) { r.n(7) } else { r.n(400) } as usize;
        let end = (at + n).min(all.len());
        out.push(all[at..end].to_vec());
        at = end;
    }
    out
}
fn sent(r: &mut Rng, status: &str, headers: &str, body: &[u8], lost: bool) -> Reply {
    let mut all = format!("HTTP/1.1 {status}\r\n{headers}").into_bytes();
    let how = r.n(3);
    match how {
        0 => all.extend(b"connection: close\r\n\r\n"),
        1 => all.extend(
            format!(
                "Content-Length: {}\r\n\r\n",
                body.len() + if lost { 9 } else { 0 }
            )
            .into_bytes(),
        ),
        _ => all.extend(b"Transfer-Encoding: chunked\r\n\r\n"),
    }
    if how == 2 {
        for p in cut_up(r, body) {
            all.extend(format!("{:x}\r\n", p.len()).into_bytes());
            all.extend(p);
            all.extend(b"\r\n");
        }
        if !lost {
            all.extend(b"0\r\n\r\n");
        }
    } else {
        all.extend(body);
    }
    Reply {
        pieces: cut_up(r, &all),
        close: how == 0 || lost,
        then_waits: Duration::ZERO,
    }
}
/// The same in the way of OpenAI, for the models that are asked so: what it thinks, then what it says, and then its calls. Text
/// after a call is a part of its own here, and goes to the first text there.
fn chat_events(r: &mut Rng) -> Vec<String> {
    let mut all = vec![];
    let chunk = |delta: Value| json!({"choices": [{"index": 0, "delta": delta}]}).to_string();
    let mut calls = 0;
    for kind in [r.n(2), 2 + r.n(2), 4 + r.n(3), 4 + r.n(3)] {
        match kind {
            0 => {
                let field = *r.of(&["reasoning", "reasoning_content"]);
                all.extend(
                    r.many(3, word)
                        .into_iter()
                        .map(|w| chunk(json!({ field: w }))),
                );
            }
            2 => all.extend(
                r.many(4, word)
                    .into_iter()
                    .map(|w| chunk(json!({"content": w}))),
            ),
            1 | 3 | 4 => {}
            _ => {
                let args = any_object(r, 2).to_string();
                let cut = (0..=r.n(args.len() as u64 + 1) as usize)
                    .rev()
                    .find(|i| args.is_char_boundary(*i))
                    .unwrap();
                all.push(chunk(json!({"tool_calls": [{"index": calls, "id": format!("call_{calls}"), "type": "function", "function": {"name": r.of(NAMES).replace("::", "__"), "arguments": ""}}]})));
                for part in [&args[..cut], &args[cut..]] {
                    if !part.is_empty() {
                        all.push(chunk(json!({"tool_calls": [{"index": calls, "function": {"arguments": part}}]})));
                    }
                }
                calls += 1;
            }
        }
    }
    if r.one_in(12) {
        all.push(json!({"error": {"message": r.of(&["Overloaded", "context length"]), "type": r.of(&["server_error", "overloaded_error", "rate_limit_exceeded"])}}).to_string());
    }
    if !r.one_in(9) {
        all.push(json!({"choices": [{"index": 0, "delta": {}, "finish_reason": r.of(&["stop", "length", "tool_calls", "odd"])}]}).to_string());
    }
    if !r.one_in(4) {
        let read = r.n(900);
        all.push(json!({"choices": [], "usage": {"prompt_tokens": read, "completion_tokens": r.n(900), "prompt_tokens_details": {"cached_tokens": r.n(read + 1)}}}).to_string());
    }
    if !r.one_in(9) {
        all.push("[DONE]".into());
    }
    all
}
/// The same in the way of Google's Interactions: one step after the other.
fn google_events(r: &mut Rng) -> Vec<(String, Value)> {
    let mut out = vec![
        json!({"event_type": "interaction.created", "interaction": {"id": "i_1", "status": "in_progress"}}),
    ];
    let counts = |r: &mut Rng| {
        let mut c = json!({});
        for name in [
            "total_input_tokens",
            "total_output_tokens",
            "total_thought_tokens",
            "total_cached_tokens",
        ] {
            r.maybe(&mut c, 2, name, |r| json!(r.n(9000)));
        }
        c
    };
    for i in 0..r.n(5) {
        let text = |r: &mut Rng| json!({"type": "text", "text": word(r)});
        let (step, deltas): (Value, Vec<Value>) = match r.n(8) {
            0..3 => (
                if r.one_in(4) {
                    json!({"type": "model_output", "content": r.many(2, text)})
                } else {
                    json!({"type": "model_output"})
                },
                r.many(6, text),
            ),
            3 | 4 => {
                let mut step = json!({"type": "thought"});
                r.maybe(&mut step, 5, "signature", |_| json!("c2ln"));
                r.maybe(&mut step, 5, "summary", |r| json!(r.many(2, text)));
                let mut all = r.many(
                    3,
                    |r| json!({"type": "thought_summary", "content": text(r)}),
                );
                if !r.one_in(4) {
                    all.push(json!({"type": "thought_signature", "signature": "YWJj"}));
                }
                (step, all)
            }
            5 | 6 => {
                let whole = any_object(r, 2);
                let args = whole.to_string();
                let cut = (0..=r.n(args.len() as u64 + 1) as usize)
                    .rev()
                    .find(|c| args.is_char_boundary(*c))
                    .unwrap();
                let mut step = json!({"type": "function_call", "id": r.of(IDS), "name": r.of(NAMES).replace("::", "__"), "arguments": {}});
                if r.one_in(4) {
                    step["arguments"] = whole;
                    (step, vec![])
                } else {
                    (
                        step,
                        vec![
                            json!({"type": "arguments_delta", "arguments": &args[..cut]}),
                            json!({"type": "arguments_delta", "arguments": &args[cut..]}),
                        ],
                    )
                }
            }
            _ => (
                json!({"type": "google_search_call", "id": "x"}),
                vec![json!({"type": "text_annotation", "x": 1})],
            ),
        };
        if !r.one_in(15) {
            out.push(json!({"event_type": "step.start", "index": i, "step": step}));
        }
        for d in deltas {
            out.push(json!({"event_type": "step.delta", "index": i, "delta": d}));
        }
        if !r.one_in(15) {
            let mut stop = json!({"event_type": "step.stop", "index": i});
            r.maybe(&mut stop, 3, "usage", counts);
            out.push(stop);
        }
    }
    let words = [
        "rate_limit_exceeded",
        "invalid_request",
        "safety",
        "malformed_function_call",
        "quota_exceeded",
        "image_safety",
        "odd",
    ];
    if r.one_in(15) {
        let code = if r.one_in(3) {
            json!(r.of(&[429, 400, 503, 13]))
        } else {
            json!(r.of(&words))
        };
        out.push(json!({"event_type": "error", "error": {"code": code, "message": r.of(&["slow", "The input token count exceeds the maximum", "no"])}}));
    }
    if !r.one_in(12) {
        let status = *r.of(&[
            "completed",
            "completed",
            "requires_action",
            "incomplete",
            "requires_continuation",
            "failed",
            "cancelled",
            "odd",
        ]);
        let mut i = json!({"id": "i_1", "status": status, "usage": counts(r)});
        if status == "failed" && !r.one_in(3) {
            i["errors"] = json!([{"code": r.of(&words), "message": "it failed"}]);
        }
        out.push(json!({"event_type": "interaction.completed", "interaction": i}));
    }
    out.into_iter()
        .map(|e| (e["event_type"].as_str().unwrap().to_string(), e))
        .collect()
}
fn google_refuses(r: &mut Rng) -> (&'static str, String) {
    let status = *r.of(&[
        "400 Bad Request",
        "401 Unauthorized",
        "402 Payment Required",
        "403 Forbidden",
        "404 Not Found",
        "413 Payload Too Large",
        "429 Too Many Requests",
        "500 Internal Server Error",
        "503 Service Unavailable",
    ]);
    let e = json!({"error": match r.n(5) {
        0 => json!({"code": 400, "message": "API key not valid.", "status": "INVALID_ARGUMENT", "details": [{"@type": "x", "reason": "API_KEY_INVALID"}]}),
        1 => json!({"code": 429, "message": "Your prepayment credits are depleted.", "status": "RESOURCE_EXHAUSTED"}),
        2 => json!({"code": "invalid_request", "message": "The input token count exceeds the maximum number of tokens allowed"}),
        3 => json!({"code": r.of(&["not_found", "authentication", "too_many_requests", "new_word", "api_error"]), "message": "no"}),
        _ => json!({"code": 400, "message": "Request contains an invalid argument."}),
    }});
    let body = match r.n(5) {
        0 => format!("event: error\ndata: {e}\n\n"),
        1 => json!([e]).to_string(),
        2 => r.of(&["", "no", "<html>gateway</html>"]).to_string(),
        _ => e.to_string(),
    };
    (status, body)
}
fn an_answer(r: &mut Rng, who: &str, chat: bool) -> Reply {
    if who == "gemini" && r.one_in(6) {
        let (status, body) = google_refuses(r);
        return sent(r, status, "", body.as_bytes(), false);
    }
    if who != "gemini" && r.one_in(8) {
        let bodies = [
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: too high"}}"#,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 300000 tokens"}}"#,
            r#"{"error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
            r#"{"error":{"message":"speed: fast mode is not available"}}"#,
            "",
            "upstream said no",
            "<html>context window</html>",
        ];
        let body = *r.of(&bodies);
        let status = *r.of(&[
            "400 Bad Request",
            "403 Forbidden",
            "404 Not Found",
            "413 Payload Too Large",
            "429 Too Many Requests",
            "500 Internal Server Error",
            "529 ",
            "301 Moved Permanently",
        ]);
        // What is said to be wrong with the request comes with a 400. The Rust worker of Command Code looks at no other status then.
        let status = if who == "command-code" && body.contains("invalid_request_error") {
            "400 Bad Request"
        } else {
            status
        };
        let mut headers = "content-type: application/json\r\n".to_string();
        // Who is not Anthropic does not say these. Here they are read from anybody.
        if r.one_in(2) && !chat {
            headers += &format!(
                "anthropic-ratelimit-unified-status: {}\r\n",
                r.of(&["rejected", "Rejected", "allowed"])
            );
            headers += &format!(
                "anthropic-ratelimit-unified-representative-claim: {}\r\n",
                r.of(&["five_hour", "seven_day", "seven_day_opus", "odd"])
            );
            if r.one_in(2) {
                headers += &format!(
                    "anthropic-ratelimit-unified-reset: {}\r\n",
                    r.of(&["1798800000", "1798800000.5", "soon", "-4", "0"])
                );
            }
            headers += "anthropic-ratelimit-unified-5h-reset: 1798700000\r\nanthropic-ratelimit-unified-7d-reset: 1798900000\r\n";
        }
        return sent(r, status, &headers, body.as_bytes(), false);
    }
    let line = if r.one_in(5) { "\r\n" } else { "\n" };
    let mut body = String::new();
    let all: Vec<(Option<String>, String)> = if chat {
        chat_events(r).into_iter().map(|e| (None, e)).collect()
    } else if who == "gemini" {
        google_events(r)
            .into_iter()
            .map(|(name, mut e)| {
                if r.one_in(4) {
                    e.as_object_mut().unwrap().remove("event_type");
                }
                (Some(name), e.to_string())
            })
            .collect()
    } else {
        events(r)
            .into_iter()
            .map(|(name, mut e)| {
                // Thinking that only Anthropic can read goes missing in the Rust worker of Command Code.
                if who == "command-code" && e["content_block"]["type"] == "redacted_thinking" {
                    e["content_block"] = json!({"type": "thinking", "thinking": ""});
                }
                (Some(name.to_string()), e.to_string())
            })
            .collect()
    };
    for (name, e) in all {
        if let Some(name) = name
            && (!r.one_in(9) || !e.contains(&name))
        {
            body += &format!("event: {name}{line}");
        }
        body += &format!("data: {e}{line}{line}");
        if r.one_in(40) {
            body += &format!(": a comment{line}{line}");
        }
    }
    let mut bytes = body.into_bytes();
    let mut lost = false;
    match r.n(12) {
        0 => bytes.truncate(r.n(bytes.len() as u64 + 1) as usize),
        1 => {
            bytes.truncate(r.n(bytes.len() as u64 + 1) as usize);
            lost = true
        }
        2 => {
            while bytes.ends_with(b"\n") || bytes.ends_with(b"\r") {
                bytes.pop();
            }
        }
        _ => {}
    }
    let mut headers = "content-type: text/event-stream\r\n".to_string();
    if who == "gemini" && r.one_in(2) {
        headers += &format!(
            "x-gemini-service-tier: {}\r\n",
            r.of(&["priority", "standard", "Priority", ""])
        );
    }
    sent(r, "200 OK", &headers, &bytes, lost)
}

// ── one side

/// The Rust worker, or the one in iii.
async fn start_rust(who: &str, url: &str) {
    let iii = register_worker(url, test_init_options());
    match who {
        "anthropic" => real_anthropic::register::register_provider(iii).await,
        "claude-code" => real_claude_code::register::register_provider(iii).await,
        "gemini" => real_gemini::register::register_provider(iii).await,
        "command-code" => real_command_code::register::register_provider(iii).await,
        _ => unreachable!("{who}"),
    }
    .unwrap();
}
fn start_ours(who: &str, url: &str) {
    provider_shim::register::start_all(
        &register_worker(url, test_init_options()),
        &format!("provider-{who}"),
    );
}

struct Side {
    /// The provider.
    who: &'static str,
    /// Its functions run on it.
    iii: IIIClient,
    replies: Arc<Mutex<VecDeque<Reply>>>,
    asked: Arc<Mutex<Vec<Value>>>,
    told: Arc<Mutex<Vec<Value>>>,
    /// Connections that were made, and those that the worker closed while they waited.
    lines: Arc<Mutex<(usize, usize)>>,
}
async fn read_request(
    sock: &mut tokio::net::TcpStream,
    rest: &mut Vec<u8>,
) -> Option<(String, Vec<u8>)> {
    let mut chunk = [0u8; 65536];
    loop {
        if let Some(end) = rest.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&rest[..end]).to_string();
            let n = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|n| n.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if rest.len() >= end + 4 + n {
                let body = rest[end + 4..end + 4 + n].to_vec();
                rest.drain(..end + 4 + n);
                return Some((head, body));
            }
        }
        match sock.read(&mut chunk).await {
            Ok(n) if n > 0 => rest.extend_from_slice(&chunk[..n]),
            _ => return None,
        }
    }
}
impl Side {
    async fn new(who: &'static str, engine: &str, resolved: &Value, path: &str) -> Side {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}{path}", listener.local_addr().unwrap());
        let (replies, asked, told) = (
            Arc::new(Mutex::new(VecDeque::<Reply>::new())),
            Arc::new(Mutex::new(vec![])),
            Arc::new(Mutex::new(vec![])),
        );
        let (r, a) = (replies.clone(), asked.clone());
        let lines = Arc::new(Mutex::new((0, 0)));
        let l = lines.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let _ = sock.set_nodelay(true);
                let (r, a, l) = (r.clone(), a.clone(), l.clone());
                l.lock().unwrap().0 += 1;
                tokio::spawn(async move {
                    let mut rest = vec![];
                    while let Some((head, body)) = read_request(&mut sock, &mut rest).await {
                        let mut lines = head.lines();
                        let first = lines.next().unwrap_or("").to_string();
                        let mut headers: Vec<String> = lines
                            .filter_map(|l| l.split_once(':'))
                            .map(|(n, v)| (n.to_ascii_lowercase(), v.trim()))
                            .filter(|(n, _)| {
                                [
                                    "x-api-key",
                                    "x-goog-api-key",
                                    "authorization",
                                    "anthropic-version",
                                    "anthropic-beta",
                                    "content-type",
                                ]
                                .contains(&n.as_str())
                            })
                            .map(|(n, v)| format!("{n}: {v}"))
                            .collect();
                        headers.sort();
                        let body: Value = serde_json::from_slice(&body)
                            .unwrap_or(json!(String::from_utf8_lossy(&body)));
                        a.lock()
                            .unwrap()
                            .push(json!({"line": first, "headers": headers, "body": body}));
                        let Some(reply) = r.lock().unwrap().pop_front() else {
                            return;
                        };
                        for p in &reply.pieces {
                            if sock.write_all(p).await.is_err() {
                                return;
                            }
                        }
                        if !reply.then_waits.is_zero() {
                            let mut more = [0u8; 1];
                            if let Ok(Ok(0) | Err(_)) =
                                tokio::time::timeout(reply.then_waits, sock.read(&mut more)).await
                            {
                                l.lock().unwrap().1 += 1;
                                return;
                            }
                        }
                        if reply.close {
                            return;
                        }
                    }
                });
            }
        });
        let iii = register_worker(engine, test_init_options());
        let mut resolved = resolved.clone();
        resolved["api_url"] = json!(url);
        let resolved_sign_in = resolved.as_object_mut().unwrap().remove("sign_in");
        let answers = move |v: Value| {
            let v = v.clone();
            move |_: Value| {
                let v = v.clone();
                async move { Ok::<Value, Error>(v) }
            }
        };
        iii.register_function(
            "state::get",
            RegisterFunction::new_async(answers(json!("token-1"))),
        );
        iii.register_function(
            "state::set",
            RegisterFunction::new_async(answers(Value::Null)),
        );
        iii.register_function(
            "router::provider::resolve",
            RegisterFunction::new_async(answers(resolved)),
        );
        iii.register_function(
            "router::ready",
            RegisterFunction::new_async(answers(Value::Null)),
        );
        iii.register_function(
            "router::models::get",
            RegisterFunction::new_async(|q: Value| async move {
                let id = q["id"].as_str().unwrap_or("").to_string();
                let seed = id.bytes().fold(7u64, |a, b| a * 31 % 1_000_003 + b as u64);
                if seed % 4 == 0 {
                    return Ok::<Value, Error>(json!({"model": null}));
                }
                let model = known(&mut Rng(seed), &id);
                Ok(json!({"model": model}))
            }),
        );
        for name in ["router::provider::register", "router::models::reconcile"] {
            let told = told.clone();
            iii.register_function(
                name,
                RegisterFunction::new_async(move |v: Value| {
                    let count = v["models"].as_array().map_or(0, |m| m.len());
                    told.lock()
                        .unwrap()
                        .push(json!({"function": name, "payload": v}));
                    async move {
                        Ok::<Value, Error>(
                            json!({"ok": true, "registration_token": "token-1", "count": count}),
                        )
                    }
                }),
            );
        }
        if let Some(token) = resolved_sign_in {
            // The accounts that the `tmux` worker holds, or else the vault.
            if token["account"].is_string() {
                // Each time another token, where the test wants it so.
                let given = std::sync::atomic::AtomicUsize::new(1);
                iii.register_function(
                    "tmux::accounts::credential",
                    RegisterFunction::new_async(move |_: Value| {
                        let mut token = token.clone();
                        let n = given.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if token["access_token"] == "new" {
                            token["access_token"] = json!(format!("new-{n}"));
                        }
                        async move { Ok::<Value, Error>(token) }
                    }),
                );
                iii.register_function(
                    "tmux::accounts::list",
                    RegisterFunction::new_async(answers(json!({"global": "main"}))),
                );
            } else {
                iii.register_function(
                    "auth::get_token",
                    RegisterFunction::new_async(answers(token)),
                );
            }
        }
        Side {
            who,
            iii,
            replies,
            asked,
            told,
            lines,
        }
    }
    fn set(&self, replies: &[Reply]) {
        *self.replies.lock().unwrap() = replies.iter().cloned().collect();
        self.asked.lock().unwrap().clear();
    }
    async fn call(&self, id: &str, payload: Value) -> Value {
        let request = CallRequest {
            function_id: id.into(),
            payload,
            action: None,
            timeout_ms: Some(20_000),
        };
        match self.iii.call(request).await {
            Ok(v) => json!({"ok": v}),
            Err(Error::Remote { code, message, .. }) => {
                let message = message.strip_prefix("handler error: ").unwrap_or(&message);
                let own = ["provider/bad_response: ", "provider/upstream: "]
                    .into_iter()
                    .find(|o| message.starts_with(o));
                json!({"code": code, "message": own.unwrap_or(message)})
            }
            Err(e) => json!({"code": "?", "message": e.to_string()}),
        }
    }
    async fn own(&self, name: &str, payload: Value) -> Value {
        self.call(&format!("provider::{}::{name}", self.who), payload)
            .await
    }
    async fn stream(&self, input: &Value) -> Value {
        self.stream_until(input, None).await
    }
    /// `leaves`: the reader goes away after this many frames.
    async fn stream_until(&self, input: &Value, leaves: Option<usize>) -> Value {
        use futures::StreamExt;
        let pipe = self.iii.pipe().await.expect("channel");
        let mut payload = input.clone();
        payload["writer_ref"] = serde_json::to_value(&pipe.output).expect("ref");
        let frames = Arc::new(Mutex::new(vec![]));
        let (f, reader) = (frames.clone(), pipe.input);
        let mut pump = tokio::spawn(async move {
            let mut items = reader.frames();
            while let Some(Ok(item)) = items.next().await {
                if let iii_sdk::protocol::ChannelItem::Text(m) = item {
                    f.lock()
                        .unwrap()
                        .push(serde_json::from_str::<Value>(&m).unwrap_or(json!(m)));
                }
                if leaves.is_some_and(|n| f.lock().unwrap().len() >= n) {
                    return;
                }
            }
        });
        let answer = self.own("stream", payload).await;
        let ended = answer.get("ok").is_none()
            || tokio::time::timeout(Duration::from_secs(3), &mut pump)
                .await
                .is_ok();
        pump.abort();
        let pings = frames
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f["type"] == "ping")
            .count();
        let mut frames: Vec<Value> = frames
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f["type"] != "ping")
            .cloned()
            .collect();
        for f in &mut frames {
            for part in ["partial", "message", "error"] {
                if let Some(m) = f.get_mut(part) {
                    assert!(
                        m["timestamp"]
                            .as_i64()
                            .is_some_and(|t| t > 1_700_000_000_000),
                        "{m}"
                    );
                    m.as_object_mut().unwrap().remove("timestamp");
                    // What a broken line is called is each one's own.
                    if let Some(e) = m["error_message"].as_str() {
                        m["error_message"] = json!(e.replace(" <unknown status code>", ""));
                    }
                    for own in [
                        "stream read failed: ",
                        &format!("{} fetch failed: ", self.who)[..],
                    ] {
                        if m["error_message"]
                            .as_str()
                            .is_some_and(|e| e.starts_with(own))
                        {
                            m["error_message"] = json!(own);
                        }
                    }
                }
            }
        }
        json!({"answer": answer, "ended": ended, "pings": pings, "frames": frames, "asked": *self.asked.lock().unwrap()})
    }
}

/// The Rust worker calls an answer broken whose line is lost after its last word. The one in iii has all of it, and says so.
fn whole_after_all(rust: &mut Value, ours: &Value) {
    let (Some(a), Some(b)) = (rust["frames"].as_array_mut(), ours["frames"].as_array()) else {
        return;
    };
    if a.len() == b.len()
        && a.len() > 1
        && a[a.len() - 2]["type"] == "stop"
        && a[a.len() - 1]["error"]["error_message"] == "stream read failed: "
        && b[b.len() - 1]["type"] == "done"
    {
        *a.last_mut().unwrap() = b[b.len() - 1].clone();
    }
}
/// What `provider-base` does for every provider, and the Rust worker in another way that means the same.
fn in_our_way(v: &mut Value) {
    match v {
        Value::Object(o) => {
            // No functions are an empty list there, and no list here.
            if o.get("tools").is_some_and(|t| t == &json!([])) {
                o.remove("tools");
            }
            // One way to say that an answer was cut off, for all that end with an event.
            if let Some(e) = o.get("error_message").and_then(|e| e.as_str()) {
                let e = if e.starts_with("gemini http ") {
                    &e[..e.len().min(15)]
                } else {
                    e
                };
                let same = e.replace("Command Code http", "command-code http").replace(
                    "its last event [phase=sse-decode reason=no_completion]",
                    "the completion event [phase=sse-decode reason=no_terminator]",
                );
                // It is called something here when Anthropic says nothing, and a prompt is too long whatever the error is called.
                let same = if [
                    "anthropic failed",
                    "claude-code failed",
                    "command-code failed",
                ]
                .contains(&&same[..])
                {
                    "".into()
                } else {
                    same
                };
                // A part that began and said nothing is no output there.
                let same = same.replace(
                    "any output [phase=sse-decode reason=empty]",
                    "the completion event [phase=sse-decode reason=no_terminator]",
                );
                // A character that was cut counts as what stands for it.
                let same = match same.split_once("event frame (") {
                    Some((before, _)) => before.into(),
                    None => same,
                };
                if same.contains("prompt is too long") {
                    o.insert("error_kind".into(), json!("context_overflow"));
                }
                o.insert("error_message".into(), json!(same));
            }
            // A call that is refused before anything was asked says here what else was wrong with it.
            if let Some([Value::Object(only)]) = o
                .get_mut("frames")
                .and_then(|f| f.as_array_mut())
                .map(|f| &mut f[..])
                && let Some(Value::Object(e)) = only.get_mut("error")
            {
                e.remove("warnings");
            }
            // That it did not run fast, as it should have, is told in other words, or only here.
            if let Some(Value::Array(w)) = o.get_mut("warnings") {
                w.retain(|w| {
                    !w.as_str().is_some_and(|w| {
                        w.starts_with("fast mode was downgraded")
                            || w.contains("was requested but Anthropic served")
                    })
                });
                // The Rust workers of Claude Code and Command Code keep it to itself that thinking was left out, and a model is called here as it was asked for.
                w.retain(|w| {
                    !w.as_str().is_some_and(|w| {
                        w.contains("dropped replayed thinking") && !w.starts_with("anthropic")
                    })
                });
                w.iter_mut().for_each(|w| {
                    *w = json!(w.as_str().unwrap_or("").replace("for claude-code/", "for ").replace("Anthropic Messages does not support assistant prefill", "assistant prefill is not supported (conversation must end with a user message)"))
                });
                w.sort_by_key(|w| w.to_string());
                if w.is_empty() {
                    o.remove("warnings");
                }
            }
            // Nothing was used yet.
            if o.get("usage")
                .and_then(|u| u.as_object())
                .is_some_and(|u| u.keys().all(|k| k == "cost_usd"))
            {
                o.remove("usage");
            }
            // The most that an answer may have is told when the worker joins, and with each call.
            if let Some(Value::Object(d)) = o.get_mut("defaults") {
                d.remove("max_tokens");
            }
            // The results stand in the order of their calls here, and as they came there.
            if o.get("role").is_some_and(|r| r == "user")
                && let Some(Value::Array(parts)) = o.get_mut("content")
            {
                let mark = parts
                    .iter_mut()
                    .filter(|p| p["type"] == "tool_result")
                    .filter_map(|p| p.as_object_mut()?.remove("cache_control"))
                    .last();
                parts.sort_by_key(|p| {
                    if p["type"] == "tool_result" {
                        p["tool_use_id"].to_string()
                    } else {
                        "z".into()
                    }
                });
                if let Some(p) = parts.iter_mut().rfind(|p| p["type"] == "tool_result")
                    && let Some(m) = mark
                {
                    p["cache_control"] = m;
                }
            }
            if let Some(m) = o.get("message").and_then(|m| m.as_str()) {
                let m = m.replace("status: 400 Bad Request", "status: 400");
                o.insert("message".into(), json!(m));
            }
            if let Some(Value::Array(steps)) = o.get_mut("input") {
                for run in steps.chunk_by_mut(|a, b| {
                    a["type"] == "function_result" && b["type"] == "function_result"
                }) {
                    run.sort_by_key(|s| s["call_id"].to_string());
                }
            }
            // Two messages of the user in a row are one.
            if let Some(Value::Array(turns)) = o.get_mut("messages") {
                let mut out: Vec<Value> = vec![];
                for t in turns.drain(..) {
                    match out.last_mut() {
                        Some(l)
                            if l["role"] == "user"
                                && t["role"] == "user"
                                && l["content"].is_array()
                                && t["content"].is_array() =>
                        {
                            let more = t["content"].as_array().unwrap().clone();
                            l["content"].as_array_mut().unwrap().extend(more);
                        }
                        _ => out.push(t),
                    }
                }
                *turns = out;
            }
            // The Rust worker of Command Code sends Anthropic's format without its version, and names no model of its choice.
            if let Some(Value::Array(h)) = o.get_mut("headers") {
                h.retain(|h| h != "anthropic-version: 2023-06-01");
            }
            if o.get("default_models") == Some(&json!([])) {
                o.remove("default_models");
            }
            // Ours says for which worker it asks.
            o.remove("for_worker");
            // A call that never started has no id.
            if o.get("id") == Some(&json!("")) {
                o.remove("id");
            }
            // An empty piece of a call is not told here.
            if let Some(Value::Array(f)) = o.get_mut("frames") {
                f.retain(|f| f["type"] != "functioncall_delta" || f["delta"] != "");
                // And so it is with each empty piece, for what comes from Google.
                if f.iter().any(|f| f["partial"]["provider"] == "gemini") {
                    f.retain(|f| f["delta"] != "");
                }
                // A usage without a number is not told by the Rust worker of Command Code. What counts is in the last frame.
                if f.iter().any(|f| f["partial"]["provider"] == "command-code") {
                    f.retain(|f| f["type"] != "usage");
                }
            }
            // A call stands in what there is so far from its start on here, and there from its end on.
            if let Some(Value::Array(c)) = o.get_mut("partial").and_then(|p| p.get_mut("content")) {
                c.retain(|b| b["type"] != "function_call");
            }
            // What has no body says all the same what it would be.
            if o.get("line")
                .and_then(|l| l.as_str())
                .is_some_and(|l| l.starts_with("GET"))
                && let Some(Value::Array(h)) = o.get_mut("headers")
            {
                h.retain(|h| h != "content-type: application/json");
            }
            // The prices come from the catalog here, and the ones in these calls are made up.
            o.remove("cost_usd");
            // How the look at the list went is told here.
            o.remove("discovery");
            o.values_mut().for_each(in_our_way);
        }
        Value::Array(l) => l.iter_mut().for_each(in_our_way),
        _ => {}
    }
}
/// Both find something wrong with a call before they ask Anthropic. With two things wrong, which one is told first is each one's own.
fn both_refuse(a: &Value, b: &Value) -> bool {
    let refuses = |v: &Value| {
        let told = v["frames"].as_array().map_or(0, |f| f.len());
        v["asked"] == json!([])
            && (v["answer"].get("code").is_some() || told == 1 && v["frames"][0]["type"] == "error")
    };
    refuses(a) && refuses(b)
}
/// Where two values first differ.
fn differ(at: String, a: &Value, b: &Value) -> Option<String> {
    let (mut a, mut b) = (a.clone(), b.clone());
    in_our_way(&mut a);
    in_our_way(&mut b);
    first_difference(at, &a, &b)
}
fn first_difference(at: String, a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut names: Vec<_> = x.keys().chain(y.keys()).collect();
            names.sort();
            names.dedup();
            names
                .into_iter()
                .filter(|n| *n != "_caller_worker_id")
                .find_map(|n| match (x.get(n), y.get(n)) {
                    // Why it is refused says more than that it is.
                    (Some(a), None) if n == "code" => Some(format!(
                        "{at}\n  rust: {a} {}\n  iii:  {}",
                        x["message"],
                        Value::Object(y.clone())
                    )),
                    (None, Some(b)) if n == "code" => Some(format!(
                        "{at}\n  rust: {}\n  iii:  {b} {}",
                        Value::Object(x.clone()),
                        y["message"]
                    )),
                    (Some(a), Some(b)) => first_difference(format!("{at}.{n}"), a, b),
                    (a, b) => Some(format!(
                        "{at}.{n}\n  rust: {}\n  iii:  {}",
                        a.unwrap_or(&json!("(none)")),
                        b.unwrap_or(&json!("(none)"))
                    )),
                })
        }
        (Value::Array(x), Value::Array(y)) => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (a, b))| first_difference(format!("{at}[{i}]"), a, b))
            .or_else(|| {
                (x.len() != y.len()).then(|| {
                    format!(
                        "{at}: {} against {}\n  rust: {}\n  iii:  {}",
                        x.len(),
                        y.len(),
                        x.get(y.len()).unwrap_or(&Value::Null),
                        y.get(x.len()).unwrap_or(&Value::Null)
                    )
                })
            }),
        // A price is the same to what a float holds.
        (Value::Number(x), Value::Number(y))
            if x.as_f64()
                .zip(y.as_f64())
                .is_some_and(|(a, b)| (a - b).abs() <= a.abs() * 1e-12) =>
        {
            None
        }
        // What is wrong with a call is told in each one's own words.
        (Value::String(x), Value::String(y))
            if at.ends_with(".message")
                && at.contains("answer")
                && x.split(": ").next() == y.split(": ").next()
                && x.starts_with("bad ") =>
        {
            None
        }
        // The Rust worker has no code of its own for a count that failed.
        (Value::String(x), Value::String(y))
            if at.ends_with(".code") && x == "invocation_failed" && y == "provider/not_counted" =>
        {
            None
        }
        _ => (a != b).then(|| format!("{at}\n  rust: {a}\n  iii:  {b}")),
    }
}

fn a_list(r: &mut Rng) -> Value {
    let rows = r.many(6, |r| {
        let mut m = json!({});
        r.maybe(&mut m, 1, "id", |r| json!(r.of(MODELS)));
        if r.one_in(12) {
            m["id"] = r.of(&[json!(""), json!(4), Value::Null]).clone()
        }
        r.maybe(&mut m, 2, "display_name", word);
        r.maybe(&mut m, 2, "max_input_tokens", |r| json!(r.n(1_000_000)));
        r.maybe(&mut m, 2, "max_tokens", |r| json!(r.n(100_000)));
        r.maybe(&mut m, 4, "owned_by", |r| {
            json!(r.of(&["anthropic", "Anthropic-x", "openai", ""]))
        });
        if !r.one_in(4) {
            let yes = |r: &mut Rng| json!({"supported": !r.one_in(3)});
            let mut c = json!({});
            for name in ["image_input", "structured_outputs"] {
                r.maybe(&mut c, 2, name, yes);
            }
            r.maybe(&mut c, 2, "thinking", |r| {
                let mut t = yes(r);
                r.maybe(&mut t, 2, "types", |r| {
                    let mut y = json!({});
                    for name in ["adaptive", "disabled", "between_tools"] {
                        r.maybe(&mut y, 2, name, yes);
                    }
                    y
                });
                t
            });
            r.maybe(&mut c, 2, "effort", |r| {
                let mut e = if r.one_in(3) { json!({}) } else { yes(r) };
                for name in ["max", "low", "ultra", "high", "xhigh", "medium"] {
                    r.maybe(&mut e, 2, name, yes);
                }
                e
            });
            m["capabilities"] = c;
        }
        m
    });
    json!({"data": rows, "has_more": false})
}

/// Who sets the environment, which is that of the whole process, is alone.
static TURN: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

fn key(credential: Value) -> Value {
    json!({"configured": true, "source": "config", "credential_source": "config", "credential": credential})
}
#[tokio::test(flavor = "multi_thread")]
async fn same_anthropic() {
    let mut signed_in = key(json!({"type": "oauth", "access_token": "at-1"}));
    signed_in["max_tokens"] = json!(4321);
    let worlds = [
        (
            key(json!({"type": "api_key", "key": "sk-1"})),
            "/v1/messages",
        ),
        (signed_in, "/gateway/v1/messages"),
    ];
    both_ask_and_say_the_same("anthropic", &worlds).await
}
#[tokio::test(flavor = "multi_thread")]
async fn same_claude_code() {
    let late = 4_000_000_000_000u64;
    let worlds = [
        (
            json!({"configured": true, "source": "config", "sign_in": {"account": "main", "access_token": "at-1", "expires_at_ms": late}}),
            "/v1/messages",
        ),
        // What the router has for it is no key.
        (
            json!({"configured": true, "source": "config", "max_tokens": 4321, "sign_in": {"type": "oauth", "access_token": "at-2", "expires_at": late / 1000}}),
            "/gateway/v1/messages",
        ),
    ];
    both_ask_and_say_the_same("claude-code", &worlds).await
}
/// The same call for a provider with names and options of its own.
fn as_asked_of(who: &str, r: &mut Rng, mut call: Value, accounts: bool) -> Value {
    if who == "claude-code" {
        if !r.one_in(4) {
            call["model"] = json!(format!("claude-code/{}", call["model"].as_str().unwrap()));
        }
        if accounts && r.one_in(3) {
            if !call["provider_options"].is_object() {
                call["provider_options"] = json!({});
            }
            call["provider_options"]["account"] = json!(r.of(&["main", "global", " "]));
        }
    }
    if who == "gemini" {
        for name in ["system_sections", "cache_intent"] {
            call.as_object_mut().unwrap().remove(name);
        }
        call["model"] = json!(r.of(GOOGLES));
        // The Rust worker warns of a picture in a result that another one replaced, and sends neither.
        let all = call["messages"].as_array_mut().unwrap();
        let mut seen = std::collections::HashSet::new();
        for i in (0..all.len()).rev() {
            if let Some(id) = all[i]["function_call_id"].as_str()
                && !seen.insert(id.to_string())
            {
                all.remove(i);
            }
        }
        for m in call["messages"].as_array_mut().unwrap() {
            if m["provider"] == "anthropic" {
                m["provider"] = json!("gemini");
            }
            for b in m["content"].as_array_mut().unwrap() {
                if b["type"] == "image" && r.one_in(4) {
                    b["mime"] =
                        json!(r.of(&["image/heic", "image/webp", "image/x-icon", "image/bmp"]));
                }
            }
        }
    }
    if who == "command-code" {
        // It takes none of these two, and here they get a word of their own.
        call.as_object_mut().unwrap().remove("provider_options");
        call.as_object_mut().unwrap().remove("system_sections");
        let id = if r.one_in(3) {
            call["model"].as_str().unwrap().replace("anthropic/", "")
        } else {
            r.of(&["gpt-6", "moonshotai/kimi-k3", "glm-5", "x/gpt-claude-x"])
                .to_string()
        };
        call["model"] = json!(format!("command-code/{id}"));
    }
    call
}
const GOOGLES: &[&str] = &[
    "gemini-3.8-flash",
    "gemini-3.6-flash",
    "gemini-4-hydrogen",
    "gemini-4-carbonate",
    "gemini-3.1-pro-preview-customtools",
    "gemini-3.5-flash-lite",
    "gemini-flash-latest",
    "gemini-3.8-flash-tts",
    "gemini-2.5-pro",
    "gemini-9",
    "gemma-4",
];
#[tokio::test(flavor = "multi_thread")]
async fn same_gemini() {
    let mut less = key(json!({"type": "api_key", "key": " sk-2 \n"}));
    less["max_tokens"] = json!(900_000);
    let worlds = [
        (
            key(json!({"type": "api_key", "key": "sk-1"})),
            "/v1beta/interactions",
        ),
        (less, "/gateway/interactions"),
    ];
    both_ask_and_say_the_same("gemini", &worlds).await
}
#[tokio::test(flavor = "multi_thread")]
async fn same_command_code() {
    let worlds = [
        (
            key(json!({"type": "api_key", "key": "sk-1"})),
            "/provider/v1",
        ),
        (
            key(json!({"type": "api_key", "key": " sk-2 "})),
            "/gateway/messages/",
        ),
    ];
    both_ask_and_say_the_same("command-code", &worlds).await
}

async fn both_ask_and_say_the_same(who: &'static str, worlds: &[(Value, &str)]) {
    let _turn = TURN.read().await;
    let n: usize = std::env::var("SAME")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(400);
    let seed: u64 = std::env::var("SEED")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let mut wrong: Vec<String> = vec![];
    let mut done = [0usize; 4];
    for (w, (resolved, path)) in worlds.iter().enumerate() {
        let (Some(e1), Some(e2)) = (spawn_bare_engine().await, spawn_bare_engine().await) else {
            return;
        };
        let (rust, ours) = (
            Side::new(who, &e1.url, resolved, path).await,
            Side::new(who, &e2.url, resolved, path).await,
        );
        // What they list when they start.
        let none = sent(
            &mut Rng(3),
            "200 OK",
            "",
            if who == "command-code" {
                br#"{"data":[{"id":"gpt-6","context_length":4000}]}"#
            } else if who == "gemini" {
                b"{\"models\":[]}"
            } else {
                b"{\"data\":[]}"
            },
            false,
        );
        rust.set(&[none.clone()]);
        ours.set(&[none]);
        start_rust(who, &e1.url).await;
        start_ours(who, &e2.url);
        for s in [&rust, &ours] {
            let soon = std::time::Instant::now() + Duration::from_secs(10);
            while s.told.lock().unwrap().len() < 2 && std::time::Instant::now() < soon {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        let registered = (
            rust.told.lock().unwrap().clone(),
            ours.told.lock().unwrap().clone(),
        );
        wrong.extend(differ(
            "registration".into(),
            &json!(registered.0),
            &json!(registered.1),
        ));
        let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) + w as u64 + 1);
        for i in 0..n {
            let input = a_call(&mut r, i);
            let input = as_asked_of(who, &mut r, input, w == 0);
            let chat =
                who == "command-code" && !input["model"].as_str().unwrap().contains("/claude-");
            let replies = [an_answer(&mut r, who, chat), an_answer(&mut r, who, chat)];
            rust.set(&replies);
            ours.set(&replies);
            let (mut a, b) = tokio::join!(rust.stream(&input), ours.stream(&input));
            whole_after_all(&mut a, &b);
            done[0] += 1;
            done[3] += a["frames"].as_array().map_or(0, |f| f.len());
            // Nothing is left of such a conversation, and Anthropic is not asked for its refusal here.
            let nothing =
                (a["asked"][0]["body"]["messages"] == json!([])) && b["asked"] == json!([]);
            if !nothing
                && !both_refuse(&a, &b)
                && let Some(d) = differ(String::new(), &a, &b)
            {
                wrong.push(format!(
                    "world {w}, call {i}: {}\n  both: {}\n  call: {}",
                    d.chars().take(900).collect::<String>(),
                    if std::env::var("LONG").is_ok() {
                        format!("{a}\n        {b}")
                    } else {
                        String::new()
                    },
                    input
                        .to_string()
                        .chars()
                        .take(if std::env::var("LONG").is_ok() {
                            1_000_000
                        } else {
                            600
                        })
                        .collect::<String>()
                ));
            }
            if i % 4 == 0 && !["command-code", "gemini"].contains(&who) {
                let mut count = json!({});
                for name in [
                    "model",
                    "messages",
                    "system_prompt",
                    "tools",
                    "response_format",
                    "thinking_level",
                ] {
                    if let Some(v) = input.get(name) {
                        count[name] = v.clone()
                    }
                }
                let body = match r.n(8) {
                    0 => "{}".to_string(),
                    1 => "no".to_string(),
                    _ => json!({"input_tokens": r.n(9000)}).to_string(),
                };
                let status = if r.one_in(6) {
                    "400 Bad Request"
                } else {
                    "200 OK"
                };
                let reply = [sent(&mut r, status, "", body.as_bytes(), false)];
                rust.set(&reply);
                ours.set(&reply);
                let (a, b) = tokio::join!(
                    rust.own("count_tokens", count.clone()),
                    ours.own("count_tokens", count.clone())
                );
                let (a, b) = (
                    json!({"answer": a, "asked": *rust.asked.lock().unwrap()}),
                    json!({"answer": b, "asked": *ours.asked.lock().unwrap()}),
                );
                done[1] += 1;
                let nothing =
                    a["asked"][0]["body"]["messages"] == json!([]) && b["asked"] == json!([]);
                if !nothing
                    && !both_refuse(&a, &b)
                    && let Some(d) = differ(String::new(), &a, &b)
                {
                    wrong.push(format!(
                        "world {w}, count {i}: {}\n  call: {}",
                        d.chars().take(900).collect::<String>(),
                        count.to_string().chars().take(400).collect::<String>()
                    ));
                }
            }
            if i % 4 == 1 {
                let mut list = a_list(&mut r);
                if who == "command-code" {
                    list["data"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .for_each(|m| {
                            m["name"] = m["display_name"].take();
                            m["context_length"] = m["max_input_tokens"].take();
                        });
                    // Without one usable model the last list stays, which is told in another way here.
                    list["data"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id": "gpt-6", "context_length": 4000}));
                }
                if who == "gemini" {
                    let rows = r.many(6, |r| {
                        let mut m = json!({"name": format!("models/{}", r.of(GOOGLES))});
                        r.maybe(&mut m, 2, "displayName", word);
                        r.maybe(&mut m, 2, "inputTokenLimit", |r| json!(r.n(1_000_000)));
                        r.maybe(&mut m, 2, "outputTokenLimit", |r| json!(r.n(100_000)));
                        r.maybe(&mut m, 2, "thinking", |r| json!(r.one_in(2)));
                        m
                    });
                    list = json!({"models": rows});
                }
                // What a refusal means for the catalog is told in another way here: the tests of `provider-base` have it.
                let reply = [sent(
                    &mut r,
                    "200 OK",
                    "",
                    list.to_string().as_bytes(),
                    false,
                )];
                for s in [&rust, &ours] {
                    s.set(&reply);
                    s.told.lock().unwrap().clear();
                }
                let (a, b) = tokio::join!(
                    rust.own("refresh_models", json!({})),
                    ours.own("refresh_models", json!({}))
                );
                let all = |s: &Side, a: Value| json!({"answer": a, "asked": *s.asked.lock().unwrap(), "told": *s.told.lock().unwrap()});
                done[2] += 1;
                if let Some(d) = differ(String::new(), &all(&rust, a), &all(&ours, b)) {
                    wrong.push(format!(
                        "world {w}, list {i}: {}\n  list: {}",
                        d.chars().take(900).collect::<String>(),
                        list.to_string().chars().take(600).collect::<String>()
                    ));
                }
            }
            if wrong.len() > 6 {
                break;
            }
        }
    }
    println!(
        "{} calls with {} frames, {} counts and {} lists compared",
        done[0], done[3], done[1], done[2]
    );
    assert!(
        wrong.is_empty(),
        "{} differ\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}

/// Both workers on engines of their own, with what this says of the environment.
async fn two(
    who: &'static str,
    resolved: Value,
    env: &[(&str, &str)],
) -> Option<(Engine, Engine, Side, Side)> {
    // SAFETY: each of these tests is alone in its process when `cargo test` runs them with one thread, as `SAME` says.
    for (n, v) in env {
        unsafe { std::env::set_var(n, v) }
    }
    let (e1, e2) = (spawn_bare_engine().await?, spawn_bare_engine().await?);
    let (rust, ours) = (
        Side::new(who, &e1.url, &resolved, "/v1/messages").await,
        Side::new(who, &e2.url, &resolved, "/v1/messages").await,
    );
    let none = sent(&mut Rng(3), "200 OK", "", b"{\"data\":[]}", false);
    rust.set(&[none.clone()]);
    ours.set(&[none]);
    start_rust(who, &e1.url).await;
    start_ours(who, &e2.url);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for s in [&rust, &ours] {
        *s.lines.lock().unwrap() = (0, 0)
    }
    Some((e1, e2, rust, ours))
}
fn a_question() -> Value {
    json!({"model": "claude-opus-5", "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}], "resolution_key": "run-1", "session_id": "S/1 a"})
}
fn part(events: &[Value], then_waits: u64, whole: bool) -> Reply {
    let body: String = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    let mut all = format!(
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n",
        body.len()
    );
    if whole {
        all += "0\r\n\r\n"
    }
    Reply {
        pieces: vec![all.into_bytes()],
        close: false,
        then_waits: Duration::from_millis(then_waits),
    }
}
fn beginning() -> Vec<Value> {
    vec![
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 3}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hel"}}),
    ]
}
fn ending() -> Vec<Value> {
    vec![
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ]
}
fn whole() -> Reply {
    part(&[beginning(), ending()].concat(), 0, true)
}

/// What takes time, all on two engines: who stops it, who leaves, and who says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn both_stop_and_wait_the_same() {
    let _turn = TURN.write().await;
    let dir = std::env::temp_dir().join(format!("capture-{}", std::process::id()));
    let dirs = [dir.join("rust"), dir.join("iii")];
    // Each worker gets its own folder: the Rust one reads the environment when it is asked, and the other one when it starts.
    unsafe { std::env::set_var("III_PROVIDER_CAPTURE_TEST", &dirs[1]) };
    let Some((_e1, _e2, rust, ours)) = two(
        "anthropic",
        key(json!({"type": "api_key", "key": "sk-1"})),
        &[
            ("PROVIDER_READ_TIMEOUT_SECS", "5"),
            ("PROVIDER_ANTHROPIC_CAPTURE_DIR", dirs[0].to_str().unwrap()),
        ],
    )
    .await
    else {
        return;
    };
    let mut wrong = vec![];
    let mut same = |what: &str, a: &Value, b: &Value| wrong.extend(differ(what.into(), a, b));

    // Stopped in the middle: no last frame, and Anthropic stops writing at once.
    let stop = async |s: &Side| {
        s.set(&[part(&beginning(), 8000, false)]);
        let q = a_question();
        let (out, aborted) = tokio::join!(s.stream(&q), async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let one = s.own("abort", json!({"request_id": "run-1"})).await;
            (one, s.own("abort", json!({"request_id": "run-1"})).await)
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        json!({"out": out, "aborted": aborted.0, "again": aborted.1, "other": s.own("abort", json!({"request_id": "nobody"})).await, "closed": s.lines.lock().unwrap().1})
    };
    let (a, b) = tokio::join!(stop(&rust), stop(&ours));
    assert_eq!(b["closed"], 1, "{b}");
    assert_eq!(b["aborted"]["ok"]["aborted"], true, "{b}");
    same("stopped", &a, &b);

    // Whoever reads it goes away: nobody pays for the rest.
    let leave = async |s: &Side| {
        s.set(&[part(&beginning(), 8000, false)]);
        let began = std::time::Instant::now();
        let out = s.stream_until(&a_question(), Some(2)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        json!({"answer": out["answer"], "soon": began.elapsed() < Duration::from_secs(5), "closed": s.lines.lock().unwrap().1})
    };
    let (a, b) = tokio::join!(leave(&rust), leave(&ours));
    assert_eq!(b["closed"], 2, "{b}");
    same("left", &a, &b);

    // Silence: a ping each two seconds, and after five the line is dead.
    let silent = async |s: &Side| {
        s.set(&[part(&beginning(), 9000, false)]);
        s.stream(&a_question()).await
    };
    let (a, b) = tokio::join!(silent(&rust), silent(&ours));
    assert_eq!(b["pings"], 2, "{b}");
    same("silent", &a, &b);

    // Before the answer starts, too.
    let waits = async |s: &Side| {
        s.set(&[Reply {
            pieces: vec![],
            close: true,
            then_waits: Duration::from_millis(3000),
        }]);
        s.stream(&a_question()).await
    };
    let (a, b) = tokio::join!(waits(&rust), waits(&ours));
    same("waits", &a, &b);

    // One line serves one call after the other.
    for s in [&rust, &ours] {
        *s.lines.lock().unwrap() = (0, 0)
    }
    for _ in 0..5 {
        for s in [&rust, &ours] {
            s.set(&[whole()])
        }
        let q = a_question();
        let (a, b) = tokio::join!(rust.stream(&q), ours.stream(&q));
        assert_eq!(
            b["frames"].as_array().unwrap().last().unwrap()["type"],
            "done",
            "{b}"
        );
        same("again", &a, &b);
    }
    assert_eq!(ours.lines.lock().unwrap().0, 1);

    // What was asked is kept in the same words, for its user only.
    let kept = dirs.each_ref().map(|d| {
        use std::os::unix::fs::PermissionsExt;
        let one = std::fs::read_dir(d).unwrap().map(|f| f.unwrap()).map(|f| {
            let text = std::fs::read_to_string(f.path()).unwrap();
            let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            json!({"name": f.file_name().to_str(), "mode": f.metadata().unwrap().permissions().mode(), "lines": lines})
        });
        json!({"files": one.collect::<Vec<_>>(), "mode": std::fs::metadata(d).unwrap().permissions().mode()})
    });
    assert!(!kept[1].to_string().contains("sk-1"));
    same("kept", &kept[0], &kept[1]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A token that Anthropic refuses is asked for again once, and the refusal stands when that one is refused too.
#[tokio::test(flavor = "multi_thread")]
async fn claude_code_asks_for_another_token() {
    let _turn = TURN.read().await;
    let signed_in = json!({"configured": true, "source": "config", "sign_in": {"account": "main", "access_token": "new", "expires_at_ms": 4_000_000_000_000u64}});
    let Some((_e1, _e2, rust, ours)) = two("claude-code", signed_in, &[]).await else {
        return;
    };
    let refusal = || {
        sent(
            &mut Rng(3),
            "401 Unauthorized",
            "",
            br#"{"error":{"type":"authentication_error","message":"no"}}"#,
            false,
        )
    };
    for (replies, last) in [
        (vec![refusal(), whole()], "done"),
        (vec![refusal(), refusal()], "error"),
        (vec![whole()], "done"),
    ] {
        for s in [&rust, &ours] {
            s.set(&replies)
        }
        let mut q = a_question();
        q["model"] = json!("claude-code/claude-opus-5");
        let (mut a, mut b) = tokio::join!(rust.stream(&q), ours.stream(&q));
        for v in [&mut a, &mut b] {
            let keys: Vec<String> = v["asked"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    a["headers"]
                        .to_string()
                        .split("Bearer ")
                        .nth(1)
                        .unwrap()
                        .split('"')
                        .next()
                        .unwrap()
                        .into()
                })
                .collect();
            assert_eq!(keys.len(), replies.len(), "{keys:?}");
            assert_eq!(
                v["frames"].as_array().unwrap().last().unwrap()["type"],
                last
            );
            assert!(keys.windows(2).all(|k| k[0] != k[1]), "{keys:?}");
            v["asked"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .for_each(|a| a["headers"] = json!(0));
        }
        assert_eq!(differ(String::new(), &a, &b), None);
    }
}
