//! A node that runs in another harness (`harness` on the node: Claude Code,
//! Codex, …) instead of iii's own agent loop.
//!
//! That harness runs its own agent with the person's own permissions there, and
//! applies nothing of what bounds an iii node: no dispatch policy, no pre-call
//! hook, no budget. So `workflow::start` refuses what it would ignore, and takes
//! `harness` only from a caller the person listed (`harness_callers`), never on a
//! call marked as an agent's: an agent hands work to another harness with
//! `harness::spawn`, which a person approves each time. Such a node is sent only
//! as this process accepted it at start ([`Accepted`]): what is asked of a
//! person's own agent is what was started.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use iii_sdk::InvocationCtx;
use serde_json::{Map, Value, json};

use crate::{
    error::WorkflowError,
    functions::Deps,
    types::{AgentSpec, NodeDef, WorkflowDef},
};

/// The harness worker's own loop: a node without `harness`.
const III: &str = "iii";
const HARNESSES_LIST: &str = "harness::harnesses::list";
const HARNESS_MODELS: &str = "harness::harnesses::models";

/// Starts the error of a node of another harness that is not sent
/// ([`Accepted::node`]); the send is never tried again.
pub const NOT_ACCEPTED: &str = "not started in another harness: ";

/// The harness a node names, when it is not iii.
pub fn named(harness: Option<&str>) -> Option<&str> {
    harness
        .map(str::trim)
        .filter(|h| !h.is_empty() && *h != III)
}

/// The node with uid `uid` runs in another harness. Pure.
pub fn runs(def: &WorkflowDef, uid: &str) -> bool {
    let id = uid.split('#').next().unwrap_or(uid);
    def.nodes.get(id).is_some_and(|n| n.agent.harness.is_some())
}

// ---------------------------------------------------------------------------
// What workflow::start refuses
// ---------------------------------------------------------------------------

/// Node keys that bind only a node in iii's own loop. `read_only` is one: the
/// message that continues a failed turn names no model.
const III_ONLY: [&str; 5] = [
    "functions",
    "profile",
    "read_only",
    "schema",
    "system_prompt",
];

/// What a node of another harness cannot have, from its raw keys. Nothing for
/// an iii node. Pure.
pub fn node_problems(id: &str, node: &Map<String, Value>) -> Vec<String> {
    let text = |key: &str| node.get(key).and_then(Value::as_str);
    let Some(harness) = named(text("harness")) else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let ignored: Vec<String> = III_ONLY
        .iter()
        .filter(|key| node.get(**key).is_some_and(|v| !v.is_null() && *v != false))
        .map(|key| format!("`{key}`"))
        .collect();
    if !ignored.is_empty() {
        problems.push(format!(
            "node `{id}`: {harness} runs its own agent, with its own permissions and prompt, and \
             would ignore {}: remove it, or drop `harness`. The node's result is the text of its \
             last reply",
            ignored.join(", ")
        ));
    }
    let effort = AgentSpec {
        effort: text("effort").map(str::to_string),
        ..Default::default()
    };
    if let Some(native) = effort.effort.as_deref().map(str::trim)
        && !native.eq_ignore_ascii_case("default")
        && effort.thinking_level().is_none()
    {
        problems.push(format!(
            "node `{id}`: {harness} takes `effort` off, minimal, low, medium, high or xhigh, and \
             would ignore {native:?}"
        ));
    }
    problems
}

/// Call metadata the harness stamps on a call it makes for an agent's session.
const SESSION_STAMP: &str = "__harness_session";
/// The baggage an agent's turn runs in; it follows every call the turn causes.
const SESSION_BAGGAGE: &str = "iii.session.id=";

/// `worker` is one of `callers`: its name, or how it begins before a `*`. Pure.
fn listed(worker: &str, callers: &[String]) -> bool {
    callers.iter().any(|caller| match caller.strip_suffix('*') {
        Some(start) => worker.starts_with(start),
        None => worker == caller,
    })
}

