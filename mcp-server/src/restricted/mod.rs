//! An opt-in read-only transport. The client bearer terminates here, before
//! any engine request. The normal gateway and observer routes are never
//! registered in this mode.
mod grant;
mod skills;
#[cfg(test)]
mod tests;
mod tools;

use self::grant::Grant;
use crate::bus::Bus;
use crate::config::McpConfig;
use crate::handler::{PROTOCOL_VERSION, SESSION_HEADER};
use crate::jsonrpc::{self, JsonRpcResponseId, json_rpc_error, json_rpc_success};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::any};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    port: u16,
    #[serde(default)]
    public_host: Option<String>,
    #[serde(skip)]
    skills: BTreeMap<String, String>,
    clients_function: String,
    guard_function: String,
    // Exact function id -> expected worker name. No wildcard grants.
    reads: BTreeMap<String, String>,
    #[serde(default)]
    hints: BTreeMap<String, Vec<String>>,
}

#[derive(PartialEq, Eq)]
struct Principal {
    id: String,
    digest: String,
}

struct Server<B> {
    bus: Arc<B>,
    policy: Policy,
    sessions: Mutex<HashMap<String, (Principal, Instant)>>,
    authentication: Mutex<Option<(Instant, Arc<Value>)>>,
    requests: tokio::sync::Semaphore,
    accounts: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Semaphore>>>,
    idle: Duration,
    limit: usize,
}

fn one<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

// Match the configured HTTPS authority literally, except that port 443 is optional.
fn valid_public_host(authority: &str) -> bool {
    let name = match authority.split_once(':') {
        Some((name, port)) => {
            if !port
                .parse::<u16>()
                .is_ok_and(|n| n != 0 && n.to_string() == port)
            {
                return false;
            }
            name
        }
        None => authority,
    };
    !name.eq_ignore_ascii_case("localhost")
        && name != "127.0.0.1"
        && name.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn expected_host(policy: &Policy, req: &Request) -> bool {
    let Some(host) = one(req.headers(), "host") else {
        return false;
    };
    if req
        .uri()
        .authority()
        .is_some_and(|a| !a.as_str().eq_ignore_ascii_case(host))
    {
        return false;
    }
    let Some(authority) = policy.public_host.as_deref() else {
        return !["forwarded", "x-forwarded-for", "x-forwarded-host"]
            .iter()
            .any(|key| req.headers().contains_key(*key))
            && (host == format!("127.0.0.1:{}", policy.port)
                || host.eq_ignore_ascii_case(&format!("localhost:{}", policy.port)));
    };
    let name = authority.strip_suffix(":443").unwrap_or(authority);
    host.eq_ignore_ascii_case(name)
        || (!name.contains(':')
            && host
                .strip_suffix(":443")
                .is_some_and(|h| h.eq_ignore_ascii_case(name)))
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, raw) = one(headers, "authorization")?.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer")
        && raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(raw)
}

impl<B: Bus> Server<B> {
    // Only overlapping authentication attempts share a lookup. No TTL:
    // a request arriving after that lookup completes reads the list again.
    // A failed lookup replaces the previous result with an empty response.
    async fn clients(&self, started: Instant) -> Arc<Value> {
        let mut slot = self.authentication.lock().await;
        if let Some((finished, answer)) = slot.as_ref()
            && *finished > started
        {
            return answer.clone();
        }
        let answer = Arc::new(
            self.bus
                .call(
                    &self.policy.clients_function,
                    json!({"supports_functions": true}),
                    Some(3000),
                )
                .await
                .unwrap_or(Value::Null),
        );
        *slot = Some((Instant::now(), answer.clone()));
        answer
    }
    async fn authenticate(&self, raw: &str) -> Option<(Principal, Grant)> {
        let digest = format!("{:x}", Sha256::digest(raw.as_bytes()));
        let result = self.clients(Instant::now()).await;
        let mut found = None;
        for client in result["clients"].as_array()? {
            let Some(stored) = client["digest"].as_str() else {
                continue;
            };
            if bool::from(stored.as_bytes().ct_eq(digest.as_bytes())) {
                let id = client["id"].as_str()?;
                if id.is_empty()
                    || found.is_some()
                    || client.get("active").is_some_and(|v| v != true)
                {
                    return None;
                }
                found = Some((id.to_owned(), Grant::from_client(client)?));
            }
        }
        let (id, grant) = found?;
        Some((Principal { id, digest }, grant))
    }
}

