//! wiremock as an MCP server over streamable HTTP.
//!
//! What rmcp 3.11.0's reqwest client does on the wire, read in its source and
//! checked by tests/http_server.rs:
//! - every POST carries `Accept: text/event-stream, application/json`, and a
//!   200 with `Content-Type: application/json` is a complete answer, so this
//!   mock answers JSON, and SSE only for `on_call_notifying`;
//! - a notification POST must come back 202, so `notifications/*` get 202 with
//!   an empty body;
//! - the GET stream is opened only when the `initialize` answer carried
//!   `Mcp-Session-Id`, a 405 to it is skipped, and the same session gets a
//!   DELETE on close where a 405 is accepted: this mock sends
//!   `Mcp-Session-Id: mock-session` and answers GET and DELETE with 405, the
//!   session path a real server takes;
//! - a 401 is `AuthRequired` only with a `WWW-Authenticate` header; without one
//!   it is `UnexpectedServerResponse("HTTP 401 Unauthorized: <body>")`;
//! - `Peer::list_tools` serves a cached answer when the server sent `ttlMs`, so
//!   this mock never sends it.
//!
//! After an `initialize` answer with `protocolVersion: "2025-11-25"`, later
//! requests carry `MCP-Protocol-Version: 2025-11-25`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Default)]
struct Settings {
    tools: Option<Value>,
    instructions: Option<String>,
    /// Per tool name: the `result` or `error` member of the JSON-RPC answer.
    calls: HashMap<String, Value>,
    /// Per resource uri: the `result` of a `resources/read`.
    reads: HashMap<String, Value>,
    /// Per tool name: the notification sent before the answer, on an SSE stream.
    notify: HashMap<String, String>,
    statuses: HashMap<String, (u16, Vec<(String, String)>)>,
    delays: HashMap<String, Duration>,
    /// What `POST /oauth/token` issues; set once the endpoint is mounted.
    token: Option<String>,
    /// The only `Authorization: Bearer` value the server takes.
    bearer: Option<String>,
    /// Speaks MCP 2026-07-28 only, without sessions (`McpMock::stateless`).
    stateless: bool,
    /// The tools a person has to approve, as Google's Workspace servers ask.
    approvals: HashSet<String>,
    /// Per tool name: `result` members that answer its next calls first.
    next: HashMap<String, VecDeque<Value>>,
}

const META: &str = "io.modelcontextprotocol/";

/// The choices of Google's documented approval form.
pub fn approval_form() -> Value {
    json!({"approval_choice": {"method": "elicitation/create", "params": {
        "mode": "form",
        "message": "**Architecture Review**  \nYou, dana@example.com",
        "requestedSchema": {
            "type": "object",
            "required": ["approval_choice"],
            "properties": {"approval_choice": {
                "type": "string",
                "title": "Allow iii-mcp-client to use this tool?",
                "enum": ["ALLOW_ONCE", "ALLOW_TOOL_ALWAYS", "DENY_ONCE"],
                "enumNames": ["Allow once", "Always allow this tool", "Don't allow"]
            }}
        }
    }}})
}

pub fn input_required(requests: Value, state: &str) -> Value {
    json!({"resultType": "input_required", "inputRequests": requests, "requestState": state})
}

impl Settings {
    /// A stateless server's own answer; `None` leaves the call to `calls`.
    fn modern(&self, method: &str, params: &Value) -> Option<Value> {
        let meta = |key: &str| &params["_meta"][format!("{META}{key}")];
        match method {
            "server/discover" => {
                let info = json!({"name": "mock", "version": "1.0.0"});
                return Some(json!({"result": {
                    "resultType": "complete",
                    "supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {}},
                    "ttlMs": 0,
                    "cacheScope": "public",
                    "_meta": {(format!("{META}serverInfo")): info}
                }}));
            }
            "initialize" => return Some(rpc_error(-32601, "method not found")),
            _ if meta("protocolVersion") != "2026-07-28" => {
                return Some(rpc_error(-32602, "no protocol version in _meta"));
            }
            _ => {}
        }
        let tool = params["name"].as_str().unwrap_or("");
        if method != "tools/call" || !self.approvals.contains(tool) {
            return None;
        }
        if !meta("clientCapabilities")["elicitation"].is_object() {
            return Some(rpc_error(-32021, "This action requires user confirmation"));
        }
        let bound = json!({"elicitationId": "e-1", "requestBinding": params["arguments"]});
        let bound = bound.to_string();
        let answer = &params["inputResponses"]["approval_choice"];
        if params["requestState"] != bound || answer.is_null() {
            return Some(json!({"result": input_required(approval_form(), &bound)}));
        }
        let choice = answer["content"]["approval_choice"].as_str().unwrap_or("");
        if answer["action"] == "accept" && choice.starts_with("ALLOW") {
            return None;
        }
        let text = "Action canceled. The user declined the confirmation request.";
        Some(json!({"result": {
            "resultType": "complete", "isError": true, "content": [{"type": "text", "text": text}]
        }}))
    }
}

struct Responder(Arc<Mutex<Settings>>);