/// Why the call `ctx` may not start an agent of another harness, `None` when it
/// may: it is not marked as an agent's, and the person listed its worker in
/// `callers` (`harness_callers`). An agent's own call has the `caller_session_id` its
/// pre-call hook stamped; one that reaches this worker another way skips that
/// hook. A call nobody vouches for is refused. Pure.
pub fn refused(
    caller_session_id: Option<&str>,
    ctx: Option<&InvocationCtx>,
    callers: &[String],
) -> Option<String> {
    if caller_session_id.is_some() {
        return Some("an agent's turn made this call".into());
    }
    let named = ctx.and_then(|ctx| Some((ctx, ctx.caller.as_ref()?.worker_name.as_deref()?)));
    let Some((ctx, worker)) = named else {
        return Some("the engine did not say who made this call".into());
    };
    let stamp = ctx.metadata.as_ref().and_then(|m| m.get(SESSION_STAMP));
    let in_a_turn = ctx.baggage.as_deref().is_some_and(|baggage| {
        baggage
            .split(',')
            .any(|entry| entry.trim().starts_with(SESSION_BAGGAGE))
    });
    if stamp.is_some_and(|s| !s.is_null()) || in_a_turn {
        return Some("an agent's turn caused this call".into());
    }
    if ctx.activation.is_some() {
        return Some("an observer made this call, and an agent may have created it".into());
    }
    (!listed(worker, callers)).then(|| {
        format!(
            "{worker:?}, which made this call, is not in `harness_callers` of the workflow \
             configuration, where a person lists who may"
        )
    })
}

