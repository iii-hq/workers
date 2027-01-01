//! `harness::outside::*` — a call made for a conversation while no turn makes
//! it: a widget its agent wrote reads, or the person touches a button of one.
//!
//! The rules are the ones of the agent's own calls, asked the same way: the
//! policy of the conversation's last turn, its limits and what the person always
//! allows in it, the approval gate and the other hooks. Two things differ from a
//! turn. A call the person has to allow is not held, since nothing would settle
//! it: [`call`] answers `asks` with an id, good for that very call, once, for
//! [`GOOD_FOR`]. And the session's lock is not taken: a running tool does not
//! keep a button waiting, nor a slow button the turn. A deletion of the
//! conversation still waits for the call (`delete_session_tree::begin_dispatch`).
//!
//! The person's yes comes from their own app to [`answer`], never as the word of
//! the worker that asked for the call: that one is refused there. The call is
//! judged again as it runs, so a `deny` written meanwhile wins over the yes.
//!
//! What is observed for a conversation outside its turns is [`feed`]'s.

pub mod feed;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::function_call::outside_scope;
use super::harnesses::{III, session_harness};
use super::observe::{self, CallerModel, Verdict};
use crate::ask_store::RelayCaller;
use crate::bindings::SourceSpec;
use crate::call::ResultData;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::hooks::runner::{PostCallOutcome, PreCallOutcome};
use crate::limits::{self, OutsideTurn};
use crate::policy::CompiledPolicy;
use crate::private_form::{Reader, clean_text, for_the_log};
use crate::stack::boxed;
use crate::subscriptions::hears_others_calls;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{FunctionPolicy, TurnRecord};

pub const CALL_ID: &str = "harness::outside::call";
pub const JUDGE_ID: &str = "harness::outside::judge";
pub const ASKED_ID: &str = "harness::outside::asked";
pub const ANSWER_ID: &str = "harness::outside::answer";

pub const CALL_DESC: &str = "Internal: a worker calls a function for a conversation while no turn does (a \
widget the agent wrote), by the rules of the agent's own calls. `outcome` says what came of it: `done` with \
`value`, `failed`, `refused` with a `code`, or `asks`: the person has to allow this very call. Their app then \
reads it with `harness::outside::asked` and answers with `harness::outside::answer`, and the same call goes \
again with `yes: <ask_id>`.";
pub const JUDGE_DESC: &str = "Internal: what the rules of a conversation say of a call made while no turn makes \
it, or of its agent's own harness::observe of a function (`observe: true`), without making it or asking anybody.";
pub const ASKED_DESC: &str = "Internal: the call that waits for the person's yes, as their app shows it: \
the function and what it is given, by the harness's own word.";
pub const ANSWER_DESC: &str = "Internal: the person's answer, from their own app, to a call `harness::outside::call` \
asks about. The worker that asked for the call is refused.";