fn rpc_error(code: i32, message: &str) -> Value {
    json!({"error": {"code": code, "message": message}})
}

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let method = body["method"].as_str().unwrap_or("");
        let mut s = self.0.lock().unwrap();
        let authorization = request.headers.get("authorization");
        let refused = s.bearer.as_ref().is_some_and(|token| {
            authorization.and_then(|v| v.to_str().ok()) != Some(format!("Bearer {token}").as_str())
        });
        let answer = if refused {
            ResponseTemplate::new(401)
        } else if let Some((status, headers)) = s.statuses.get(method) {
            headers
                .iter()
                .fold(ResponseTemplate::new(*status), |t, (k, v)| {
                    t.insert_header(k.as_str(), v.as_str())
                })
        } else if let Some(id) = body.get("id") {
            let tool = body["params"]["name"].as_str().unwrap_or("");
            let queued = match method {
                "tools/call" => s.next.get_mut(tool).and_then(VecDeque::pop_front),
                _ => None,
            };
            let own = match queued {
                Some(result) => Some(json!({ "result": result })),
                None if s.stateless => s.modern(method, &body["params"]),
                None => None,
            };
            let mut reply = match method {
                _ if own.is_some() => own.unwrap_or_default(),
                "initialize" => {
                    let mut result = json!({
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "mock", "version": "1.0.0"}
                    });
                    if let Some(text) = &s.instructions {
                        result["instructions"] = json!(text);
                    }
                    json!({ "result": result })
                }
                "tools/list" => json!({"result": {"tools": s.tools.clone().unwrap_or(json!([]))}}),
                "tools/call" => s
                    .calls
                    .get(tool)
                    .cloned()
                    .unwrap_or_else(|| rpc_error(-32602, "unknown tool")),
                "resources/read" => body["params"]["uri"]
                    .as_str()
                    .and_then(|uri| s.reads.get(uri))
                    .map(|result| json!({ "result": result }))
                    .unwrap_or_else(|| rpc_error(-32002, "resource not found")),
                _ => rpc_error(-32601, "method not found"),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = id.clone();
            let notification = s.notify.get(tool).filter(|_| method == "tools/call");
            let answer = match notification {
                Some(n) => {
                    let first = json!({"jsonrpc": "2.0", "method": n});
                    let events = format!("data: {first}\n\ndata: {reply}\n\n");
                    ResponseTemplate::new(200).set_body_raw(events, "text/event-stream")
                }
                None => ResponseTemplate::new(200).set_body_json(reply),
            };
            if method == "initialize" {
                answer.insert_header("Mcp-Session-Id", "mock-session")
            } else {
                answer
            }
        } else {
            ResponseTemplate::new(202)
        };
        match s.delays.get(method) {
            Some(by) => answer.set_delay(*by),
            None => answer,
        }
    }
}

pub struct McpMock {
    server: MockServer,
    settings: Arc<Mutex<Settings>>,
}

impl McpMock {
    /// Its own server, not one from wiremock's pool: dropping the mock closes
    /// the port. Every path answers, so a URL without `/mcp` works too.
    pub async fn start() -> McpMock {
        let server = MockServer::builder().start().await;
        let settings = Arc::new(Mutex::new(Settings::default()));
        Mock::given(method("POST"))
            .respond_with(Responder(settings.clone()))
            .mount(&server)
            .await;
        for verb in ["GET", "DELETE"] {
            Mock::given(method(verb))
                .respond_with(ResponseTemplate::new(405))
                .mount(&server)
                .await;
        }
        McpMock { server, settings }
    }

    /// For a test that mounts its own `Mock` in front of this one.
    pub fn server(&self) -> &MockServer {
        &self.server
    }

    pub fn url(&self) -> String {
        format!("{}/mcp", self.server.uri())
    }

