//! `harness::limits::*`: what another harness's worker asks before its agent
//! runs a shell command, the "always" the person chose on its card, and what
//! the person's client reads and forgets of those.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::shell::{self, Call, Reading};
use super::{allowed_here, always, always_here, forget, keep_always, own_records};
use crate::call_card::function_name;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observe::{agents_never_call, is_harness_control};
use crate::policy::{CompiledPolicy, Verdict};
use crate::types::turn::FunctionPolicy;

pub const CHECK_ID: &str = "harness::limits::check";
pub const GET_ID: &str = "harness::limits::get";
pub const FORGET_ID: &str = "harness::limits::forget";
pub const ALWAYS_ID: &str = "harness::limits::always";

pub const CHECK_DESC: &str = "Internal: the worker of another harness asks what a shell command of its agent \
may do with iii in a conversation with limits (its turns carry `limited: true`). `calls_iii: false`: the \
command does nothing with iii that can be read, and the agent's own permission rules judge it. Else \
`allow` runs it, `ask` shows the person the command, `deny` refuses it with `reason` for the agent. A \
conversation without limits is refused as `not_limited`.";
pub const GET_DESC: &str = "Whether a conversation has limits (a function policy that asks the person), and \
the functions the person always allows in it.";
pub const FORGET_DESC: &str = "Forget what the person always allows in a conversation: every one of those \
functions is asked about again. For the person's clients: an agent's call is refused.";

pub const ALWAYS_DESC: &str = "Internal: the worker of another harness hands over the person's \"always\" on the card \
of a command `harness::limits::check` answered with a `choice`: that function runs by itself in this \
conversation from now on. Refused (`asked_every_time`) for one without that choice.";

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
    /// With `ask`: the choice the card may offer beside this once and no
    /// (`choices[]` of a permission card). The person's yes to it goes to
    /// `harness::limits::always`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<serde_json::Value>,
}

impl CheckResponse {
    fn new(decision: Decision, reason: Option<String>) -> Self {
        Self {
            calls_iii: true,
            decision,
            function_id: None,
            namespace: None,
            reason,
            choice: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AlwaysRequest {
    pub session_id: String,
    /// As `harness::limits::check` answered them.
    pub function_id: String,
    #[serde(default)]
    pub namespace: Option<String>,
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

/// The conversation's policy, or `not_limited`.
async fn limits_of(deps: &Deps, session_id: &str) -> Result<FunctionPolicy, HarnessError> {
    policy_of(deps, session_id).await?.ok_or_else(|| {
        HarnessError::rejected(
            "not_limited",
            format!(
                "conversation `{session_id}` has no limits: the agent's own rules are all there is"
            ),
            serde_json::json!({ "session_id": session_id }),
        )
    })
}

pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let session_id = &req.session_id;
    let policy = limits_of(deps, session_id).await?;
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
            let judged = judge(&policy, &call, &always);
            CheckResponse {
                choice: (judged.decision == Decision::Ask && !judged.each)
                    .then(|| always_here(&name_of(&call)).choice()),
                function_id: Some(call.function_id),
                namespace: call.namespace.filter(|ns| ns != COMMAND_LINE_NAMESPACE),
                ..CheckResponse::new(judged.decision, judged.reason)
            }
        }
    };
    Ok(answer)
}

/// Keep the person's "always" for a function of the kind [`check`] offers it
/// for: judged again here, by the policy the conversation has now.
pub async fn allow_always(deps: &Deps, req: AlwaysRequest) -> Result<GetResponse, HarnessError> {
    let policy = limits_of(deps, &req.session_id).await?;
    let call = Call {
        function_id: req.function_id,
        namespace: req.namespace,
        given: Vec::new(),
    };
    let judged = judge(&policy, &call, &[]);
    if judged.decision == Decision::Deny || judged.each {
        return Err(HarnessError::rejected(
            "asked_every_time",
            format!(
                "`{}` is not one the person can always allow in this conversation",
                call.function_id
            ),
            serde_json::json!({ "function_id": call.function_id }),
        ));
    }
    if judged.decision == Decision::Ask {
        keep_always(deps, &req.session_id, &name_of(&call)).await?;
    }
    let session_id = req.session_id;
    get(deps, SessionRequest { session_id }).await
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

fn namespace_of(call: &Call) -> &str {
    call.namespace.as_deref().unwrap_or(COMMAND_LINE_NAMESPACE)
}

fn name_of(call: &Call) -> String {
    function_name(&call.function_id, namespace_of(call))
}

struct Judged {
    decision: Decision,
    reason: Option<String>,
    /// Asked about every time, whatever the person said before.
    each: bool,
}

fn judge(policy: &FunctionPolicy, call: &Call, always: &[String]) -> Judged {
    let judged = |decision, reason, each| Judged {
        decision,
        reason,
        each,
    };
    let id = call.function_id.as_str();
    let namespace = namespace_of(call);
    if agents_never_call(id) {
        return judged(Decision::Deny, Some(never(id)), false);
    }
    if let Some(reason) = own_records(id, &call.given) {
        return judged(Decision::Deny, Some(reason.into()), false);
    }
    let verdict = match CompiledPolicy::from(Some(policy)).verdict(namespace, id) {
        // From a shell these reach the harness as the person's own: a
        // sub-agent or a message without this conversation's limits.
        Verdict::Run | Verdict::Ask { .. } if is_harness_control(id) => Verdict::Ask { each: true },
        verdict => verdict,
    };
    match verdict {
        Verdict::Run => judged(Decision::Allow, None, false),
        Verdict::Ask { each } if allowed_here(each, always, id, namespace) => {
            judged(Decision::Allow, None, false)
        }
        Verdict::Ask { each } => judged(Decision::Ask, None, each),
        Verdict::Refuse => {
            let reason = format!(
                "{id} is not allowed in this conversation. Tell the person if you need it; do not look for another way."
            );
            judged(Decision::Deny, Some(reason), false)
        }
    }
}
