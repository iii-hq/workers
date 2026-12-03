//! Guest requests use this worker's bus authority. Keep operator credentials
//! and private state out of that delegation, including fire-and-forget calls
//! and observers. This is a host-bridge restriction, not an engine-wide
//! sandbox or ACL.

/// The secrets worker's metadata reads (masked hints, fingerprints, never a
/// value). The rest grant access, resolve a value or change a credential.
const SECRETS_READS: &[&str] = &[
    "secrets::list",
    "secrets::get",
    "secrets::status",
    "secrets::detect",
];

fn validate_function(function_id: &str) -> Result<(), String> {
    // Match the harness agent-call boundary. Scope guards on private state do
    // not authenticate the caller, and `internal` metadata is not authorization.
    //
    // `engine::observers::dispose` is here because every guest shares this
    // worker's one connection, and the engine lets the connection that
    // created an observer dispose it: through a raw call, one tenant could
    // remove another's observers, or this worker's own. A guest disposes its
    // own observers through the handle `iii.observe` returned.
    if function_id == "state::claim-namespace"
        || function_id == "engine::observers::dispose"
        || (function_id.starts_with("secrets::") && !SECRETS_READS.contains(&function_id))
        // Another harness's turn controls and the calls its worker makes back:
        // a guest must not drive an agent that runs with its own permissions.
        || ["::harness::turn", "::harness::cancel", "::harness::answer"]
            .iter()
            .any(|suffix| function_id.ends_with(suffix))
        || function_id == "harness::turn::report"
        || function_id == "harness::ask::open"
        || [
            "harness::state::",
            "provider::openai-codex::login::",
            "provider::openai-codex::auth::",
            "provider-openai-codex::state::",
            "mcp-client::",
            // `acp-client::agents::probe` starts processes.
            "acp-client::",
        ]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
    {
        return Err(format!(
            "operator-only function `{function_id}` is not available through code-runner"
        ));
    }
    Ok(())
}

/// Vet a guest observer. Observing an operator-only function would hand its
/// inputs and outputs to a target the guest chose; targeting one would run
/// it with every call the guest's source makes.
pub(crate) fn validate_observe(source: &str, target: &str) -> Result<(), String> {
    validate_function(source)?;
    validate_function(target)
}

pub(crate) fn validate_call(function_id: &str) -> Result<(), String> {
    validate_function(function_id)
}
