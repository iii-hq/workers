//! `harness::limits::*`: what another harness's worker asks before its agent
//! runs a shell command, and what the person's client reads and forgets of a
//! conversation's "always".

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::shell::{self, Call, Reading};
use super::{allowed_here, always, forget, own_records};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observe::{agents_never_call, is_harness_control};
use crate::policy::{CompiledPolicy, Verdict};
use crate::types::turn::FunctionPolicy;

pub const CHECK_ID: &str = "harness::limits::check";
pub const GET_ID: &str = "harness::limits::get";
pub const FORGET_ID: &str = "harness::limits::forget";

pub const CHECK_DESC: &str = "Internal: the worker of another harness asks what a shell command of its agent \
may do with iii in a conversation with limits (its turns carry `limited: true`). `calls_iii: false`: the \
command does nothing with iii that can be read, and the agent's own permission rules judge it. Else \
`allow` runs it, `ask` shows the person the command, `deny` refuses it with `reason` for the agent. A \
conversation without limits is refused as `not_limited`.";
pub const GET_DESC: &str = "Whether a conversation has limits (a function policy that asks the person), and \
the functions the person always allows in it.";
pub const FORGET_DESC: &str = "Forget what the person always allows in a conversation: every one of those \
functions is asked about again. For the person's clients: an agent's call is refused.";

/// The namespace the command line calls in without `-n`, whatever this
/// harness's own is.
const COMMAND_LINE_NAMESPACE: &str = "default";

const HOW_TO_CALL: &str = "Write one `iii call` as the whole command: `iii call <function::id> --json '{…}'`, \
the values in single quotes, with no pipe, `&&`, redirect, variable, other command or path to iii around it. \
Make one command of each call.";
const OTHER_WAY: &str = "It uses the iii command line for something other than one plain call.";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CheckRequest {
    pub session_id: String,
    /// The whole command, as the agent wrote it.
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResponse {
    /// `false`: not for these limits to judge.
    pub calls_iii: bool,
    pub decision: Decision,
    /// The function a plain call names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// Its namespace, when that is not the engine's `default` one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Why, for the agent (`deny`) or the person (`ask`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl CheckResponse {
    fn new(decision: Decision, reason: Option<String>) -> Self {
        Self {
            calls_iii: true,
            decision,
            function_id: None,
            namespace: None,
            reason,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GetResponse {
    /// The conversation's policy asks the person.
    pub limited: bool,
    /// The functions the person always allows in it, as a card names them.
    pub always: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForgetResponse {
    /// How many were forgotten.
    pub forgotten: usize,
}

pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let session_id = &req.session_id;
    let Some(policy) = policy_of(deps, session_id).await? else {
        return Err(HarnessError::rejected(
            "not_limited",
            format!(
                "conversation `{session_id}` has no limits: the agent's own rules are all there is"
            ),
            serde_json::json!({ "session_id": session_id }),
        ));
    };
    let answer = match shell::read(&req.command) {
        Reading::Elsewhere => CheckResponse {
            calls_iii: false,
            ..CheckResponse::new(Decision::Ask, None)
        },
        Reading::Help => CheckResponse::new(Decision::Allow, None),
        Reading::Tangled => CheckResponse::new(Decision::Deny, Some(HOW_TO_CALL.into())),
        Reading::Other => {
            let ids = shell::named(&req.command);
            match ids.iter().find(|id| agents_never_call(id)) {
                Some(id) => CheckResponse::new(Decision::Deny, Some(never(id))),
                None => CheckResponse::new(Decision::Ask, Some(OTHER_WAY.into())),
            }
        }
        Reading::Call(call) => {
            let always = always(deps, session_id).await.unwrap_or_else(|error| {
                tracing::warn!(session_id, %error, "could not read what a conversation always allows; the person is asked");
                Vec::new()
            });
            let (decision, reason) = judge(&policy, &call, &always);
            CheckResponse {
                function_id: Some(call.function_id),
                namespace: call.namespace.filter(|ns| ns != COMMAND_LINE_NAMESPACE),
                ..CheckResponse::new(decision, reason)
            }
        }
    };
    Ok(answer)
}

pub async fn get(deps: &Deps, req: SessionRequest) -> Result<GetResponse, HarnessError> {
    Ok(GetResponse {
        limited: policy_of(deps, &req.session_id).await?.is_some(),
        always: always(deps, &req.session_id).await?,
    })
}

pub async fn forget_all(deps: &Deps, req: SessionRequest) -> Result<ForgetResponse, HarnessError> {
    let forgotten = always(deps, &req.session_id).await?.len();
    if forgotten > 0 {
        forget(deps, &req.session_id).await?;
    }
    Ok(ForgetResponse { forgotten })
}

/// The policy a conversation has now, when it asks: this harness's own, or
/// another's.
pub(crate) async fn policy_of(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<FunctionPolicy>, HarnessError> {
    if let Some(record) = crate::functions::ext_turn::get_record(deps, session_id).await? {
        return Ok(record.limits);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let policy = turn.and_then(|turn| turn.options.functions);
    Ok(policy.filter(FunctionPolicy::asks))
}

fn never(function_id: &str) -> String {
    format!("Agents never call {function_id}: that is for the person's own screen.")
}

fn judge(policy: &FunctionPolicy, call: &Call, always: &[String]) -> (Decision, Option<String>) {
    let id = call.function_id.as_str();
    let namespace = call.namespace.as_deref().unwrap_or(COMMAND_LINE_NAMESPACE);
    if agents_never_call(id) {
        return (Decision::Deny, Some(never(id)));
    }
    if let Some(reason) = own_records(id, &call.given) {
        return (Decision::Deny, Some(reason.into()));
    }
    let verdict = match CompiledPolicy::from(Some(policy)).verdict(namespace, id) {
        // From a shell these reach the harness as the person's own: a
        // sub-agent or a message without this conversation's limits.
        Verdict::Run | Verdict::Ask { .. } if is_harness_control(id) => Verdict::Ask { each: true },
        verdict => verdict,
    };
    match verdict {
        Verdict::Run => (Decision::Allow, None),
        Verdict::Ask { each } if allowed_here(each, always, id, namespace) => {
            (Decision::Allow, None)
        }
        Verdict::Ask { .. } => (Decision::Ask, None),
        Verdict::Refuse => {
            let reason = format!(
                "{id} is not allowed in this conversation. Tell the person if you need it; do not look for another way."
            );
            (Decision::Deny, Some(reason))
        }
    }
}