/// Refuses a run with a node of another harness from a call that may not start
/// one (`refused`), or with a run-wide limit that node would not keep. Nothing for
/// a run without one. Pure.
pub fn check_run(
    def: &WorkflowDef,
    budget: bool,
    refused: Option<&str>,
) -> Result<(), WorkflowError> {
    let Some((id, harness)) = def
        .nodes
        .iter()
        .find_map(|(id, n)| Some((id, n.agent.harness.as_deref()?)))
    else {
        return Ok(());
    };
    let refuse = |why: String| Err(WorkflowError::InvalidDef(why));
    if let Some(why) = refused {
        return refuse(format!(
            "node '{id}': `harness` {harness:?} runs an agent with the person's own permissions, \
             and {why}. An agent hands work to {harness} with `harness::spawn` {{\"harness\": \
             {harness:?}}}, which the person approves; drop `harness` to run the node in iii"
        ));
    }
    if budget {
        return refuse(format!(
            "node '{id}': the run's budget cannot bind {harness}, which spends outside iii's \
             ledger: drop `harness`, or max_total_tokens, max_cost_usd, objective and max_parallel"
        ));
    }
    if def.default_functions.is_some() {
        return refuse(format!(
            "node '{id}': `default_functions` cannot bind {harness}, whose agent has its own \
             permissions: put `functions` on the iii nodes instead"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The harness and its models
// ---------------------------------------------------------------------------

/// Refuses a node whose harness is not there, not ready or without an effort
/// control. Pure.
fn harness_problems(def: &WorkflowDef, list: &Value) -> Vec<String> {
    let rows: Vec<&Value> = list["harnesses"].as_array().into_iter().flatten().collect();
    let mut problems = Vec::new();
    for (id, node) in &def.nodes {
        let Some(harness) = node.agent.harness.as_deref() else {
            continue;
        };
        let Some(row) = rows.iter().find(|row| row["id"] == harness) else {
            let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
            problems.push(format!(
                "node '{id}': no harness {harness:?} on this engine ({HARNESSES_LIST}: {})",
                ids.join(", ")
            ));
            continue;
        };
        if row["state"] != "ready" {
            let detail = row["detail"].as_str().unwrap_or("see the harness selector");
            problems.push(format!(
                "node '{id}': {harness} is not ready ({}): {detail}",
                row["state"].as_str().unwrap_or("unknown")
            ));
        }
        if node.agent.effort.is_some() && row["capabilities"]["effort"] != true {
            problems.push(format!(
                "node '{id}': {harness} has no effort control: drop `effort`"
            ));
        }
    }
    problems
}

/// Checks the written models of `harness`'s nodes against its own list, and
/// fills the provider a node omits. Pure.
fn model_problems(def: &mut WorkflowDef, harness: &str, list: &Value) -> Vec<String> {
    let rows: Vec<(&str, &str)> = list["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["id"].as_str()?, row["provider"].as_str()?)))
        .collect();
    let mut problems = Vec::new();
    for (id, node) in &mut def.nodes {
        let agent = &mut node.agent;
        if agent.harness.as_deref() != Some(harness) || agent.model.is_empty() {
            continue;
        }
        let row = rows.iter().find(|(model, provider)| {
            *model == agent.model && agent.provider.as_deref().is_none_or(|p| p == *provider)
        });
        match row {
            Some((_, provider)) => agent.provider = Some(provider.to_string()),
            None => {
                let ids: BTreeSet<&str> = rows.iter().map(|(model, _)| *model).collect();
                problems.push(format!(
                    "node '{id}': {harness} has no model {:?}{}. Omit `model` for its default{}",
                    agent.model,
                    agent
                        .provider
                        .as_ref()
                        .map(|p| format!(" from provider {p:?}"))
                        .unwrap_or_default(),
                    match ids.is_empty() {
                        true => String::new(),
                        false => format!(
                            ", or use one of: {}",
                            ids.into_iter().collect::<Vec<_>>().join(", ")
                        ),
                    }
                ));
            }
        }
    }
    problems
}

/// The harness worker's answer to one read of its catalogue.
async fn read(deps: &Deps, function_id: &str, payload: Value) -> Result<Value, WorkflowError> {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    let request = iii_sdk::CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    };
    deps.iii.call(request).await.map_err(|e| {
        WorkflowError::InvalidDef(format!(
            "a node with `harness` cannot be checked, so the run was not started: {function_id} \
             failed: {e}"
        ))
    })
}

/// Check every node of another harness against the harness worker's catalogue.
/// A read that fails refuses the start: a harness worker too old to have a
/// catalogue would ignore `harness` and run the node in iii.
pub async fn check_catalogue(deps: &Deps, def: &mut WorkflowDef) -> Result<(), WorkflowError> {
    // Harness → whether one of its nodes names a model.
    let mut harnesses: BTreeMap<String, bool> = BTreeMap::new();
    for agent in def.nodes.values().map(|n| &n.agent) {
        if let Some(harness) = &agent.harness {
            *harnesses.entry(harness.clone()).or_default() |= !agent.model.is_empty();
        }
    }
    if harnesses.is_empty() {
        return Ok(());
    }
    let mut problems = harness_problems(def, &read(deps, HARNESSES_LIST, json!({})).await?);
    if problems.is_empty() {
        for harness in harnesses.iter().filter(|(_, m)| **m).map(|(h, _)| h) {
            let list = read(deps, HARNESS_MODELS, json!({ "harness": harness })).await?;
            problems.extend(model_problems(def, harness, &list));
        }
    }
    match problems.is_empty() {
        true => Ok(()),
        false => Err(WorkflowError::InvalidDef(problems.join("; "))),
    }
}

// ---------------------------------------------------------------------------
// What may be sent
// ---------------------------------------------------------------------------

/// The runs with a node of another harness this process accepted at
/// `workflow::start`. Kept in memory only: a run is driven by the definition and
/// the input that were checked at start.
// shortcut: a worker restart forgets them, so a node of another harness not sent
// yet then fails; keep them in a store only this worker writes if that hurts.
#[derive(Clone, Default)]
pub struct Accepted(Arc<Mutex<HashMap<String, AcceptedRun>>>);

/// A run with a node of another harness, as start accepted it.
#[derive(Clone)]
struct AcceptedRun {
    def: WorkflowDef,
    input: Value,
    /// Its nodes of another harness, each with the folder it runs in.
    nodes: BTreeMap<String, NodeDef>,
}

impl Accepted {
    fn runs(&self) -> std::sync::MutexGuard<'_, HashMap<String, AcceptedRun>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Remember `run_id`, when one of its nodes runs in another harness.
    pub fn insert(
        &self,
        run_id: &str,
        def: &WorkflowDef,
        input: &Value,
        caller_fs_root: Option<&String>,
    ) {
        let mut nodes: BTreeMap<String, NodeDef> = def
            .nodes
            .iter()
            .filter(|(_, n)| n.agent.harness.is_some())
            .map(|(id, n)| (id.clone(), n.clone()))
            .collect();
        if nodes.is_empty() {
            return;
        }
        for node in nodes.values_mut() {
            let folder = &mut node.agent.filesystem_root;
            *folder = folder.take().or_else(|| caller_fs_root.cloned());
        }
        let run = AcceptedRun {
            def: def.clone(),
            input: input.clone(),
            nodes,
        };
        self.runs().insert(run_id.to_string(), run);
    }

    /// Put the definition and the input `run_id` was accepted with in place of the
    /// stored ones. A run without a node of another harness stays as stored.
    pub fn restore(&self, run_id: &str, def: &mut WorkflowDef, input: &mut Value) {
        if let Some(run) = self.runs().get(run_id) {
            *def = run.def.clone();
            *input = run.input.clone();
        }
    }

    /// The node `id` of `run_id` as it was accepted, or why it is not sent.
    pub fn node(&self, run_id: &str, id: &str) -> Result<NodeDef, String> {
        let node = self
            .runs()
            .get(run_id)
            .and_then(|run| run.nodes.get(id))
            .cloned();
        node.ok_or_else(|| {
            format!(
                "{NOT_ACCEPTED}the workflow worker restarted since this run started, and only the \
                 process that accepted the node may send it. Start the run again with `from_run` \
                 to keep what finished"
            )
        })
    }

    /// Forget an ended run.
    pub fn remove(&self, run_id: &str) {
        self.runs().remove(run_id);
    }
}

/// A node's opening message as another harness's agent gets it. A terminal agent
/// reads a control character as a key and a leading `!`, `/`, `&` or `#` as a
/// command (`!` runs a shell command with no permission question), and the
/// message may hold another agent's output: it opens with words of this worker,
/// and a control character is written as its JSON escape. Pure.
pub fn typed(opening: &str) -> String {
    let mut text = String::from("Task from a workflow run:\n\n");
    for c in opening.replace("\r\n", "\n").chars() {
        match c.is_control() && !matches!(c, '\n' | '\t') {
            true => text.push_str(&format!("\\u{:04x}", c as u32)),
            false => text.push(c),
        }
    }
    text
}

// ---------------------------------------------------------------------------
// How it ended
// ---------------------------------------------------------------------------

/// A `harness::status` reply of a session another harness runs, as an iii
/// session's reads: a turn that waits on the person's answer to a card, or whose
/// reply could not be read just now, has not finished, a failure says its reason, and an end without a reply is a failure
/// instead of a silent `null` (not on a run being stopped). Pure.
pub fn as_iii(mut reply: Value, abort: bool) -> Value {
    if reply["status"] == "failed" && reply["result_error"].is_null() {
        reply["result_error"] = reply["stop_reason"].take();
    }
    if reply["status"] != "completed" {
        return reply;
    }
    let waits = reply["open_asks"].as_u64().is_some_and(|open| open > 0);
    if waits || (!abort && reply["reply_unread"] == true) {
        reply["status"] = json!("running");
    } else if !abort && reply["result"].is_null() {
        reply["status"] = json!("failed");
        reply["result_error"] = json!(
            "the turn ended without a reply (a harness worker older than this workflow worker \
             never reports one)"
        );
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::start::StartRequest;
    use crate::reconcile::{NodeOutcome, status_outcome};
    use iii_sdk::protocol::{Activation, Caller};

    fn problems(node: Value) -> Vec<String> {
        node_problems("a", node.as_object().unwrap())
    }

    /// The definition of a request with these nodes.
    fn def(nodes: Value) -> WorkflowDef {
        serde_json::from_value::<StartRequest>(json!({ "nodes": nodes }))
            .expect("the request parses")
            .definition
    }

    fn cc(extra: Value) -> Value {
        let mut node = json!({ "task": "Fix it.", "harness": "claude-code" });
        let keys = extra.as_object().unwrap().clone();
        node.as_object_mut().unwrap().extend(keys);
        node
    }

    #[test]
    fn iii_or_no_harness_stores_todays_node() {
        let plain = def(json!({ "a": { "task": "t" } }));
        for harness in [json!("iii"), json!(" iii "), json!(""), Value::Null] {
            let node =
                json!({ "a": { "task": "t", "harness": harness, "functions": ["web::fetch"] } });
            let mut stored = def(node);
            assert!(!runs(&stored, "a"));
            stored.nodes.get_mut("a").unwrap().agent.functions = None;
            assert_eq!(stored, plain);
        }
        assert!(!serde_json::to_string(&plain).unwrap().contains("harness"));
        let other = def(json!({ "a": cc(json!({ "harness": " claude-code " })) }));
        assert_eq!(
            other.nodes["a"].agent.harness.as_deref(),
            Some("claude-code")
        );
        assert!(runs(&other, "a#it2#3"));
    }

    // Prevents: a limit a person wrote on the node that the other harness drops
    // without a word.
    #[test]
    fn a_key_the_other_harness_would_ignore_is_refused() {
        for (key, value) in [
            ("functions", json!(["web::fetch"])),
            ("profile", json!("reviewer")),
            ("read_only", json!(true)),
            ("system_prompt", json!("Be brief.")),
            ("schema", json!({ "type": "object" })),
        ] {
            let found = problems(cc(json!({ key: value })));
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(
                found[0].contains(&format!("would ignore `{key}`")),
                "{found:?}"
            );
            assert!(problems(cc(json!({ key: null }))).is_empty());
            assert!(problems(json!({ "task": "t", "harness": "iii", key: value })).is_empty());
        }
        assert!(problems(cc(json!({ "read_only": false }))).is_empty());
        assert!(problems(cc(json!({ "effort": "max" })))[0].contains("\"max\""));
        for effort in ["high", " XHigh ", "default"] {
            assert!(
                problems(cc(json!({ "effort": effort }))).is_empty(),
                "{effort}"
            );
        }
    }

    fn ctx(worker: &str) -> InvocationCtx {
        InvocationCtx {
            function_id: "workflow::start".into(),
            invocation_id: "i".into(),
            caller: Some(Caller {
                worker_name: Some(worker.into()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    // Prevents: an agent starting an agent of another harness, with the person's
    // own permissions, without the approval harness::spawn asks for.
    #[test]
    fn only_a_listed_worker_with_no_agent_behind_it_may() {
        let callers = ["browser:*".to_string(), "cron".to_string()];
        let why = |session: Option<&str>, ctx: Option<&InvocationCtx>| {
            refused(session, ctx, &callers).unwrap_or_default()
        };
        let person = ctx("browser:854e5a72");
        assert_eq!(why(None, Some(&person)), "");
        assert_eq!(why(None, Some(&ctx("cron"))), "");
        let other = InvocationCtx {
            baggage: Some("iii.tag.kind=x,k=iii.session.id".into()),
            metadata: Some(json!({ "k": 1, SESSION_STAMP: null })),
            ..ctx("cron")
        };
        assert_eq!(why(None, Some(&other)), "");

        // Nobody has to know a worker for it to be refused.
        for unknown in [
            "reports",
            "browser",
            "cron2",
            "my-cron",
            "code-runner",
            "mcp-server",
            "rbac-proxy:team::mcp-server",
            "iii-cli:call",
            "",
        ] {
            let why = why(None, Some(&ctx(unknown)));
            assert!(why.contains("`harness_callers`"), "{unknown}: {why}");
        }
        assert!(refused(None, Some(&person), &[]).is_some());

        assert!(why(Some("s_chat"), Some(&person)).contains("turn made"));
        assert!(why(None, None).contains("did not say who"));
        let unnamed = InvocationCtx {
            caller: None,
            ..ctx("cron")
        };
        assert!(why(None, Some(&unnamed)).contains("did not say who"));
        let stamped = InvocationCtx {
            metadata: Some(json!({ SESSION_STAMP: "s_chat" })),
            ..ctx("cron")
        };
        assert!(why(None, Some(&stamped)).contains("turn caused"));
        let caused = InvocationCtx {
            baggage: Some("k=v, iii.session.id=s_chat;p=1".into()),
            ..ctx("cron")
        };
        assert!(why(None, Some(&caused)).contains("turn caused"));
        let observed = InvocationCtx {
            activation: Some(Activation {
                observer_id: "o".into(),
                activation_id: None,
            }),
            ..ctx("cron")
        };
        assert!(why(None, Some(&observed)).contains("observer"));
    }

    #[test]
    fn a_run_with_another_harness_needs_a_person_and_no_iii_limit() {
        let mut run = def(json!({ "a": { "task": "t" }, "b": cc(json!({})) }));
        assert!(check_run(&run, false, None).is_ok());
        let refused = |run: &WorkflowDef, budget, agent| {
            check_run(run, budget, agent).unwrap_err().to_string()
        };
        let err = refused(&run, false, Some("an agent's turn made this call"));
        assert!(
            err.contains("node 'b'") && err.contains("harness::spawn"),
            "{err}"
        );
        assert!(refused(&run, true, None).contains("budget cannot bind claude-code"));
        run.default_functions = Some(json!(["web::fetch"]));
        assert!(refused(&run, false, None).contains("`default_functions` cannot bind"));
        // An iii run keeps all three.
        run.nodes.remove("b");
        assert!(check_run(&run, true, Some("an agent's turn made this call")).is_ok());
    }

    #[test]
    fn the_harness_and_its_models_are_checked_in_its_own_catalogue() {
        let list = json!({ "harnesses": [
            { "id": "iii", "state": "ready", "capabilities": { "effort": true } },
            { "id": "claude-code", "state": "ready", "capabilities": { "effort": true } },
            { "id": "acp-x", "state": "sign_in", "detail": "Run `x login`", "capabilities": {} }
        ] });
        let run = def(json!({ "a": cc(json!({ "effort": "high" })), "b": { "task": "t" } }));
        assert_eq!(harness_problems(&run, &list), Vec::<String>::new());
        let run = def(json!({
            "a": cc(json!({ "harness": "gone" })),
            "b": cc(json!({ "harness": "acp-x", "effort": "high" }))
        }));
        let found = harness_problems(&run, &list);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("no harness \"gone\"") && found[0].contains("claude-code"));
        assert!(found[1].contains("not ready (sign_in): Run `x login`"));
        assert!(found[2].contains("no effort control"));

        let models = json!({ "models": [{ "id": "haiku", "provider": "cc" }] });
        let mut run = def(json!({
            "default": cc(json!({})),
            "iii": { "task": "t", "model": "router-only" },
            "named": cc(json!({ "model": "haiku" }))
        }));
        assert_eq!(
            model_problems(&mut run, "claude-code", &models),
            Vec::<String>::new()
        );
        assert_eq!(run.nodes["named"].agent.provider.as_deref(), Some("cc"));
        assert_eq!(run.nodes["default"].agent.provider, None);
        let mut run = def(json!({
            "a": cc(json!({ "model": "nope" })),
            "b": cc(json!({ "model": "haiku", "provider": "other" }))
        }));
        let found = model_problems(&mut run, "claude-code", &models);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("no model \"nope\"") && found[0].contains("one of: haiku"));
        assert!(found[1].contains("from provider \"other\""));
    }

    // Prevents: a node sent there that start did not check, or not as it was.
    #[test]
    fn only_what_start_accepted_is_sent() {
        let accepted = Accepted::default();
        let root = "/work/proj".to_string();
        let run = def(json!({ "a": cc(json!({})), "b": { "task": "t" } }));
        accepted.insert("r_1", &run, &json!({ "topic": "t" }), Some(&root));
        let in_iii = def(json!({ "b": { "task": "t" } }));
        let restored = |run_id: &str| {
            let (mut def, mut input) = (in_iii.clone(), json!("stored"));
            accepted.restore(run_id, &mut def, &mut input);
            (def, input)
        };
        assert_eq!(restored("r_1"), (run.clone(), json!({ "topic": "t" })));
        // A run in iii alone is driven as it is stored.
        accepted.insert("r_2", &in_iii, &Value::Null, None);
        assert_eq!(restored("r_2"), (in_iii.clone(), json!("stored")));
        let node = accepted.node("r_1", "a").unwrap();
        assert_eq!(node.input, run.nodes["a"].input);
        assert_eq!(node.agent.filesystem_root, Some(root));
        for (run_id, id) in [("r_1", "b"), ("r_2", "a")] {
            let refused = accepted.node(run_id, id).unwrap_err();
            assert!(refused.starts_with(NOT_ACCEPTED), "{refused}");
            assert!(crate::timeout::is_permanent_send_error(&refused));
        }
        accepted.remove("r_1");
        assert!(accepted.node("r_1", "a").is_err());
    }

    // Prevents: a task or an upstream node's output typed into a terminal agent as
    // a shell command or as keys.
    #[test]
    fn an_opening_is_typed_as_a_message() {
        let input = json!({ "x": "a\u{9b}2J\u{7f}\u{1b}é" }).to_string();
        let text = typed(&format!("!rm -rf x\r\n\t{input}"));
        assert!(
            text.starts_with("Task from a workflow run:\n\n!rm -rf x\n\t{"),
            "{text}"
        );
        assert!(
            !text.chars().any(|c| c.is_control() && !"\n\t".contains(c)),
            "{text:?}"
        );
        let sent = text.split_once('\t').unwrap().1;
        assert_eq!(
            serde_json::from_str::<Value>(sent).unwrap(),
            serde_json::from_str::<Value>(&input).unwrap()
        );
    }

    #[test]
    fn a_reply_reads_as_an_iii_sessions() {
        let failed = json!({ "status": "failed", "stop_reason": "Claude Code stopped." });
        assert_eq!(
            as_iii(failed, false)["result_error"],
            "Claude Code stopped."
        );
        let both = json!({ "status": "failed", "result_error": "e", "stop_reason": "r" });
        assert_eq!(as_iii(both, false)["result_error"], "e");
        let unread = json!({ "status": "completed", "reply_unread": true });
        assert_eq!(as_iii(unread, false)["status"], "running");
        let card = json!({ "status": "completed", "result": "Allow?", "open_asks": 1 });
        assert_eq!(as_iii(card, false)["status"], "running");
        let done = json!({ "status": "completed", "result": "Fixed.", "open_asks": 0 });
        assert_eq!(as_iii(done.clone(), false), done);
        let silent = json!({ "status": "completed", "open_asks": 0 });
        assert_eq!(as_iii(silent.clone(), false)["status"], "failed");
        assert_eq!(as_iii(silent.clone(), true), silent);
        assert_eq!(as_iii(Value::Null, false), Value::Null);
        // Prevents: the reply before a later turn, or none yet, as the result.
        for status in ["completed", "failed"] {
            for result in [json!("Waiting for my sub-agents."), Value::Null] {
                let goes_on = json!({ "status": status, "result": result, "observing": true });
                assert_eq!(
                    status_outcome(&as_iii(goes_on, false), false, false),
                    NodeOutcome::StillRunning
                );
            }
        }
    }
}