async fn endpoint<B: Bus + 'static>(
    State(server): State<Arc<Server<B>>>,
    req: Request,
) -> Response {
    if !expected_host(&server.policy, &req)
        || req.headers().contains_key("origin")
        || req.uri().query().is_some()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (parts, body) = req.into_parts();
    let Some(token) = bearer(&parts.headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some((principal, grant)) = server.authenticate(token).await else {
        tracing::warn!("MCP authentication refused");
        return StatusCode::UNAUTHORIZED.into_response();
    };
    // Slow clients cannot retain the authentication lock or occupy the
    // entire request pool. Remove inactive account limits as they drain.
    let account = {
        let mut limits = server.accounts.lock().await;
        limits.retain(|_, limit| limit.strong_count() > 0);
        let limit = limits.entry(principal.id.clone()).or_default();
        limit.upgrade().unwrap_or_else(|| {
            let slots = Arc::new(tokio::sync::Semaphore::new(16));
            *limit = Arc::downgrade(&slots);
            slots
        })
    };
    let (Ok(_local), Ok(_global)) = (account.try_acquire(), server.requests.try_acquire()) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes =
        match tokio::time::timeout(Duration::from_secs(10), to_bytes(body, 128 * 1024)).await {
            Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
            Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Ok(Ok(bytes)) => bytes,
        };
    let sid = one(&parts.headers, SESSION_HEADER).map(String::from);
    if parts.headers.contains_key(SESSION_HEADER) && sid.is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(sid) = &sid {
        let mut sessions = server.sessions.lock().await;
        let Some((owner, last)) = sessions.get_mut(sid) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if *owner != principal || last.elapsed() >= server.idle {
            return StatusCode::NOT_FOUND.into_response();
        }
        *last = Instant::now();
        if parts.method == Method::DELETE {
            tracing::info!(client_id=%principal.id,"restricted MCP session closed");
            sessions.remove(sid);
            return StatusCode::OK.into_response();
        }
    }
    if parts.method != Method::POST {
        return (StatusCode::METHOD_NOT_ALLOWED, [("allow", "POST, DELETE")]).into_response();
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(rpc) = jsonrpc::is_json_rpc_request(&body)
        .then(|| jsonrpc::parse_json_rpc_request(&body))
        .flatten()
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // A client must never pass its bearer on as an argument or JSON-RPC id.
    if body.to_string().contains(token) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let init = rpc.method == "initialize";
    if init == sid.is_some() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(id) = rpc.id.map(JsonRpcResponseId::Id) else {
        return StatusCode::ACCEPTED.into_response();
    };
    if init {
        let mut sessions = server.sessions.lock().await;
        sessions.retain(|_, (_, t)| t.elapsed() < server.idle);
        let used = sessions
            .values()
            .filter(|(p, _)| p.id == principal.id)
            .count();
        if sessions.len() >= server.limit || used >= server.limit.div_ceil(2) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let sid = Uuid::new_v4().to_string();
        tracing::info!(client_id=%principal.id,"restricted MCP session opened");
        sessions.insert(sid.clone(), (principal, Instant::now()));
        let instructions = if grant.offers_skills() {
            "Search for available reads, describe an exact id before calling, and use skills for worker guidance. A refusal is final unless it says when to try again. Never supply credentials."
        } else {
            "Search for available reads and describe an exact id before calling. A refusal is final unless it says when to try again. Never supply credentials."
        };
        return ([(SESSION_HEADER,sid)],Json(json_rpc_success(id,json!({
            "protocolVersion":PROTOCOL_VERSION,"capabilities":{"tools":{}},
            "serverInfo":{"name":env!("CARGO_PKG_NAME"),"version":env!("CARGO_PKG_VERSION")},
            "instructions":instructions
        })))).into_response();
    }
    // Do not pass the transport session capability into logs or hook payloads.
    let session = format!(
        "mcp-{:x}",
        Sha256::digest(sid.unwrap_or_default().as_bytes())
    );
    let value = match rpc.method.as_str() {
        "ping" => json!({}),
        "mcp::status" => tools::status(server.bus.as_ref(), &server.policy).await,
        "tools/list" => tools::list(&grant),
        "tools/call" => {
            let result = tools::run(
                server.bus.as_ref(),
                &server.policy,
                &grant,
                &session,
                &rpc.params,
            )
            .await;
            let (text, error) = match result {
                Ok(value) if !tools::sensitive(&value) => {
                    let text = value.to_string();
                    if text.contains(token) {
                        ("Sensitive result withheld.".to_string(), true)
                    } else if text.len() > 100_000 {
                        ("Result too large. Narrow the read.".to_string(), true)
                    } else {
                        (text, false)
                    }
                }
                Ok(_) => ("Sensitive result withheld.".to_string(), true),
                // A refusal can hold the guard's own words. Cut them last, so
                // that no part of the bearer is left.
                Err(reason) if reason.contains(token) => (tools::DENIED.to_string(), true),
                Err(reason) => (reason.chars().take(500).collect(), true),
            };
            // Only the operator-supplied account id and manifest ids are
            // safe to log. Unknown names and arbitrary input stay out.
            let tool = rpc.params["name"]
                .as_str()
                .filter(|name| matches!(*name, "search" | "describe" | "skills" | "call"))
                .unwrap_or("unknown");
            let function = rpc.params["arguments"]["function_id"]
                .as_str()
                .filter(|id| server.policy.reads.contains_key(*id))
                .unwrap_or_default();
            tracing::info!(client_id=%principal.id,tool,function,error,"restricted tool request");
            json!({"content":[{"type":"text","text":text}],"isError":error})
        }
        _ => {
            return Json(json_rpc_error(
                id,
                jsonrpc::METHOD_NOT_FOUND,
                "Unknown method",
            ))
            .into_response();
        }
    };
    Json(json_rpc_success(id, value)).into_response()
}

/// Only the verified, in-memory snapshot can be served.
pub struct Bundle(Policy);

pub fn verify_bundle(cfg: &McpConfig, path: &Path, digest: &str) -> anyhow::Result<Bundle> {
    let policy = skills::load(path, digest)?;
    anyhow::ensure!(
        policy.port != 0
            && policy.public_host.as_deref().is_none_or(valid_public_host)
            && policy.guard_function != policy.clients_function
            && policy.guard_function != "approval::gate"
            && policy.guard_function != "approval::evaluate"
            && !policy.guard_function.is_empty()
            && !policy.clients_function.is_empty()
            && !policy.reads.is_empty()
            && policy
                .reads
                .iter()
                .all(|(id, owner)| skills::valid_id(owner)
                    && id.contains("::")
                    && !id.contains(['*', '/'])
                    && id != &policy.clients_function
                    && id != &policy.guard_function)
            && cfg.api_path == "/mcp"
            && cfg.middleware_function_ids.is_empty()
            && cfg.allowed_origins.is_empty()
            && cfg.max_sessions > 0
            && cfg.session_idle_ttl_secs > 0,
        "invalid restricted mode configuration"
    );
    Ok(Bundle(policy))
}

pub async fn serve(
    bus: Arc<iii_sdk::IIIClient>,
    cfg: &McpConfig,
    Bundle(policy): Bundle,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, policy.port)).await?;
    let server = Arc::new(Server {
        bus,
        policy,
        sessions: Mutex::default(),
        authentication: Mutex::default(),
        accounts: Mutex::default(),
        requests: tokio::sync::Semaphore::new(32),
        idle: Duration::from_secs(cfg.session_idle_ttl_secs),
        limit: cfg.max_sessions,
    });
    let status = tools::status(server.bus.as_ref(), &server.policy).await;
    let message = status["message"].as_str().unwrap_or_default();
    if status["ready"] == true {
        tracing::info!("mcp::status {message}");
    } else {
        tracing::warn!("mcp::status {message}");
    }
    let app = Router::new()
        .route("/mcp", any(endpoint))
        .with_state(server);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
