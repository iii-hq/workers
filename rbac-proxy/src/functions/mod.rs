//! Function registrations against the engine over the **control connection**.
//!
//! `rbac-proxy` is a pure boundary: it registers exactly one public function
//! ([`status`]) for health probes. The internal config-reload handler
//! (`rbac-proxy::on-config-change`) is registered separately in
//! [`crate::configuration`] (off this public catalog), mirroring
//! approval-gate / context-manager. A proxy started with an instance name
//! registers them under `rbac-proxy::<instance>::` ([`crate::instance`]).

pub mod end_sessions;
pub mod status;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::json;

use crate::instance::FunctionIds;
use crate::server::ProxyState;
use end_sessions::{
    END_SESSIONS_DESC, EndSessionsInput, EndSessionsOutput, is_digest, is_in_default, may_end,
};
use status::{STATUS_DESC, STATUS_ID, StatusInput, StatusOutput};

/// Register every public `rbac-proxy::*` function under this instance's
/// `ids`. Called once from `main` after the control connection and the proxy
/// state are built.
pub fn register_all(iii: &Arc<IIIClient>, state: &ProxyState, ids: &FunctionIds) {
    let state = state.clone();
    iii.register_function(
        ids.status.clone(),
        RegisterFunction::new_async(move |_: StatusInput| {
            let state = state.clone();
            async move {
                let cfg = state.config.read().await.clone();
                let (host, port) = state.bound.read().await.clone();
                Ok::<StatusOutput, Error>(status::status_output(
                    &cfg,
                    host,
                    port,
                    state.active.load(Ordering::Relaxed),
                ))
            }
        })
        .description(STATUS_DESC),
    );
    tracing::info!("registered {}", ids.status);
}

/// Off the public catalog, like the configuration handler: only the worker that
/// keeps the keys calls it. Registered once the proxy knows that it is the only
/// one under these ids.
pub fn register_end_sessions(iii: &Arc<IIIClient>, state: &ProxyState, ids: &FunctionIds) {
    let state = state.clone();
    iii.register_function(
        ids.end_sessions.clone(),
        RegisterFunction::new_async(move |input: EndSessionsInput| {
            let state = state.clone();
            // Read in the handler's own task, before anything is awaited.
            let call = iii_sdk::current_invocation();
            async move {
                let cfg = state.config.read().await.clone();
                if !may_end(cfg.rbac.sessions_ended_by.as_deref(), call.as_ref()) {
                    return Err(Error::Remote {
                        code: "FORBIDDEN".into(),
                        message: "only the worker named by rbac.sessions_ended_by may end sessions"
                            .into(),
                        stacktrace: None,
                    });
                }
                // Names are per namespace.
                match is_in_default(&state.iii, call.as_ref()).await {
                    Some(true) => {}
                    Some(false) => {
                        return Err(Error::Remote {
                            code: "FORBIDDEN".into(),
                            message: "only a worker of the default namespace may end sessions"
                                .into(),
                            stacktrace: None,
                        });
                    }
                    None => {
                        return Err(Error::Remote {
                            code: "CALLER_NOT_VERIFIED".into(),
                            message: "the engine gave no list of its workers, so the caller could \
                                      not be checked and no session was ended; call again"
                                .into(),
                            stacktrace: None,
                        });
                    }
                }
                if !is_digest(&input.key_digest) {
                    return Err(Error::Remote {
                        code: "INVALID_KEY_DIGEST".into(),
                        message: "key_digest is the SHA-256 of the key, 64 lowercase hex digits"
                            .into(),
                        stacktrace: None,
                    });
                }
                let (ended, still_closing) = state.sessions.end(&input.key_digest).await;
                tracing::info!(ended, still_closing, "sessions ended on request");
                Ok(EndSessionsOutput {
                    ended,
                    still_closing,
                })
            }
        })
        .description(END_SESSIONS_DESC)
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
}

// ---------------------------------------------------------------------------
// Wire-surface catalog — golden-tested in tests/schemas.rs. Keep in lockstep
// with register_all (the one public function).
// ---------------------------------------------------------------------------

/// One function's complete agent-facing wire surface.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Schema generation MUST mirror iii-sdk's internal generator
/// (`SchemaSettings::draft07()`), so a catalog snapshot equals what
/// registration emits.
fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full public wire-surface catalog, in registration order, under the
/// ids of a proxy started without an instance name (an instance registers
/// the same descriptions and schemas under its own ids).
pub fn catalog() -> Vec<FunctionSpec> {
    vec![spec::<StatusInput, StatusOutput>(STATUS_ID, STATUS_DESC)]
}
