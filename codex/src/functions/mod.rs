//! Register the codex::* surface. Handlers parse at the unknown boundary and
//! delegate to the codex turn loop; schemas are published via request_format
//! so `iii call codex::run --help` prints the parameter table.

pub mod types;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::{Value, json};

use crate::codex;
use crate::configuration::ConfigCell;
use crate::state::{list_sessions, load_session, mark_error};
use types::{RunRequest, SessionIdRequest};

fn schema_value<T: schemars::JsonSchema>() -> Value {
    let root = schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<T>();
    let mut v = serde_json::to_value(root).expect("schema serializes");
    // The registry publish validator has no meta-schema registered, so the
    // `$schema` key schemars stamps at the root fails publish. Strip it; the
    // schema body is what the engine + registry consume.
    if let Some(obj) = v.as_object_mut() {
        obj.remove("$schema");
    }
    v
}

fn run_response_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "session_id": { "type": "string" },
            "codex_thread_id": { "type": ["string", "null"] },
            "result": { "type": "string" },
            "stop_reason": { "type": "string" },
            "is_error": { "type": "boolean" },
            "num_turns": { "type": "integer" },
            "usage": { "type": ["object", "null"] },
            "busy": { "type": "boolean" },
            "reason": { "type": "string" },
        },
    })
}

pub fn register_all(iii: &IIIClient, cell: ConfigCell) {
    // codex::run — run a turn and wait for the result.
    {
        let iii_h = iii.clone();
        let cell_h = cell.clone();
        iii.register_function(
            "codex::run",
            RegisterFunction::new_async(move |req: RunRequest| {
                let iii_h = iii_h.clone();
                let cell_h = cell_h.clone();
                async move {
                    let cfg = { cell_h.read().await.clone() };
                    Ok::<Value, Error>(codex::run(iii_h, cfg, req).await)
                }
            })
            .request_format(schema_value::<RunRequest>())
            .response_format(run_response_schema())
            .description(
                "Run a Codex coding-agent turn and wait for its result. Accepts `prompt` or a \
                 `messages` array plus a `codex_config` pass-through; delivers raw Codex events on \
                 codex::on-raw-event and AgentEvent frames on codex::on-agent-event, and returns \
                 {session_id, result, usage}.",
            )
            .metadata(json!({ "needs_human": true })),
        );
    }

    // codex::start — fire-and-forget; progress on the event feeds.
    {
        let iii_h = iii.clone();
        let cell_h = cell.clone();
        iii.register_function(
            "codex::start",
            RegisterFunction::new_async(move |req: RunRequest| {
                let iii_h = iii_h.clone();
                let cell_h = cell_h.clone();
                async move {
                    let session_id = req
                        .session_id
                        .clone()
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    let mut started = req;
                    started.session_id = Some(session_id.clone());
                    let bg_iii = iii_h.clone();
                    let bg_id = session_id.clone();
                    let cfg = { cell_h.read().await.clone() };
                    // Supervise the run: run() persists terminal state itself,
                    // but if the task panics that never happens — the
                    // supervisor catches the JoinError and marks the session
                    // error so it can't stay stuck in `working`.
                    tokio::spawn(async move {
                        let run_iii = bg_iii.clone();
                        let inner = tokio::spawn(codex::run(run_iii, cfg, started));
                        match inner.await {
                            Ok(res) => {
                                if res.get("is_error").and_then(Value::as_bool) == Some(true) {
                                    mark_error(&bg_iii, &bg_id).await;
                                }
                            }
                            Err(e) => {
                                tracing::error!(session_id = %bg_id, error = %e, "codex::start task panicked");
                                mark_error(&bg_iii, &bg_id).await;
                            }
                        }
                    });
                    Ok::<Value, Error>(json!({ "session_id": session_id, "started": true }))
                }
            })
            .request_format(schema_value::<RunRequest>())
            .response_format(json!({
                "type": "object",
                "properties": { "session_id": { "type": "string" }, "started": { "type": "boolean" } },
            }))
            .description(
                "Start a Codex turn and return immediately; observe codex::on-agent-event (or \
                 codex::on-raw-event) with args { session_id } for progress and turn_end, or \
                 poll codex::status.",
            )
            .metadata(json!({ "needs_human": true })),
        );
    }

    // codex::stop — interrupt a live run.
    iii.register_function(
        "codex::stop",
        RegisterFunction::new_async(move |req: SessionIdRequest| async move {
            let stopped = codex::stop(&req.session_id).await;
            Ok::<Value, Error>(json!({
                "session_id": req.session_id,
                "stopped": stopped,
                "reason": if stopped { Value::Null } else { json!("no live run") },
            }))
        })
        .request_format(schema_value::<SessionIdRequest>())
        .response_format(json!({
            "type": "object",
            "properties": {
                "session_id": { "type": "string" },
                "stopped": { "type": "boolean" },
                "reason": { "type": "string" },
            },
        }))
        .description("Interrupt a live Codex run for a session."),
    );

    // codex::status — point-in-time session view.
    {
        let iii_h = iii.clone();
        iii.register_function(
            "codex::status",
            RegisterFunction::new_async(move |req: SessionIdRequest| {
                let iii_h = iii_h.clone();
                async move {
                    let record = load_session(&iii_h, &req.session_id).await.ok().flatten();
                    let live = codex::is_live(&req.session_id).await;
                    Ok::<Value, Error>(json!({
                        "session_id": req.session_id,
                        "live": live,
                        "record": record,
                    }))
                }
            })
            .request_format(schema_value::<SessionIdRequest>())
            .response_format(json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "live": { "type": "boolean" },
                    "record": { "type": ["object", "null"] },
                },
            }))
            .description("Check the status of one Codex session."),
        );
    }

    // codex::sessions::list — every session this worker has run.
    {
        let iii_h = iii.clone();
        iii.register_function(
            "codex::sessions::list",
            RegisterFunction::new_async(move |_req: Value| {
                let iii_h = iii_h.clone();
                async move {
                    let sessions = list_sessions(&iii_h).await.unwrap_or_default();
                    Ok::<Value, Error>(json!({ "sessions": sessions }))
                }
            })
            .request_format(json!({ "type": "object", "properties": {} }))
            .response_format(json!({
                "type": "object",
                "properties": { "sessions": { "type": "array", "items": { "type": "object" } } },
            }))
            .description("List every Codex session this worker has run."),
        );
    }
}