/// How long a call waits for the person's yes, and the yes for its call.
const GOOD_FOR: Duration = Duration::from_secs(5 * 60);
/// The calls of one conversation that wait at once. One more takes the place of
/// the oldest.
const WAITING: usize = 8;
const LONGEST_BY: usize = 200;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CallRequest {
    pub session_id: String,
    /// What makes the call, by one name for one thing at one version
    /// (`widget:<id>@<version>`). A yes is good for the name that asked only.
    pub by: String,
    pub function_id: String,
    #[serde(default)]
    pub arguments: Value,
    /// Somebody is there to ask. Without it, what would be asked about is
    /// refused as `would_ask`.
    #[serde(default)]
    pub may_ask: bool,
    /// The `ask_id` of this very call, once the person said yes to it.
    #[serde(default)]
    pub yes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Failed,
    Refused,
    Asks,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallResponse {
    pub outcome: Outcome,
    /// `done`: what the function answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `refused`: `no_conversation`, `another_harness`, `side_chat`, `no_turn`,
    /// `not_allowed`, `would_ask`, `gate_away`, `yes_gone`. `failed`: the
    /// function's own, when it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// `refused` and `failed`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `asks`: what `harness::outside::asked` and `answer` take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_id: Option<String>,
    /// `asks`: until when, in epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<i64>,
    /// How long the function took, when it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

impl CallResponse {
    fn of(outcome: Outcome) -> Self {
        Self {
            outcome,
            value: None,
            code: None,
            message: None,
            ask_id: None,
            expires_ms: None,
            duration_ms: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct JudgeRequest {
    pub session_id: String,
    pub function_id: String,
    /// What the call is given, or the `args` of what is observed.
    #[serde(default)]
    pub arguments: Value,
    /// Judge observing the function, not calling it.
    #[serde(default)]
    pub observe: bool,
    /// The filters of what is observed.
    #[serde(default)]
    pub filters: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JudgeResponse {
    pub decision: Decision,
    /// `deny`: the codes of `harness::outside::call`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AskedRequest {
    pub ask_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AskedResponse {
    /// `false`: answered with no, used, too old, or never asked.
    pub waiting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// What makes the call, as its worker named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<i64>,
    /// The permission object of a card: the function and what it is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AnswerRequest {
    pub ask_id: String,
    /// The person's yes, for this call and this once.
    pub allow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnswerResponse {
    /// `false`: nothing waits for it any more.
    pub kept: bool,
}

/// The calls that wait for the person, and the yeses that wait for their call.
/// In memory alone: they end by themselves, and with this process.
#[derive(Clone, Default)]
pub struct Asks(Arc<Mutex<HashMap<String, Asked>>>);

struct Asked {
    call: This,
    card: Map<String, Value>,
    /// The connection that asked for the call.
    asker: Option<String>,
    until: Instant,
    expires_ms: i64,
    allowed: bool,
}

/// One very call: a yes is good for nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
struct This {
    session_id: String,
    by: String,
    function_id: String,
    namespace: String,
    arguments: String,
}

impl This {
    fn new(req: &CallRequest, namespace: &str) -> Self {
        let arguments = Sha256::digest(req.arguments.to_string());
        Self {
            session_id: req.session_id.clone(),
            by: req.by.clone(),
            function_id: req.function_id.clone(),
            namespace: namespace.to_string(),
            arguments: format!("{arguments:x}"),
        }
    }
}

impl Asks {
    fn waiting(&self) -> MutexGuard<'_, HashMap<String, Asked>> {
        let mut waiting = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        waiting.retain(|_, asked| asked.until > now);
        waiting
    }

    fn ask(&self, call: This, card: Map<String, Value>, asker: Option<String>) -> (String, i64) {
        let mut waiting = self.waiting();
        // The same call asked again is the same question.
        let same = waiting
            .iter()
            .find(|(_, asked)| asked.call == call && !asked.allowed);
        if let Some((id, asked)) = same {
            return (id.clone(), asked.expires_ms);
        }
        let mut own: Vec<_> = waiting
            .iter()
            .filter(|(_, asked)| asked.call.session_id == call.session_id)
            .map(|(id, asked)| (asked.until, id.clone()))
            .collect();
        own.sort();
        let over = (own.len() + 1).saturating_sub(WAITING);
        for (_, id) in own.into_iter().take(over) {
            waiting.remove(&id);
        }
        let id = format!("oa_{}", uuid::Uuid::new_v4().simple());
        let expires_ms = AgentMessage::now_ms() + GOOD_FOR.as_millis() as i64;
        let asked = Asked {
            call,
            card,
            asker,
            until: Instant::now() + GOOD_FOR,
            expires_ms,
            allowed: false,
        };
        waiting.insert(id.clone(), asked);
        (id, expires_ms)
    }

    /// Whether the person said yes to `call` under `id`. It says so once.
    fn take(&self, id: &str, call: &This) -> bool {
        let mut waiting = self.waiting();
        let said = waiting
            .get(id)
            .is_some_and(|asked| asked.allowed && asked.call == *call);
        said && waiting.remove(id).is_some()
    }
}

/// Why a call does not run: a code for the app, words for the agent.
struct No(&'static str, String);

impl No {
    fn new(code: &'static str, why: impl Into<String>) -> Self {
        Self(code, why.into())
    }
}

/// The record of the conversation's last turn, when this harness runs it.
async fn record_of(deps: &Deps, session_id: &str) -> Result<Result<TurnRecord, No>, HarnessError> {
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    let Some(stored) = deps.session().await.stored(session_id).await? else {
        return Ok(Err(No::new(
            "no_conversation",
            "This conversation is not here any more.",
        )));
    };
    let harness = session_harness(stored.harness.as_deref(), Some(&stored.metadata));
    if harness != III {
        return Ok(Err(No::new(
            "another_harness",
            format!("This conversation runs in {harness}, whose rules iii can't ask about a call."),
        )));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(record) = crate::state::get_turn(&deps.iii, session_id, timeout).await? else {
        return Ok(Err(No::new(
            "no_turn",
            "This conversation has not run yet, so nothing says what it may do.",
        )));
    };
    // Its own judge is asked beside what the person says, in a turn.
    let consults = crate::side_chat::consult::of_turn(deps, &record).await?;
    if consults.is_some() || stored.metadata.contains_key(crate::side_chat::SIDE_CHAT_OF) {
        return Ok(Err(No::new(
            "side_chat",
            "Nothing is called for a side chat outside its turns.",
        )));
    }
    Ok(Ok(record))
}

/// Whether the call runs by itself (`true`) or the person has to allow it.
async fn judged(
    deps: &Deps,
    record: &TurnRecord,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
) -> Result<bool, No> {
    // They act on a turn, or answer for one.
    if observe::is_harness_control(function_id) || function_id.starts_with("harness::") {
        return Err(No::new(
            "not_allowed",
            format!("{function_id} is for the agent to call, in a turn."),
        ));
    }
    ruled(deps, record, function_id, namespace, arguments, true).await
}

/// What the lists, the limits and the gate say of a call, as [`judged`] answers.
async fn ruled(
    deps: &Deps,
    record: &TurnRecord,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
    from_outside: bool,
) -> Result<bool, No> {
    let ruled = limits::outside_turn(
        deps,
        record,
        function_id,
        namespace,
        arguments,
        from_outside,
    )
    .await;
    let runs = match ruled {
        OutsideTurn::Refused(reason) => return Err(No::new("not_allowed", reason)),
        OutsideTurn::Runs => true,
        OutsideTurn::Asks => false,
    };
    let limited = (record.options.functions.as_ref()).is_some_and(FunctionPolicy::asks);
    let session_id = &record.session_id;
    let (namespace, arguments) = (Some(namespace), Some(arguments));
    let verdict =
        observe::approval_verdict(deps, function_id, namespace, session_id, arguments, limited)
            .await;
    match verdict {
        Ok(Verdict::Allow) => Ok(runs),
        Ok(Verdict::Withheld { verdict, .. }) if verdict == "needs_approval" => Ok(false),
        Ok(Verdict::Withheld { reason, .. }) => Err(No::new(
            "not_allowed",
            for_widgets(deps, record, reason).await,
        )),
        Err(problem) => Err(gate_away(deps, record, function_id, problem).await),
    }
}

/// Nobody could say. What is observed goes on through this one ([`feed`]), and ends on
/// any other.
async fn gate_away(deps: &Deps, record: &TurnRecord, function_id: &str, problem: String) -> No {
    tracing::warn!(function_id, error = %for_the_log(&problem), "the approval gate could not be asked; the call is refused");
    No::new("gate_away", for_widgets(deps, record, problem).await)
}

/// What a worker said of a call, as the code of a widget may read it. What the agent is
/// told is cut once more as it is written to the conversation; this is written nowhere.
async fn for_widgets(deps: &Deps, record: &TurnRecord, said: String) -> String {
    clean_text(deps, Reader::widgets(&record.session_id), said).await
}

/// An observation, as the agent's own `harness::observe` would say it.
fn observation(function_id: &str, args: &Value, filters: &Value) -> Value {
    let mut said = json!({ "function_id": function_id });
    for (field, value) in [("args", args), ("filters", filters)] {
        if !value.is_null() {
            said[field] = value.clone();
        }
    }
    said
}

/// Whether the conversation observes what `said` says by itself (`true`) or the
/// person has to allow it: judged as its agent's own `harness::observe` is in a
/// turn, by the rules of that call and by what an observer may read. With it, the
/// source to observe. A source that is not an event is also asked about at the gate, as
/// there: it has to run without asking when it is given no arguments.
async fn observing(
    deps: &Deps,
    record: &TurnRecord,
    said: &Value,
) -> Result<(bool, SourceSpec), No> {
    let refused = |why: String| No::new("not_allowed", why);
    let request = serde_json::from_value(said.clone()).map_err(|e| refused(e.to_string()))?;
    let policy = CompiledPolicy::from(record.options.functions.as_ref());
    let source = observe::source_of(deps, &policy, &request).await;
    let source = source.map_err(|e| refused(e.to_string()))?;
    let namespace = crate::clients::engine::resolve_namespace(observe::OBSERVE_ID, None);
    let runs = ruled(deps, record, observe::OBSERVE_ID, &namespace, said, false).await?;
    if hears_others_calls(&source.function_id) {
        let (function_id, session_id) = (&source.function_id, &record.session_id);
        let (namespace, nothing) = (source.namespace.as_deref(), json!({}));
        let asks = policy.asks();
        let verdict = boxed(|| {
            observe::approval_verdict(
                deps,
                function_id,
                namespace,
                session_id,
                Some(&nothing),
                asks,
            )
        });
        match verdict.await {
            Ok(Verdict::Allow) => {}
            Ok(Verdict::Withheld { verdict, reason }) => {
                let reason = for_widgets(deps, record, reason).await;
                return Err(refused(format!(
                    "{function_id} is `{verdict}` for this conversation: {reason}. {}",
                    observe::SOURCE_ADVICE
                )));
            }
            Err(problem) => return Err(gate_away(deps, record, function_id, problem).await),
        }
    }
    Ok((runs, source))
}

/// What the hooks beside the gate make of a call: what it is given then, or why
/// it doesn't run, in words without private values.
async fn hooked(
    deps: &Deps,
    record: &TurnRecord,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    given: &Value,
) -> Result<Value, No> {
    let hooks = &deps.hooks;
    let widgets = Reader::widgets(&record.session_id);
    let outcome = hooks
        .run_pre_call_beside_gate(
            deps,
            widgets,
            record,
            call_id,
            function_id,
            namespace,
            given,
        )
        .await;
    match outcome {
        PreCallOutcome::Continue { arguments, .. } => Ok(arguments),
        PreCallOutcome::Deny(reason) => Err(No::new("not_allowed", reason)),
        PreCallOutcome::Hold { held_by, .. } => Err(No::new(
            "not_allowed",
            format!("{held_by} holds this call, which only a turn can wait for."),
        )),
    }
}

fn check(session_id: &str, by: Option<&str>, function_id: &str) -> Result<(), HarnessError> {
    let missing = |what: &str| Err(HarnessError::InvalidRequest(format!("{what} is missing")));
    if session_id.trim().is_empty() {
        return missing("`session_id`");
    }
    if function_id.trim().is_empty() {
        return missing("`function_id`");
    }
    match by {
        Some(by) if by.trim().is_empty() => missing("`by`"),
        Some(by) if by.len() > LONGEST_BY => Err(HarnessError::InvalidRequest(format!(
            "`by` is a name of at most {LONGEST_BY} bytes"
        ))),
        _ => Ok(()),
    }
}

pub async fn judge(deps: &Deps, req: JudgeRequest) -> Result<JudgeResponse, HarnessError> {
    check(&req.session_id, None, &req.function_id)?;
    let function_id = req.function_id.as_str();
    let namespace = crate::clients::engine::resolve_namespace(function_id, None);
    let judged = match record_of(deps, &req.session_id).await? {
        Err(no) => Err(no),
        Ok(record) if req.observe => {
            let said = observation(function_id, &req.arguments, &req.filters);
            observing(deps, &record, &said).await.map(|(runs, _)| runs)
        }
        Ok(record) => judged(deps, &record, function_id, &namespace, &req.arguments).await,
    };
    let (decision, no) = match judged {
        Ok(true) => (Decision::Allow, None),
        Ok(false) => (Decision::Ask, None),
        Err(no) => (Decision::Deny, Some(no)),
    };
    let (code, reason) = no
        .map(|No(code, reason)| (code.to_string(), reason))
        .unzip();
    Ok(JudgeResponse {
        decision,
        code,
        reason,
    })
}

pub async fn call(
    deps: &Deps,
    req: CallRequest,
    caller: RelayCaller,
) -> Result<CallResponse, HarnessError> {
    check(&req.session_id, Some(&req.by), &req.function_id)?;
    Ok(match made(deps, req, caller).await? {
        Ok(response) => response,
        Err(No(code, why)) => CallResponse {
            code: Some(code.into()),
            message: Some(why),
            ..CallResponse::of(Outcome::Refused)
        },
    })
}

async fn made(
    deps: &Deps,
    req: CallRequest,
    caller: RelayCaller,
) -> Result<Result<CallResponse, No>, HarnessError> {
    let record = match record_of(deps, &req.session_id).await? {
        Ok(record) => record,
        Err(no) => return Ok(Err(no)),
    };
    let function_id = req.function_id.as_str();
    let namespace = crate::clients::engine::resolve_namespace(function_id, None);
    let this = This::new(&req, &namespace);
    // Taken before anything is judged: a yes that meets a refusal is spent too.
    let said_yes = match &req.yes {
        Some(id) if !deps.outside.take(id, &this) => {
            return Ok(Err(No::new(
                "yes_gone",
                "The person's yes was for another call, was used, or is too old. Ask again.",
            )));
        }
        yes => yes.is_some(),
    };
    let scope = outside_scope(deps, &record, function_id).await?;
    let given = scope.stamp(function_id, req.arguments.clone());
    let runs = match judged(deps, &record, function_id, &namespace, &given).await {
        Ok(runs) => runs,
        Err(no) => return Ok(Err(no)),
    };
    if !(runs || said_yes) {
        if !req.may_ask {
            return Ok(Err(No::new(
                "would_ask",
                format!("The person has to allow {function_id} in this conversation."),
            )));
        }
        let card = crate::call_card::of_function(function_id, &namespace, &req.arguments);
        let (ask_id, expires_ms) = deps.outside.ask(this, card, caller.worker_id);
        return Ok(Ok(CallResponse {
            ask_id: Some(ask_id),
            expires_ms: Some(expires_ms),
            ..CallResponse::of(Outcome::Asks)
        }));
    }
    let call_id = crate::ids::new_call_id();
    let arguments = match hooked(deps, &record, &call_id, function_id, &namespace, &given).await {
        Ok(arguments) => scope.stamp(function_id, arguments),
        Err(no) => return Ok(Err(no)),
    };
    // What a hook made of it is judged as what it is now, and the person's yes was
    // for what they were shown.
    if arguments != given {
        match judged(deps, &record, function_id, &namespace, &arguments).await {
            Ok(true) => {}
            Ok(false) => {
                return Ok(Err(No::new(
                    "would_ask",
                    format!(
                        "A hook changed what {function_id} is given, and the person has to allow that."
                    ),
                )));
            }
            Err(no) => return Ok(Err(no)),
        }
    }
    let started = Instant::now();
    let policy = CompiledPolicy::from(record.options.functions.as_ref());
    let widgets = Reader::widgets(&req.session_id);
    let raw = Box::pin(observe::invoke_for(
        deps,
        widgets,
        &deps.engine().await,
        &policy,
        function_id,
        None,
        &arguments,
        &req.session_id,
        // It takes no lock, and nothing it may call is answered under one.
        false,
        Some(CallerModel::from_options(&record.options).calling(&call_id)),
    ))
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;
    let hooked = deps
        .hooks
        .run_post_call_beside_gate(
            deps,
            widgets,
            &record,
            &call_id,
            function_id,
            &namespace,
            &arguments,
            raw,
        )
        .await;
    let result = match hooked {
        PostCallOutcome::Result { result, .. } => result,
        PostCallOutcome::Hold { held_by, .. } => {
            return Ok(Ok(CallResponse {
                code: Some("held".into()),
                message: Some(format!(
                    "{function_id} ran, and {held_by} holds what it answered."
                )),
                duration_ms: Some(duration_ms),
                ..CallResponse::of(Outcome::Failed)
            }));
        }
    };
    Ok(Ok(CallResponse {
        duration_ms: Some(duration_ms),
        ..answered(result)
    }))
}

/// What the function answered, as itself and not as a model reads it.
fn answered(result: ResultData) -> CallResponse {
    if !result.details["result_capped"].is_null() {
        return CallResponse {
            code: Some("too_big".into()),
            message: Some("What it answered is over the size the harness passes on.".into()),
            ..CallResponse::of(Outcome::Failed)
        };
    }
    if !result.is_error {
        return CallResponse {
            value: Some(result.details),
            ..CallResponse::of(Outcome::Done)
        };
    }
    let words = result.content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } => Some(text.as_str()),
        _ => None,
    });
    let error = &result.details["error"];
    let code = error.as_str().or_else(|| error["code"].as_str());
    CallResponse {
        code: code.map(str::to_string),
        message: Some(words.collect::<Vec<_>>().join("\n")),
        ..CallResponse::of(Outcome::Failed)
    }
}

pub async fn asked(deps: &Deps, req: AskedRequest) -> Result<AskedResponse, HarnessError> {
    let waiting = deps.outside.waiting();
    let asked = waiting.get(&req.ask_id).filter(|asked| !asked.allowed);
    Ok(AskedResponse {
        waiting: asked.is_some(),
        session_id: asked.map(|asked| asked.call.session_id.clone()),
        by: asked.map(|asked| asked.call.by.clone()),
        expires_ms: asked.map(|asked| asked.expires_ms),
        card: asked.map(|asked| asked.card.clone()),
    })
}

/// The person's answer. Refused to the connection that asked for the call, to one
/// the engine does not name, and to an observer: none of them is the person's app.
pub async fn answer(
    deps: &Deps,
    req: AnswerRequest,
    caller: RelayCaller,
) -> Result<AnswerResponse, HarnessError> {
    let not_theirs = || {
        HarnessError::rejected(
            "not_the_person",
            "Only the person's own app answers for them.",
            json!({ "ask_id": req.ask_id }),
        )
    };
    let Some(worker_id) = caller.worker_id.filter(|_| !caller.activation) else {
        return Err(not_theirs());
    };
    let mut waiting = deps.outside.waiting();
    let Some(asked) = waiting.get_mut(&req.ask_id) else {
        return Ok(AnswerResponse { kept: false });
    };
    if asked.asker.as_ref().is_none_or(|asker| *asker == worker_id) {
        return Err(not_theirs());
    }
    if req.allow {
        asked.allowed = true;
    } else {
        waiting.remove(&req.ask_id);
    }
    Ok(AnswerResponse { kept: true })
}
