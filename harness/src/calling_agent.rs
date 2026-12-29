//! The agent whose call is being answered, and what it could call itself. What
//! the harness read for the person goes into an answer to an agent only when
//! that agent could have read it.

use serde_json::Value;

use crate::clients::engine::SESSION_STAMP;
use crate::deps::Deps;
use crate::functions::observe;
use crate::policy::CompiledPolicy;

pub(crate) struct CallingAgent {
    session_id: String,
    policy: CompiledPolicy,
}

impl CallingAgent {
    /// None for any other caller, the person's console among them.
    pub(crate) async fn now(deps: &Deps) -> Option<Self> {
        let metadata = iii_sdk::current_invocation()?.metadata?;
        let session_id = metadata.get(SESSION_STAMP)?.as_str().unwrap_or_default();
        Some(Self::of(deps, session_id).await)
    }

    /// The agent of this session.
    pub(crate) async fn of(deps: &Deps, session_id: &str) -> Self {
        let timeout_ms = deps.cfg().await.session_timeout_ms;
        let record = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await;
        // One whose turn can't be read may call nothing.
        let record = record.ok().flatten();
        let functions = record.as_ref().and_then(|r| r.options.functions.as_ref());
        Self {
            session_id: session_id.to_string(),
            policy: CompiledPolicy::from(functions),
        }
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Whether it could make this call now without asking a person.
    pub(crate) async fn could_call(
        &self,
        deps: &Deps,
        function_id: &str,
        arguments: &Value,
    ) -> bool {
        observe::could_call_unattended(deps, &self.policy, function_id, &self.session_id, arguments)
            .await
    }
}
