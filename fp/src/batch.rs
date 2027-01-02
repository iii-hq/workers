//! `fp::batch`: N independent calls in one request, each answered in place.
//!
//! Unlike `fp::pipe`, nothing is threaded: every call carries its own
//! payload, they run at once (or `concurrency` at a time), and the response
//! lists one entry per call, `ok` with the result or `error` with the code
//! and message. A failing call never hides the others. Results come back
//! whole, so each is capped (`max_entry_bytes`, default 16 KB) and the call
//! count past `max_calls` (default 12) only warns: the whole response still
//! has to fit the caller's delivery budget.
//!
//! Steps run with THIS worker's authority, exactly as pipe steps do, so the
//! same refusals apply (see `pipe::forbidden_step`) and the batch call is the
//! approval surface.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use iii_sdk::IIIClient;

use crate::pipe;
use crate::util;

pub const BATCH_ID: &str = "fp::batch";
pub const BATCH_DESC: &str = r#"Run several INDEPENDENT calls in one request and get every answer in place: { calls: [{ id?, function, payload?, namespace?, timeout_ms? }], concurrency?, stop_on_error?, timeout_ms? (default 10000 per call), max_entry_bytes? (default 16384), max_calls? (default 12; more only warns) } → { ok, completed, failed, results: [{ id, function, status: "ok", result, chars, truncated? } | { id, function, status: "error", code, message }], warnings }. A result over max_entry_bytes comes back as the first bytes of its JSON text ending in "… [truncated: N chars in all; call <function> directly for the whole result]", with truncated: true: it is not the whole result. Nothing is threaded between calls; for that use fp::pipe. A batch is not a pipe step and a pipe is not a batch call: fp::batch and fp::pipe cannot be calls, and the same refusals as pipe steps apply. While the approval gate runs, a call naming another namespace is refused; call it directly with namespace. ok is true only when every call answered; completed and failed count the outcomes. A refusal lists every problem in the request."#;

const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_MAX_ENTRY_BYTES: usize = 16 * 1024;
const DEFAULT_MAX_CALLS: usize = 12;
/// ponytail: hard ceiling so one call cannot fan out without bound; raise
/// when a real caller needs more than this many at once.
const HARD_MAX_CALLS: usize = 64;

