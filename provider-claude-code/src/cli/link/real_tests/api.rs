//! The loopback Messages API. Only the main request has Bash among its tools.

use bytes::Bytes;
use futures::stream::{self, StreamExt};
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::convert::Infallible;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use uuid::Uuid;

pub(super) const KEY: &str = "local-stream-test-key";
pub(super) const COMMAND: &str = "touch loaf";
pub(super) const STEER: &str = "Add some rye";

type Body = UnsyncBoxBody<Bytes, Infallible>;

pub(super) struct Api {
    pub url: String,
    // Dropping the set stops the listener and its connections.
    _tasks: JoinSet<()>,
}

impl Api {
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mut tasks = JoinSet::new();
        tasks.spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                connections.spawn(async move {
                    // An interrupt closes the connection during the answer.
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(socket), service_fn(reply))
                        .await;
                });
            }
        });
        Self { url, _tasks: tasks }
    }
}

async fn reply(request: Request<Incoming>) -> Result<Response<Body>, hyper::Error> {
    let path = request.uri().path();
    if path != "/v1/messages" {
        let value = match path {
            "/v1/messages/count_tokens" => json!({"input_tokens": 10}),
            _ => json!({"data": []}),
        };
        return Ok(Response::builder()
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(value.to_string())).boxed_unsync())
            .unwrap());
    }
    assert_eq!(request.headers()["x-api-key"], KEY);
    let bytes = request.into_body().collect().await?.to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let (answer, hold) = answer(&body);
    let data = Frame::data(Bytes::from(answer));
    let first = stream::iter([Ok::<_, Infallible>(data)]);
    // Send a real text delta, then leave the stream open for Stop.
    let rest = stream::pending().take(usize::from(hold));
    Ok(Response::builder()
        .header("content-type", "text/event-stream")
        .body(StreamBody::new(first.chain(rest)).boxed_unsync())
        .unwrap())
}

fn answer(body: &Value) -> (String, bool) {
    let main = body["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "Bash"));
    // A system message of Claude Code's own may stand behind the person's.
    let mut messages = body["messages"].as_array().unwrap().iter();
    let last = messages.rfind(|m| m["role"] == "user").unwrap();
    let content = &last["content"];
    let blocks = content.as_array().into_iter().flatten();
    let result = blocks.clone().any(|b| b["type"] == "tool_result");
    let texts = blocks.filter_map(|b| b["text"].as_str());
    let text = content
        .as_str()
        .into_iter()
        .chain(texts)
        .collect::<Vec<_>>()
        .join("\n");
    let tool = main && !result && text.contains("Bake a loaf");
    let hold = main && text.contains("Count slowly") && !text.contains("Hello");
    let unknown = format!("Unknown request: {text}");
    let words = if !main {
        "ok"
    } else if result && text.contains(STEER) {
        "Rye added"
    } else if result {
        "Tool finished"
    } else if hold {
        "One"
    } else if text.contains("Hello") {
        "Hello back"
    } else {
        &unknown
    };

    let id = Uuid::new_v4().simple();
    let mut events = String::new();
    let mut send = |event: Value| {
        let kind = event["type"].as_str().unwrap();
        events.push_str(&format!("event: {kind}\ndata: {event}\n\n"));
    };
    send(json!({"type": "message_start", "message": {
        "id": format!("msg_{id}"), "type": "message", "role": "assistant",
        "model": body["model"], "content": [], "stop_reason": null, "stop_sequence": null,
        "usage": {"input_tokens": 100, "output_tokens": 1}
    }}));
    let (block, delta, stop) = if tool {
        let input = json!({"command": COMMAND, "description": "Make a loaf"});
        (
            json!({"type": "tool_use", "id": format!("toolu_{id}"), "name": "Bash", "input": {}}),
            json!({"type": "input_json_delta", "partial_json": input.to_string()}),
            "tool_use",
        )
    } else {
        (
            json!({"type": "text", "text": ""}),
            json!({"type": "text_delta", "text": words}),
            "end_turn",
        )
    };
    send(json!({"type": "content_block_start", "index": 0, "content_block": block}));
    send(json!({"type": "content_block_delta", "index": 0, "delta": delta}));
    if !hold {
        send(json!({"type": "content_block_stop", "index": 0}));
        send(
            json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
            "usage": {"output_tokens": 5}}),
        );
        send(json!({"type": "message_stop"}));
    }
    (events, hold)
}
