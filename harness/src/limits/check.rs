//! `harness::limits::*`: what another harness's worker asks before its agent
//! runs a shell command, the "always" the person chose on its card, and what
//! the person's client reads and forgets of those.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::judged::{Called, Judged, OTHER_WAY, UNNAMED, carried, itself, judged, links_a_card};
use super::shell::{self, COMMAND_LINE_NAMESPACE, Call, Reading};
use super::{always, always_here, forget, keep_always, never, never_called};
use crate::call_card::function_name;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::policy::CompiledPolicy;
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

const HOW_TO_CALL: &str = "Write one `iii call` as the whole command: `iii call <function::id> --json '{…}'`, \
the values in single quotes, with no pipe, `&&`, redirect, variable, other command or path to iii around it. \
Make one command of each call.";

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
        Reading::Other | Reading::Unnamed
            if shell::named(&req.command).iter().any(|id| of_one(id)) =>
        {
            CheckResponse::new(Decision::Deny, Some(HOW_TO_CALL.into()))
        }
        Reading::Other => {
            let ids = shell::named(&req.command);
            let refused = |id: &String| match never_called(id) {
                true => Some(never(id)),
                false => links_a_card(id),
            };
            match ids.iter().find_map(refused) {
                Some(reason) => CheckResponse::new(Decision::Deny, Some(reason)),
                None => CheckResponse::new(Decision::Ask, Some(OTHER_WAY.into())),
            }
        }
        Reading::Unnamed => CheckResponse::new(Decision::Ask, Some(UNNAMED.into())),
        Reading::Call(call) => {
            let always = always(deps, session_id).await.unwrap_or_else(|error| {
                tracing::warn!(session_id, %error, "could not read what a conversation always allows; the person is asked");
                Vec::new()
            });
            let judged = match judge(&policy, &call, &always) {
                Judged::Refused(reason) => Judged::Refused(reason),
                judged => anothers(&call, session_id).map_or(judged, Judged::Refused),
            };
            let mut answer = match judged {
                Judged::Runs => CheckResponse::new(Decision::Allow, None),
                Judged::Refused(reason) => CheckResponse::new(Decision::Deny, Some(reason)),
                Judged::Asks(asks) => CheckResponse {
                    choice: (!asks.each).then(|| always_here(&name_of(&call)).choice()),
                    ..CheckResponse::new(Decision::Ask, super::plainly(&name_of(&call), &asks))
                },
            };
            answer.namespace = call.elsewhere().map(str::to_string);
            answer.function_id = Some(call.function_id);
            answer
        }
    };
    Ok(answer)
}

/// Keep the person's "always" for a function of the kind [`check`] offers it
/// for: judged again here, by the policy the conversation has now.
pub async fn allow_always(deps: &Deps, req: AlwaysRequest) -> Result<GetResponse, HarnessError> {
    let policy = limits_of(deps, &req.session_id).await?;
    let id = &req.function_id;
    let namespace = req.namespace.as_deref().unwrap_or(COMMAND_LINE_NAMESPACE);
    match itself(
        &CompiledPolicy::from(Some(&policy)),
        id,
        namespace,
        &[],
        true,
    ) {
        Ok(asks) if !asks.itself => {}
        Ok(asks) if !asks.each => {
            keep_always(deps, &req.session_id, &function_name(id, namespace)).await?;
        }
        _ => {
            return Err(HarnessError::rejected(
                "asked_every_time",
                format!("`{id}` is not one the person can always allow in this conversation"),
                serde_json::json!({ "function_id": id }),
            ));
        }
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

/// What a conversation may call now, asking or not: `None` when nothing says
/// so, as for one another harness runs without limits.
pub(crate) async fn functions_now(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<Option<FunctionPolicy>>, HarnessError> {
    if let Some(record) = crate::functions::ext_turn::get_record(deps, session_id).await? {
        return Ok(record.limits.map(Some));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    Ok(turn.map(|turn| turn.options.functions))
}

/// Whether `function_id` is about the conversation its caller says it is: the
/// guide of the widgets is the same for all.
fn of_one(function_id: &str) -> bool {
    match super::function_of("cockpit::", function_id) {
        Some("open") => true,
        Some(function) => function
            .strip_prefix("widgets::")
            .is_some_and(|function| function != "guide"),
        None => false,
    }
}

/// Why a call typed in a shell of the conversation `session_id` doesn't run, when
/// it says that it is another's, or has another call say whose it is. Its function
/// gets the agent's word alone; here it is known who asks.
fn anothers(call: &Call, session_id: &str) -> Option<String> {
    let id = &call.function_id;
    if !of_one(id) {
        let payload = call.payload();
        let id = carried(called(call, &payload), of_one)?;
        return Some(format!(
            "{id} was not called: a call inside another doesn't say which conversation makes it. Make it a \
             command of its own, with `\"session_id\": \"{session_id}\"` in its payload."
        ));
    }
    let said = call.payload()["session_id"].take();
    (said != session_id).then(|| {
        format!(
            "{id} was not called: in a command it has to say which conversation makes it, and yours is \
             {session_id}. Put `\"session_id\": \"{session_id}\"` in its payload."
        )
    })
}

fn name_of(call: &Call) -> String {
    function_name(&call.function_id, call.namespace())
}

fn called<'a>(call: &'a Call, payload: &'a serde_json::Value) -> Called<'a> {
    Called {
        function_id: &call.function_id,
        namespace: call.namespace(),
        payload,
    }
}

fn judge(policy: &FunctionPolicy, call: &Call, always: &[String]) -> Judged {
    let payload = call.payload();
    let policy = CompiledPolicy::from(Some(policy));
    judged(&policy, called(call, &payload), always, true)
}