// NOTE: not `deny_unknown_fields` — the engine injects `_caller_worker_id`
// (see pipe.rs). `BatchCall` stays strict.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BatchRequest {
    /// Independent calls; results come back in this order.
    pub calls: Vec<BatchCall>,
    /// How many run at once (default: all).
    #[serde(default)]
    pub concurrency: Option<u32>,
    /// Run in order and stop after the first error (default false: every
    /// call runs and reports).
    #[serde(default)]
    pub stop_on_error: Option<bool>,
    /// Per-call budget when a call sets none (default 10000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Largest serialized result kept per entry (default 16384); a bigger
    /// one is cut to the first bytes of its JSON text, ending in `… [truncated:
    /// N chars in all; call <function> directly for the whole result]`, all
    /// within this many bytes, and marked `truncated`.
    #[serde(default)]
    pub max_entry_bytes: Option<u64>,
    /// Calls per request before a warning (default 12).
    #[serde(default)]
    pub max_calls: Option<u32>,
    // Harness-stamped filesystem scope; forwarded onto scoped calls, never
    // model-supplied. `//` on purpose: a `///` would publish it.
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchCall {
    /// Echoed on the result; defaults to the call's position (`"0"`, `"1"`, …).
    #[serde(default)]
    pub id: Option<String>,
    /// Function id to call.
    pub function: String,
    #[serde(default)]
    pub payload: Option<Value>,
    /// Namespace of the target function (default: this worker's; say
    /// `default` for the engine's).
    #[serde(default)]
    pub namespace: Option<String>,
    /// Budget for this call alone.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum BatchResult {
    Ok {
        id: String,
        function: String,
        result: Value,
        /// Size of the full result (chars of its string or serialized form).
        chars: usize,
        /// Set when `result` is a cut of the JSON text, not the value; the cut
        /// ends in `… [truncated: N chars in all; call <function> directly for
        /// the whole result]`.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    Error {
        id: String,
        function: String,
        code: String,
        message: String,
    },
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchResponse {
    /// True when every call answered `ok`.
    pub ok: bool,
    /// Calls that answered with a result.
    pub completed: usize,
    /// Calls that answered with an error, including `SKIPPED`.
    pub failed: usize,
    pub results: Vec<BatchResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn forbidden_call(function_id: &str, approval_gate_running: bool) -> Option<String> {
    if function_id == BATCH_ID || function_id == pipe::PIPE_ID {
        return Some(
            "batches do not nest, and a pipe is not a batch call — call it directly".into(),
        );
    }
    pipe::forbidden_step(function_id, approval_gate_running).map(str::to_string)
}

fn call_args(call: &BatchCall, fs_scope: Option<&Value>) -> Result<Value, String> {
    let args = call.payload.clone().unwrap_or_else(|| json!({}));
    pipe::bus_step_args(&call.function, args, fs_scope)
}

fn validate_with_approval_gate(
    req: &BatchRequest,
    approval_gate_running: bool,
    own_namespace: &str,
) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    if req.calls.is_empty() || req.calls.len() > HARD_MAX_CALLS {
        problems.push(format!("a batch takes 1..={HARD_MAX_CALLS} calls"));
    }
    for (i, call) in req.calls.iter().enumerate() {
        let gated = if approval_gate_running {
            pipe::gate_refusals(
                &call.function,
                call.namespace.as_deref(),
                own_namespace,
                BATCH_ID,
            )
        } else {
            Vec::new()
        };
        let kept = pipe::kept_state_write(&call.function, call.payload.as_ref(), None);
        for reason in forbidden_call(&call.function, false)
            .into_iter()
            .chain(kept.map(str::to_string))
            .chain(gated)
        {
            problems.push(format!("call {} ({}): {reason}", i + 1, call.function));
        }
        if pipe::is_scoped_step(&call.function) && req.fs_scope.is_none() {
            problems.push(format!(
                "call {} ({}): filesystem-scoped calls (shell::*/coder::*) run only under a \
                 harness-stamped filesystem scope, and this request carries none — call the \
                 function directly",
                i + 1,
                call.function
            ));
        }
    }
    pipe::refused("batch", problems)?;
    let mut warnings = Vec::new();
    let max_calls = req
        .max_calls
        .map(|n| n as usize)
        .unwrap_or(DEFAULT_MAX_CALLS);
    if req.calls.len() > max_calls {
        warnings.push(format!(
            "{} calls at once (limit {max_calls}): too many calls in one batch may make the \
             response too large to deliver — split the batch or lower max_entry_bytes",
            req.calls.len()
        ));
    }
    Ok(warnings)
}

pub fn validate(req: &BatchRequest) -> Result<Vec<String>, String> {
    validate_with_approval_gate(req, true, &pipe::env_namespace())
}

fn error_parts(error: &iii_sdk::Error) -> (String, String) {
    match error {
        iii_sdk::Error::Remote { code, message, .. } => (code.clone(), message.clone()),
        iii_sdk::Error::Timeout => ("TIMEOUT".into(), error.to_string()),
        iii_sdk::Error::NotConnected => ("NOT_CONNECTED".into(), error.to_string()),
        iii_sdk::Error::Handler(message) => ("HANDLER".into(), message.clone()),
        other => ("ERROR".into(), other.to_string()),
    }
}

/// Keep a result whole up to `max_bytes` of its JSON text; past that, keep
/// the first `max_bytes` bytes (on a char boundary) as a string.
fn capped(value: Value, max_bytes: usize) -> (Value, usize, bool) {
    let chars = pipe::chars_of(&value);
    let text = match &value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if text.len() <= max_bytes {
        return (value, chars, false);
    }
    // A whole value keeps its handles for the caller; this cut text is one the
    // harness cannot look inside, so withhold the keys before the cut.
    let mut keys = Vec::new();
    pipe::stream_access_keys(&value, &mut keys);
    let text = pipe::withhold_access_keys(text, &keys);
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (Value::String(text[..end].to_string()), chars, true)
}

/// End a cut entry with a marker that says it is not the whole result and
/// where the whole result is. The marker counts inside `max_bytes`, so the
/// documented bound holds even when the limit is shorter than the marker:
/// then the entry is only the marker's first `max_bytes` bytes (on a char
/// boundary), with no result text.
fn marked(cut: &str, chars: usize, function: &str, max_bytes: usize) -> String {
    let marker = format!(
        "… [truncated: {chars} chars in all; call {function} directly for the whole result]"
    );
    let keep = cut.floor_char_boundary(max_bytes.saturating_sub(marker.len()));
    let mut text = format!("{}{marker}", &cut[..keep]);
    text.truncate(text.floor_char_boundary(max_bytes));
    text
}

async fn one(
    iii: Arc<IIIClient>,
    index: usize,
    call: BatchCall,
    args: Value,
    timeout_ms: u64,
    max_bytes: usize,
    session: Option<&str>,
) -> BatchResult {
    let id = call.id.clone().unwrap_or_else(|| index.to_string());
    let function = call.function.clone();
    // Transforms are pure, so they run inline whatever the namespace: the
    // result is the same value, never the `{ value }` wrapper of a bus call.
    let outcome: Result<Value, (String, String)> = match util::apply(&function, &args) {
        Some(result) => result.map_err(|message| ("INVALID_ARGS".to_string(), message)),
        None => {
            let namespace = call.namespace.as_deref();
            let request = pipe::step_request(&function, namespace, args, timeout_ms, session);
            // As in `pipe::run`: the gate can register while earlier calls
            // run, so a call its state decides reads it again.
            let own = iii.namespace().unwrap_or_else(|| "default".into());
            let gated = pipe::gate_refusals(&function, namespace, &own, BATCH_ID);
            if !gated.is_empty() && pipe::approval_gate_running(&iii).await.unwrap_or(true) {
                Err(("FORBIDDEN".to_string(), gated.join("; ")))
            } else {
                iii.call(request)
                    .await
                    .map(|answer| pipe::without_person_only(&function, answer))
                    .map_err(|e| error_parts(&e))
            }
        }
    };
    match outcome {
        Ok(value) => {
            let (result, chars, truncated) = capped(value, max_bytes);
            let result = match result {
                Value::String(cut) if truncated => {
                    Value::String(marked(&cut, chars, &function, max_bytes))
                }
                other => other,
            };
            BatchResult::Ok {
                id,
                function,
                result,
                chars,
                truncated,
            }
        }
        Err((code, message)) => BatchResult::Error {
            id,
            function,
            code,
            message,
        },
    }
}

/// The gate state for a batch only the gate's answer splits. An unknown state
/// refuses either way: a batch that passes without the gate (a call in another
/// namespace) gets that call's refusal, while one that needs the gate (a
/// database write) keeps the lookup error, so no write runs on a guess.
fn split_gate(passes_without_gate: bool, lookup: Result<bool, String>) -> Result<bool, String> {
    match lookup {
        Err(_) if passes_without_gate => Ok(true),
        lookup => lookup,
    }
}

pub async fn run(iii: Arc<IIIClient>, req: BatchRequest) -> Result<BatchResponse, String> {
    let own = iii.namespace().unwrap_or_else(|| "default".into());
    let session = pipe::calling_session();
    let warnings = match (
        validate_with_approval_gate(&req, false, &own),
        validate_with_approval_gate(&req, true, &own),
    ) {
        (Ok(w), Ok(_)) => w,
        (Err(_), Err(_)) => {
            // The gate only decides database writes and calls in another
            // namespace, so the complete list needs its real state when the
            // batch holds one. Batches without one stay off the bus, and an
            // unknown state fails closed.
            let gate = if req.calls.iter().any(|c| {
                (c.function.starts_with("database::") && c.function != "database::query")
                    || pipe::other_namespace(c.namespace.as_deref(), &own).is_some()
            }) {
                pipe::approval_gate_running(&iii).await.unwrap_or(true)
            } else {
                false
            };
            validate_with_approval_gate(&req, gate, &own)?
        }
        (off, _) => {
            let gate = split_gate(off.is_ok(), pipe::approval_gate_running(&iii).await)?;
            validate_with_approval_gate(&req, gate, &own)?
        }
    };
    let default_timeout = req.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    let max_bytes = req
        .max_entry_bytes
        .map(|b| b as usize)
        .unwrap_or(DEFAULT_MAX_ENTRY_BYTES);
    let stop_on_error = req.stop_on_error.unwrap_or(false);
    let fs_scope = req.fs_scope.clone();
    // What a skipped entry reports, taken before the calls are consumed.
    let labels: Vec<(String, String)> = req
        .calls
        .iter()
        .enumerate()
        .map(|(i, call)| {
            let id = call.id.clone().unwrap_or_else(|| i.to_string());
            (id, call.function.clone())
        })
        .collect();

    let prepared: Vec<(usize, BatchCall, Result<Value, String>, u64)> = req
        .calls
        .into_iter()
        .enumerate()
        .map(|(i, call)| {
            let args = call_args(&call, fs_scope.as_ref());
            let timeout = call.timeout_ms.unwrap_or(default_timeout);
            (i, call, args, timeout)
        })
        .collect();

    let mut results: Vec<Option<BatchResult>> = (0..prepared.len()).map(|_| None).collect();

    if stop_on_error {
        for (i, call, args, timeout) in prepared {
            let result = match args {
                Ok(args) => {
                    let session = session.as_deref();
                    one(iii.clone(), i, call, args, timeout, max_bytes, session).await
                }
                Err(message) => invalid(i, &call, message),
            };
            let failed = matches!(result, BatchResult::Error { .. });
            results[i] = Some(result);
            if failed {
                break;
            }
        }
    } else {
        let limit = req
            .concurrency
            .map(|n| n.max(1) as usize)
            .unwrap_or(prepared.len().max(1));
        let gate = Arc::new(Semaphore::new(limit));
        let mut set = tokio::task::JoinSet::new();
        for (i, call, args, timeout) in prepared {
            let iii = iii.clone();
            let gate = gate.clone();
            let session = session.clone();
            set.spawn(async move {
                let _permit = gate.acquire_owned().await;
                let result = match args {
                    Ok(args) => {
                        let session = session.as_deref();
                        one(iii, i, call, args, timeout, max_bytes, session).await
                    }
                    Err(message) => invalid(i, &call, message),
                };
                (i, result)
            });
        }
        while let Some(joined) = set.join_next().await {
            let (i, result) = joined.map_err(|e| format!("batch task failed: {e}"))?;
            results[i] = Some(result);
        }
    }

    // A skipped entry keeps the caller's id and its function name.
    let results: Vec<BatchResult> = results
        .into_iter()
        .zip(labels)
        .map(|(r, (id, function))| {
            r.unwrap_or_else(|| BatchResult::Error {
                id,
                function,
                code: "SKIPPED".into(),
                message: "not run: an earlier call failed and stop_on_error is set".into(),
            })
        })
        .collect();
    let completed = results
        .iter()
        .filter(|r| matches!(r, BatchResult::Ok { .. }))
        .count();
    let failed = results.len() - completed;
    Ok(BatchResponse {
        ok: failed == 0,
        completed,
        failed,
        results,
        warnings,
    })
}

fn invalid(index: usize, call: &BatchCall, message: String) -> BatchResult {
    BatchResult::Error {
        id: call.id.clone().unwrap_or_else(|| index.to_string()),
        function: call.function.clone(),
        code: "INVALID_ARGS".into(),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_takes_a_namespace_and_refuses_unknown_fields() {
        let call = json!({ "function": "state::get", "namespace": "other" });
        let call: BatchCall = serde_json::from_value(call).unwrap();
        assert_eq!(call.namespace.as_deref(), Some("other"));
        let typo = json!({ "function": "state::get", "namespce": "other" });
        assert!(serde_json::from_value::<BatchCall>(typo).is_err());
    }

    fn parse(v: Value) -> BatchRequest {
        serde_json::from_value(v).unwrap()
    }

    fn call_in(namespace: Option<&str>) -> BatchRequest {
        parse(json!({
            "fs_scope": { "root": "/work/session-7" },
            "calls": [{ "function": "shell::exec", "namespace": namespace }],
        }))
    }

    /// A name with a machine in front is read as the harness reads it.
    #[test]
    fn a_batch_refuses_what_a_pipe_does_on_another_machine_too() {
        for function in ["laptop::secrets::form::fill", "laptop::secrets::resolve"] {
            let batch = parse(json!({ "calls": [{ "function": function, "payload": {} }] }));
            let refused = validate_with_approval_gate(&batch, false, "own").unwrap_err();
            assert!(refused.contains(function), "{refused}");
            assert!(pipe::forbidden_step(function, false).is_some());
        }
    }

    #[test]
    fn an_unknown_gate_state_refuses_a_split_batch() {
        let lost = || Err("could not inspect approval-gate availability".to_string());
        // A call in another namespace passes only without the gate: refuse it.
        assert_eq!(split_gate(true, lost()), Ok(true));
        let err = validate_with_approval_gate(&call_in(Some("other")), true, "own").unwrap_err();
        assert!(err.contains("must be approved in that namespace"), "{err}");
        // A database write passes only with the gate: keep the lookup error.
        assert!(split_gate(false, lost()).is_err());
        assert_eq!(split_gate(false, Ok(false)), Ok(false));
        assert_eq!(split_gate(true, Ok(false)), Ok(false));
    }

    #[test]
    fn a_call_in_another_namespace_is_refused_while_the_gate_runs() {
        let err = validate_with_approval_gate(&call_in(Some("other")), true, "own").unwrap_err();
        assert!(
            err.contains(
                "call 1 (shell::exec): a call in namespace other must be approved in that \
                 namespace — call shell::exec directly with \"namespace\": \"other\" instead \
                 of through fp::batch"
            ),
            "{err}"
        );
    }

    #[test]
    fn a_call_in_its_own_namespace_or_without_one_still_runs_under_the_gate() {
        for namespace in [None, Some("own"), Some(" ")] {
            let req = call_in(namespace);
            assert!(
                validate_with_approval_gate(&req, true, "own").is_ok(),
                "{namespace:?}"
            );
        }
    }

    #[test]
    fn without_a_gate_a_call_may_name_any_namespace() {
        assert!(validate_with_approval_gate(&call_in(Some("other")), false, "own").is_ok());
    }

    #[test]
    fn a_call_the_gate_decides_is_refused_with_the_up_front_reason() {
        for (function, namespace) in [
            ("database::execute", None),
            ("state::get", Some("other")),
            ("database::execute", Some("other")),
        ] {
            let req = parse(json!({ "calls": [{ "function": function, "namespace": namespace }] }));
            let up_front = validate_with_approval_gate(&req, true, "own").unwrap_err();
            let reasons = pipe::gate_refusals(function, namespace, "own", BATCH_ID);
            assert!(!reasons.is_empty(), "{function}");
            for reason in reasons {
                let problem = format!("call 1 ({function}): {reason}");
                assert!(up_front.contains(&problem), "{up_front}");
            }
        }
        for (function, namespace) in [
            ("database::query", None),
            ("state::get", Some("own")),
            ("fp::pipe", None),
        ] {
            let reasons = pipe::gate_refusals(function, namespace, "own", BATCH_ID);
            assert!(reasons.is_empty(), "{function}: {reasons:?}");
        }
    }

    #[test]
    fn batch_refuses_mesh_node_calls() {
        for function in [
            "laptop::mesh-node::update",
            "a::b::mesh-node::workers::apply",
            "laptop::shell::workspace::reset",
            "a::b::configuration::get",
            "laptop::fp::batch",
            "laptop::fp::pipe",
            "a::b::mesh::ui-content",
            "bridge.invoke",
            "bridge.invoke_async",
        ] {
            let req = parse(json!({ "calls": [{ "function": function }] }));
            assert!(validate(&req).unwrap_err().contains(function), "{function}");
        }
    }

    #[test]
    fn a_call_writes_no_scope_the_engine_keeps() {
        let batch = |function: &str, payload: &Value| {
            parse(json!({ "calls": [{ "function": function, "payload": payload }] }))
        };
        for (function, payload, needle) in pipe::tests::kept_writes() {
            let req = batch(&function, &payload);
            for gate in [false, true] {
                let err = validate_with_approval_gate(&req, gate, "own").unwrap_err();
                assert!(err.contains("1 problem(s)"), "{err}");
                assert!(err.contains(needle), "{function} {payload}: {err}");
                assert!(!err.ends_with("..."), "{err}");
            }
        }
        for (function, payload) in pipe::tests::ordinary_state_calls() {
            let checked = validate(&batch(function, &payload));
            assert_eq!(checked, Ok(vec![]), "{function} {payload}");
        }
    }

    #[test]
    fn a_router_catalog_read_rides_a_batch() {
        let req = parse(json!({ "calls": [
            { "function": "router::models::list", "payload": {} },
            { "function": "kanban::project::list", "payload": {} },
        ]}));
        assert!(validate(&req).is_ok());
        let req = parse(json!({ "calls": [
            { "function": "router::models::list" },
            { "function": "router::chat" },
        ]}));
        let err = validate(&req).unwrap_err();
        assert!(err.contains("1 problem(s): call 2 (router::chat)"), "{err}");
        // The hint naming the allowed reads survives the per-problem cap.
        let req = parse(json!({ "calls": [{ "function": "a::b::provider::anthropic::chat" }] }));
        assert!(
            validate(&req)
                .unwrap_err()
                .contains("router::provider::list are allowed")
        );
    }

    #[test]
    fn a_batch_accepts_read_attachment() {
        let calls: Vec<Value> = (0..14)
            .map(|i| {
                json!({ "function": "session::read-attachment",
                        "payload": { "attachment_id": format!("a_{i}") } })
            })
            .collect();
        let warnings = validate(&parse(json!({ "calls": calls }))).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("14 calls at once"), "{warnings:?}");
        // The refusal of another session call names the read.
        let req = parse(json!({ "calls": [{ "function": "session::put-attachment" }] }));
        let err = validate(&req).unwrap_err();
        assert!(
            err.contains("get-attachment/list-attachments/read-attachment)"),
            "{err}"
        );
    }

    #[test]
    fn the_window_the_guidance_names_fits_an_entry() {
        // Three bytes a character, beside more metadata than a read carries.
        let cut = |chars: usize| {
            let read = json!({ "attachment": "m".repeat(2_000), "text": "\u{8a9e}".repeat(chars) });
            capped(read, DEFAULT_MAX_ENTRY_BYTES).2
        };
        assert!(!cut(4_000));
        assert!(cut(20_000));
    }

    #[test]
    fn batch_args_strip_remote_scope_and_preserve_local_stamping() {
        for trusted in [Some(json!({ "root": "/work/session-7" })), None] {
            for function in ["laptop::coder::read-file", "a::b::shell::exec"] {
                for payload in [
                    json!({ "path": "a", "fs_scope": { "root": "/evil" } }),
                    json!({ "path": "a" }),
                ] {
                    let req = parse(json!({
                        "fs_scope": trusted,
                        "calls": [{ "function": function, "payload": payload }],
                    }));
                    assert!(validate(&req).is_ok(), "{function}");
                    assert_eq!(
                        call_args(&req.calls[0], req.fs_scope.as_ref()).unwrap(),
                        json!({ "path": "a" }),
                        "{function}"
                    );
                }
            }
        }

        let req = parse(json!({
            "fs_scope": { "root": "/work/session-7" },
            "calls": [
                { "function": "coder::read-file", "payload": { "path": "a", "fs_scope": {} } },
                { "function": "laptop::coder::read-file" },
                { "function": "coder::read-file", "payload": "a" },
                { "function": "laptop::browser::open", "payload": { "fs_scope": 1 } },
                { "function": "laptop::shell::filesystem::read", "payload": { "fs_scope": 1 } },
            ],
        }));
        assert_eq!(
            call_args(&req.calls[0], req.fs_scope.as_ref()).unwrap(),
            json!({ "path": "a", "fs_scope": { "root": "/work/session-7" } })
        );
        assert_eq!(call_args(&req.calls[1], None).unwrap(), json!({}));
        assert!(call_args(&req.calls[0], None).is_err());
        assert!(call_args(&req.calls[2], req.fs_scope.as_ref()).is_err());
        for call in &req.calls[3..] {
            assert_eq!(
                call_args(call, req.fs_scope.as_ref()).unwrap(),
                json!({ "fs_scope": 1 })
            );
        }
    }

    #[test]
    fn validates_count_nesting_and_warns_past_the_limit() {
        assert!(validate(&parse(json!({ "calls": [] }))).is_err());
        for nested in [BATCH_ID, pipe::PIPE_ID, "harness::send", "workflow::start"] {
            assert!(
                validate(&parse(json!({ "calls": [{ "function": nested }] }))).is_err(),
                "{nested}"
            );
        }
        let twelve: Vec<Value> = (0..12)
            .map(|_| json!({ "function": "fp::size", "payload": { "value": [] } }))
            .collect();
        assert!(
            validate(&parse(json!({ "calls": twelve })))
                .unwrap()
                .is_empty()
        );
        let thirteen: Vec<Value> = (0..13)
            .map(|_| json!({ "function": "fp::size", "payload": { "value": [] } }))
            .collect();
        let warnings = validate(&parse(json!({ "calls": thirteen }))).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("too large to deliver"));
        assert!(
            validate(&parse(json!({ "calls": thirteen, "max_calls": 20 })))
                .unwrap()
                .is_empty()
        );
        // Scoped calls need the harness stamp.
        assert!(
            validate(&parse(
                json!({ "calls": [{ "function": "coder::read-file" }] })
            ))
            .is_err()
        );
    }

    #[test]
    fn caps_an_entry_at_max_bytes_and_keeps_the_full_size() {
        let (kept, chars, truncated) = capped(json!("abc"), 16);
        assert_eq!((kept, chars, truncated), (json!("abc"), 3, false));
        let big = "é".repeat(20); // 40 bytes, 20 chars
        let (cut, chars, truncated) = capped(Value::String(big), 7);
        assert_eq!(chars, 20);
        assert!(truncated);
        assert_eq!(cut, json!("ééé")); // 6 bytes: the 7th lands mid-char
        let (obj, _, truncated) = capped(json!({ "k": "v" }), 2);
        assert!(truncated);
        assert_eq!(obj, json!("{\""));
    }

    #[tokio::test]
    async fn a_capped_entry_withholds_stream_handle_keys() {
        // Transforms never touch the bus, so a disconnected client is fine.
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:1"));
        let handle = json!({ "channel_id": "c1", "access_key": "secret-key", "direction": "read" });
        // A `shell::fs::read` return, padded past the cap.
        let read = json!({ "content": handle, "size": 16, "tail": "x".repeat(400) });
        let req = parse(json!({ "max_entry_bytes": 400, "calls": [
            { "function": "fp::get", "payload": { "value": read, "path": "" } },
        ]}));
        let response = run(iii, req).await.unwrap();
        let BatchResult::Ok {
            result: Value::String(text),
            truncated: true,
            ..
        } = &response.results[0]
        else {
            panic!("expected a capped entry, got {:?}", response.results[0]);
        };
        assert!(!text.contains("secret-key"), "{text}");
        assert!(text.contains("coder::read-file"), "{text}");
        assert!(text.contains(r#""channel_id":"c1""#), "{text}");
        assert!(text.contains(r#""direction":"read""#), "{text}");
        // Keys sort, so `access_key` leads a handle: a cut at 30 bytes lands in it.
        let (cut, _, _) = capped(json!({ "content": handle }), 30);
        assert!(!cut.as_str().unwrap().contains("secr"), "{cut}");
        // A whole result stays the value; the harness withholds its handles.
        let (whole, _, truncated) = capped(json!({ "content": handle }), 16_384);
        assert!(!truncated);
        assert_eq!(whole["content"]["access_key"], "secret-key");
    }

    #[tokio::test]
    async fn a_cut_entry_ends_in_a_marker_inside_the_limit() {
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:1"));
        // Keys sort, so a long history leads and the cut lands before `description`.
        let card = json!({ "activity": "a".repeat(600), "description": "Scope", "title": "t" });
        let small = json!({ "title": "t" });
        let whole = card.to_string().chars().count();
        let req = parse(json!({ "max_entry_bytes": 400, "calls": [
            { "function": "fp::get", "payload": { "value": card, "path": "" } },
            { "function": "fp::get", "payload": { "value": small, "path": "" } },
        ]}));
        let response = run(iii, req).await.unwrap();
        let BatchResult::Ok {
            result: Value::String(text),
            chars,
            truncated: true,
            ..
        } = &response.results[0]
        else {
            panic!("expected a cut entry, got {:?}", response.results[0]);
        };
        assert_eq!(*chars, whole);
        let marker = format!(
            "… [truncated: {whole} chars in all; call fp::get directly for the whole result]"
        );
        assert!(text.ends_with(&marker), "{text}");
        assert!(text.starts_with(r#"{"activity":"aaa"#), "{text}");
        assert_eq!(text.len(), 400, "ASCII text fills the limit exactly");
        // An entry under the limit is the value itself, with no marker.
        assert_eq!(
            response.results[1],
            BatchResult::Ok {
                id: "1".into(),
                function: "fp::get".into(),
                result: small.clone(),
                chars: small.to_string().chars().count(),
                truncated: false
            }
        );
    }

    #[test]
    fn a_limit_shorter_than_the_marker_keeps_the_bound() {
        let marker = "… [truncated: 600 chars in all; call fp::get directly for the whole result]";
        // The bound wins: no result text, and the marker's first bytes.
        assert_eq!(marked("abc", 600, "fp::get", 20), &marker[..20]);
        assert_eq!(marked("abc", 600, "fp::get", marker.len()), marker);
        assert_eq!(
            marked("abc", 600, "fp::get", marker.len() + 1),
            format!("a{marker}")
        );
        // `…` is three bytes: a limit inside it keeps nothing rather than half a char.
        assert_eq!(marked("abc", 600, "fp::get", 2), "");
        assert_eq!(marked("abc", 600, "fp::get", 0), "");
    }

    #[test]
    fn a_marked_cut_lands_on_a_char_boundary() {
        let marker = "… [truncated: 20 chars in all; call f directly for the whole result]";
        // Seven bytes of room land inside the fourth `é`, so three are kept.
        let text = marked(&"é".repeat(20), 20, "f", marker.len() + 7);
        assert_eq!(text, format!("ééé{marker}"));
    }

    #[test]
    fn error_parts_keep_the_remote_code() {
        let (code, message) = error_parts(&iii_sdk::Error::Remote {
            code: "NOT_FOUND".into(),
            message: "no such thing".into(),
            stacktrace: None,
        });
        assert_eq!(
            (code.as_str(), message.as_str()),
            ("NOT_FOUND", "no such thing")
        );
        assert_eq!(error_parts(&iii_sdk::Error::Timeout).0, "TIMEOUT");
    }

    #[tokio::test]
    async fn inline_transforms_answer_in_place_without_a_bus() {
        // Transforms never touch the bus, so a disconnected client is fine.
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:1"));
        let req = parse(json!({ "calls": [
            { "id": "a", "function": "fp::size", "payload": { "value": [1, 2, 3] } },
            { "function": "fp::get", "payload": { "value": { "x": 1 }, "path": "/nope" } },
        ]}));
        let response = run(iii, req).await.unwrap();
        assert!(!response.ok);
        assert_eq!((response.completed, response.failed), (1, 1));
        assert_eq!(
            response.results[0],
            BatchResult::Ok {
                id: "a".into(),
                function: "fp::size".into(),
                result: json!(3),
                chars: 1,
                truncated: false
            }
        );
        match &response.results[1] {
            BatchResult::Error { id, code, .. } => {
                assert_eq!(id, "1");
                assert_eq!(code, "INVALID_ARGS");
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[test]
    fn an_oversized_batch_still_reports_every_other_problem() {
        let mut calls = vec![json!({ "function": "fp::pipe" })];
        calls.extend(
            (0..HARD_MAX_CALLS)
                .map(|_| json!({ "function": "fp::size", "payload": { "value": [] } })),
        );
        let req = parse(json!({ "calls": calls }));
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("batch refused, 2 problem(s)"), "{err}");
        assert!(err.contains("a batch takes 1..=64 calls"), "{err}");
        assert!(err.contains("call 1 (fp::pipe)"), "{err}");
    }

    #[test]
    fn refusals_name_every_bad_call_at_once() {
        let req = parse(json!({ "calls": [
            { "function": "fp::pipe" },
            { "function": "fp::size", "payload": { "value": [] } },
            { "function": "configuration::get" },
        ]}));
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("batch refused, 2 problem(s)"), "{err}");
        assert!(
            err.contains("call 1 (fp::pipe)") && err.contains("call 3 (configuration::get)"),
            "{err}"
        );
    }
}