    fn settings(&self) -> std::sync::MutexGuard<'_, Settings> {
        self.settings.lock().unwrap()
    }

    pub async fn tools(&self, tools: Value) {
        self.settings().tools = Some(tools);
    }

    /// Speaks MCP 2026-07-28 from now on: `server/discover` instead of
    /// `initialize`, no session, and every request says who asks in `_meta`.
    pub async fn stateless(&self) {
        self.settings().stateless = true;
    }

    /// From now on it is a server from before 2026-07-28.
    pub async fn legacy(&self) {
        self.settings().stateless = false;
    }

    /// Asks a person before `tool` runs, in the exchange of
    /// https://developers.google.com/workspace/guides/mcp-elicitation.
    pub async fn needs_approval(&self, tool: &str) {
        self.settings().approvals.insert(tool.into());
    }

    /// Answers the next call of `tool` with `result`, whatever else is set;
    /// several are used up in turn.
    pub async fn on_next_call(&self, tool: &str, result: Value) {
        let mut settings = self.settings();
        let queue = settings.next.entry(tool.into()).or_default();
        queue.push_back(result);
    }

    pub async fn on_read(&self, uri: &str, result: Value) {
        self.settings().reads.insert(uri.into(), result);
    }

    pub async fn instructions(&self, text: &str) {
        self.settings().instructions = Some(text.into());
    }

    pub async fn on_call(&self, tool: &str, result: Value) {
        self.settings()
            .calls
            .insert(tool.into(), json!({ "result": result }));
    }

    pub async fn on_call_error(&self, tool: &str, code: i32, message: &str) {
        self.settings()
            .calls
            .insert(tool.into(), rpc_error(code, message));
    }

    /// Answers a call of `tool` on an SSE stream: first the `notification`,
    /// then `result`.
    pub async fn on_call_notifying(&self, tool: &str, result: Value, notification: &str) {
        self.on_call(tool, result).await;
        self.settings()
            .notify
            .insert(tool.into(), notification.into());
    }

    /// Answers `method` with `status`, `headers` and an empty body until
    /// `clear_http_status`.
    pub async fn http_status(&self, method: &str, status: u16, headers: &[(&str, &str)]) {
        let headers = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        self.settings()
            .statuses
            .insert(method.into(), (status, headers));
    }

    pub async fn clear_http_status(&self) {
        self.settings().statuses.clear();
    }

    /// Holds back the answer to `method` by `by`.
    pub async fn delay(&self, method: &str, by: Duration) {
        self.settings().delays.insert(method.into(), by);
    }

    async fn posts(&self, method: &str) -> Vec<(Value, HashMap<String, String>)> {
        let received = self.server.received_requests().await.unwrap_or_default();
        received
            .into_iter()
            .filter(|r| r.method.as_str() == "POST")
            .filter_map(|r| {
                let body: Value = serde_json::from_slice(&r.body).ok()?;
                let headers = r
                    .headers
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.as_str().to_ascii_lowercase(),
                            v.to_str().unwrap_or("").into(),
                        )
                    })
                    .collect();
                (body["method"] == method).then_some((body, headers))
            })
            .collect()
    }

    /// The JSON-RPC bodies of the POSTs for `method`, in arrival order.
    pub async fn requests(&self, method: &str) -> Vec<Value> {
        self.posts(method)
            .await
            .into_iter()
            .map(|(b, _)| b)
            .collect()
    }

    /// The headers of the POSTs for `method`, names lower-cased.
    pub async fn headers_of(&self, method: &str) -> Vec<HashMap<String, String>> {
        self.posts(method)
            .await
            .into_iter()
            .map(|(_, h)| h)
            .collect()
    }

    /// Waits until the session's GET stream was asked for (and refused with
    /// 405), so a later change to what the server takes cannot catch it.
    /// Sign-in discovery may GET the same URL first, without a session id.
    pub async fn wait_for_get_stream(&self) {
        let deadline = tokio::time::Instant::now() + super::WAIT;
        loop {
            let requests = self.server.received_requests().await.unwrap_or_default();
            if requests
                .iter()
                .filter(|r| r.method.as_str() == "GET" && r.url.path() == "/mcp")
                .any(|r| r.headers.contains_key("mcp-session-id"))
            {
                return;
            }
            assert!(tokio::time::Instant::now() < deadline, "no GET stream");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Mounts `POST /oauth/token`, answering a client-credentials token
    /// request with `token`; its URL. A second call replaces the token.
    pub async fn token_endpoint(&self, token: &str) -> String {
        let mounted = self.settings().token.replace(token.into()).is_some();
        if !mounted {
            let settings = self.settings.clone();
            Mock::given(method("POST"))
                .and(path("/oauth/token"))
                .respond_with(move |_: &Request| {
                    let token = settings.lock().unwrap().token.clone();
                    ResponseTemplate::new(200).set_body_json(
                        json!({"access_token": token, "token_type": "Bearer", "expires_in": 3600}),
                    )
                })
                .with_priority(1)
                .mount(&self.server)
                .await;
        }
        format!("{}/oauth/token", self.server.uri())
    }

    /// The form bodies of the token requests, in arrival order.
    pub async fn token_requests(&self) -> Vec<String> {
        let received = self.server.received_requests().await.unwrap_or_default();
        received
            .into_iter()
            .filter(|r| r.url.path() == "/oauth/token")
            .map(|r| String::from_utf8_lossy(&r.body).into_owned())
            .collect()
    }

    /// Answers 401 without `WWW-Authenticate` to every MCP POST whose
    /// `Authorization` is not `Bearer <token>`; a second call replaces the
    /// token. A refused request still shows in `requests`.
    pub async fn require_bearer(&self, token: &str) {
        self.settings().bearer = Some(token.into());
    }

    /// Every request of any method and path.
    pub async fn request_count(&self) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .len()
    }
}

/// A mock with one tool `echo` (a string property `text`) answering `hi`.
pub async fn echo_mock() -> McpMock {
    let mock = McpMock::start().await;
    let echo = json!({"name": "echo", "description": "echo", "inputSchema": {
        "type": "object", "properties": {"text": {"type": "string"}}}});
    mock.tools(json!([echo])).await;
    mock.on_call("echo", json!({"content": [{"type": "text", "text": "hi"}]}))
        .await;
    mock
}
