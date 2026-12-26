use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    error::WorkflowError,
    foreign,
    ids::new_run_id,
    state,
    types::{
        AcceptSpec, AgentSpec, CallSpec, FanoutSpec, InputFrom, InputSpec, LoopCondition, LoopSpec,
        NodeDef, NotifySpec, OnError, OutputFrom, OutputRef, RunStatus, WorkflowDef,
        WorkflowRunRecord,
    },
};

use super::Deps;

// Guardrails on an untrusted definition.
// ponytail: generous caps to stop runaway/DoS inputs; tighten if abused.
const MAX_NODES: usize = 10_000;
const MAX_IDEM_KEY_LEN: usize = 1024;
const SUPPORTED_DEF_VERSION: u32 = 1;
// Cap on sub-workflow nesting. The default node policy denies `workflow::*`, but a
// node can opt back in with an explicit `functions`, so a node could launch a
// sub-workflow whose node launches another, unbounded. Bound the chain. Safety
// ceiling, not a tuning knob.
const MAX_WORKFLOW_DEPTH: usize = 8;
const MIN_NODE_TIMEOUT_MS: u64 = 1000;
const MAX_NODE_RETRIES: u32 = 10;
const MAX_LABEL_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 80;
// Each pass of each node of a loop is a new agent session: 100 is far past any
// loop that converges, and the run-wide 50,000-node cap still bounds the run.
const MAX_LOOP_REPEATS: u32 = 100;
const MAX_ACCEPT_CONDITIONS: usize = 16;
// Declared JSON types each loop operator compares (`check_loop_field`).
const STRING: &[&str] = &["string"];
const NUMBER: &[&str] = &["number", "integer"];
const BOOLEAN: &[&str] = &["boolean"];

// ---------------------------------------------------------------------------
// Request / Response
// ---------------------------------------------------------------------------

/// A validated `workflow::start` request, lowered to the stored definition.
/// Its `Deserialize` runs the shape pass (every problem at once), the typed
/// parse of [`RequestWire`], then [`lower`]; its published schema is the wire's.
#[derive(Debug, Clone)]
pub struct StartRequest {
    pub definition: WorkflowDef,
    pub input: Value,
    pub idempotency_key: Option<String>,
    pub notify: Option<NotifySpec>,
    pub caller_session_id: Option<String>,
    pub caller_fs_root: Option<String>,
    /// Trimmed, at most [`MAX_TITLE_CHARS`] characters, never empty.
    pub title: Option<String>,
    /// Run id to reuse finished nodes from; trimmed, never empty.
    pub from_run: Option<String>,
    /// Set when the request has `max_total_tokens`, `max_cost_usd`, `objective`
    /// or `max_parallel`.
    pub budget: Option<crate::budget::RunBudget>,
}

// No `deny_unknown_fields` on the wire structs: a closed published schema lets the
// harness drop a misplaced key and start the run; the shape pass refuses unknown keys.

/// Run a DAG of sub-agent sessions, durable and crash-resumable. Example:
/// `{"nodes":{"a":{"task":"<what a does>"},"b":{"task":"<what b does>","reads":"a"}},"input":<any JSON>}`.
#[derive(Deserialize, JsonSchema)]
struct RequestWire {
    /// One sub-agent session per node (a function node with `call`: one fp
    /// transform), keyed by node id; an id must not contain `#`, `.` or `/`.
    nodes: BTreeMap<String, Node>,
    /// Any JSON value. Every node without `reads` or `fanout` receives it.
    #[serde(default)]
    input: Value,
    /// What the run returns: a node id returns that node's result as is, an array
    /// of ids an object keyed by id. A node of a loop, the loop node or a body
    /// node, returns its last pass. Omit it to return every node no other node
    /// reads (one such node: its result as is).
    output: Option<NodeRefs>,
    /// At most this many node sessions live at once (running, or reserved for a
    /// send); further ready nodes wait for a slot. At least 1; unset means the
    /// worker's `default_max_concurrency` (host parallelism minus 2, 1 to 16).
    max_concurrency: Option<u32>,
    /// Dispatch policy inherited by every node that omits `functions` (same
    /// shape); when unset those nodes get everything except `workflow::*`,
    /// `configuration::*`, `approval::*`, `harness::hook::*` and `harness::send`.
    /// From an agent turn, no node gets more than your session may call, and
    /// your session's denies are added.
    default_functions: Option<Value>,
    /// Dedupe key; a repeated key returns the original `run_id` instead of launching
    /// a duplicate run.
    idempotency_key: Option<String>,
    /// Completion callback called once when the run reaches a terminal state,
    /// instead of polling `workflow::status`. Worker callers only: refused on a
    /// call from an agent turn.
    notify: Option<NotifySpec>,
    /// Orchestrator session, stamped by the `workflow::stamp-reply` hook from the
    /// caller's turn; never trusted from the agent.
    // Recorded on the run so node sessions can nest under it in the console.
    caller_session_id: Option<String>,
    /// Caller's folder. On a call from an agent turn the `workflow::stamp-reply`
    /// hook replaces it with the turn's `metadata.fs_scope.root`; the harness
    /// refuses `workflow::start` as a binding target and `fp` as a pipe step,
    /// since both skip that hook. Every node session runs in it. Omit it to use
    /// the harness default folder.
    caller_fs_root: Option<String>,
    /// Display title of the run, trimmed and cut to 80 characters. Omitted on a
    /// call from an agent turn, the `workflow::stamp-reply` hook fills it from
    /// the call's description.
    title: Option<String>,
    /// An ended run (completed, failed or cancelled, kept 24 hours after it ends)
    /// to resume: a node it finished (`done`) settles with that result instead of
    /// running again when its id, task, reads, schema, model, provider, harness, profile,
    /// system_prompt, functions, folder, effort, fanout, when and call are
    /// unchanged, its profile serves what it served at that run's start (when
    /// that start could read it), every node it reads was reused, and `input` is unchanged if it
    /// receives it. `label`, `phase`, `timeout_ms`, `retries`, `read_only` and
    /// `on_error` may differ. A node its `when` skipped under the same rules is
    /// skipped again; one `workflow::skip` skipped runs again. Nodes of a loop
    /// always run again.
    from_run: Option<String>,
    /// Ceiling on the tokens of every node session of the run and its
    /// sub-agents, at least 1. Each generation reserves its worst case (its
    /// context plus the model's maximum output) before it runs, so parallel
    /// nodes can reach the ceiling early. A node turn refused by it stops the run:
    /// the remaining nodes are stopped and the run fails with a `result_error`
    /// that names the budget. In a run with a ceiling no node may call
    /// `workflow::start` or `harness::send`. `workflow::status` `budget` reads it.
    max_total_tokens: Option<u64>,
    /// Ceiling on the cost, in US dollars, of every node session of the run and
    /// its sub-agents, greater than 0; as `max_total_tokens`. A node whose model
    /// has no pricing fails.
    max_cost_usd: Option<f64>,
    /// A budget across runs: the name (1 to 100 characters of A-Z, a-z, 0-9,
    /// `.`, `_`, `:` and `-`) of the objective this run counts against. Its
    /// first run sets `max_total_tokens` and/or `max_cost_usd`; a later run,
    /// `from_run` included, omits them or repeats them and gets what is left. A
    /// spent objective refuses the start. Only `workflow::objective::raise`
    /// raises it, with a person's approval. The reply's `budget` shows what is
    /// left.
    objective: Option<String>,
    /// With `objective` only: at most this many model calls (generations) of
    /// every run of the objective, sub-agents included, in flight at once; at
    /// least 1. A limit like the two above: the first run sets it, a later run
    /// omits or repeats it, `workflow::objective::raise` changes it.
    max_parallel: Option<u32>,
    /// What the result must meet, apart from `status`:
    /// `{"when": [<1 to 16 conditions in when's shape>], "subject": "<id>",
    /// "reviewer": "<id>"}`. Each condition is read on the last pass of its node,
    /// and `workflow::status` reports `acceptance`: `accepted` only when the run
    /// completed, every condition holds, every loop `output` rests on ended on its
    /// condition, and `reviewer` (a session node that reads `subject` whole and
    /// that a condition reads) and `subject` both ended done; `conditions_met` the same with no reviewer
    /// named; else `not_accepted`, with `unmet` saying why. Subject, reviewer and
    /// each condition's node are read by `output`, directly or through other
    /// nodes; subject and reviewer are named together and are not function or
    /// fanout nodes. Name the passing answer (`"equals": "pass"`): a condition
    /// such as `"not_equals": "fail"` also accepts a reviewer that answered `unsure`.
    accept: Option<AcceptSpec>,
}

/// One sub-agent session. Its opening message is `task`, followed by its input
/// as JSON, fenced as untrusted data. A node with `call` runs a function instead.
#[derive(Deserialize, JsonSchema)]
struct Node {
    /// What this node does: the text of its opening message, where the
    /// instructions go. Required unless the node has `call`.
    #[serde(default)]
    task: Option<String>,
    /// The node(s) whose result this node receives; it runs after them. One id
    /// delivers that result as is (a text node arrives as a JSON string, a
    /// fanout node as the array of its copies' results); `"<id>.<path>"`
    /// delivers one field of that node's JSON result (the node needs `schema`,
    /// declaring the field; `null` when the result lacks it); an array delivers
    /// an object keyed by each entry as written. Omit it to receive the run
    /// `input`. On a `fanout` node the value arrives under `input`, beside
    /// `fanout_item` (and `original_item` and `index` on a fanout that follows
    /// another).
    reads: Option<NodeRefs>,
    /// One copy of this node runs per element of an array: `"<id>.<path>"` names
    /// an array in that node's JSON result (that node needs `schema`), or write
    /// the array itself. Without `reads` a copy receives its element; with
    /// `reads` it receives `{"input": <what reads delivers>, "fanout_item": <its
    /// element>}`. The node's result is the array of its copies' results, in
    /// element order. The id of another fanout node alone follows it item by
    /// item (that node needs no `schema`): copy i starts when that node's copy i
    /// is done, without waiting for its other copies, and receives
    /// `{"fanout_item": <that copy's result>, "original_item": <the element copy
    /// i of the chain's first fanout ran over>, "index": i}`, plus `input` with
    /// `reads`. When that copy ends without a result (skipped, or failed or
    /// cancelled under `on_error: "continue"`), copy i is skipped and the run
    /// goes on. `reads` must not name a fanout of the chain: it waits for every
    /// copy. In a loop body it fans out again in each pass, from that pass's
    /// array: copy i of pass k is `<id>#it<k>#<i>` (the first pass keeps
    /// `<id>#<i>`), a pass ends when every copy is done, and `own_previous` is
    /// `null`. Over a skipped node outside the loop it is skipped, which ends the
    /// loop after its first pass. Not allowed on a loop node.
    fanout: Option<Fanout>,
    /// JSON Schema, with a top-level `type`, of the JSON value this node
    /// delivers; declare every field read downstream. Omit it for a text node.
    schema: Option<Map<String, Value>>,
    /// Omit to run this node on your own model. Otherwise a model id registered
    /// on this engine (discover them with `router::models::list`); an
    /// unregistered id is refused at start.
    model: Option<String>,
    /// Provider override; defaults to the routed provider for the model. Only
    /// with `model` or `profile`.
    provider: Option<String>,
    /// The harness that runs this node's agent, an id of
    /// `harness::harnesses::list` such as `claude-code`; omit it, or write `iii`,
    /// for iii's own loop. Its agent works with the person's own permissions
    /// there, so a call from an agent turn is refused (use `harness::spawn`), and
    /// so are what it would ignore: `functions`, `profile`, `system_prompt`,
    /// `schema`, `read_only`, a provider-native `effort`, `default_functions` and a
    /// run budget.
    /// `model` is one of `harness::harnesses::models { harness }`; omit it for
    /// that harness's default. The result is the text of the agent's last reply.
    harness: Option<String>,
    /// Agent profile id (`directory::agents::*`: lowercase letters, digits, `-`
    /// and `_`, at most 64 characters), sent as the harness `options.agent`. The
    /// profile supplies the system prompt, so `system_prompt` must be omitted,
    /// and a model it pins (also through `extends`) wins over `model`. The
    /// profile grants no permissions: `functions` still decides them.
    profile: Option<String>,
    /// System prompt appended to the child's built-in identity prompt.
    system_prompt: Option<String>,
    /// Child dispatch policy: an allow-list array, a single string, or
    /// `{ "allow": [...], "deny": [...] }`; omit to inherit `default_functions`.
    /// Narrowed to what your session may call.
    functions: Option<Value>,
    /// Absolute folder the node's session runs in, in place of the caller's
    /// folder. It must lie inside the caller's folder (symlinks resolved), which
    /// is checked once, at start; a run without a caller folder cannot set it.
    /// Fanout copies and loop passes share it.
    filesystem_root: Option<String>,
    /// Bounded do-while loop carried by this node (the loop node): this node and
    /// its `body` run again, as new sessions, while `while` holds on this node's
    /// result. Outside the loop a node can read only this node, and readers get
    /// its last pass; `output` may also name a body node, which returns its last
    /// pass (`null` when that pass failed). Put the loop node in `output`, or
    /// read it from a later node. A body node may fan out; the loop node may not.
    /// After the run, a result that still meets `while` means the loop gave up:
    /// the repeats ran out, `stall` ended it, or a node of the last pass failed
    /// (see `failed_nodes`). Any other value means the condition stopped holding. The
    /// pass count is the number of `<id>#it<k>` uids in `nodes`, plus one. Say in
    /// the `task` of each node of the loop how to use `loop_previous` (for
    /// example: fix every finding in it), and in a body node whose result is the
    /// work itself, to build on `own_previous`, its own result of the previous
    /// pass.
    #[serde(rename = "loop")]
    loop_spec: Option<LoopSpec>,
    /// Display name, at most 80 characters: the node session's title (a fanout
    /// copy gets ` #<i>`) and the node's entry in `workflow::status` details.
    label: Option<String>,
    /// Group name, at most 80 characters; `workflow::status` counts the nodes of
    /// each phase (total, done, failed, running).
    phase: Option<String>,
    /// Milliseconds an attempt may run, wall clock from its send (harness queue
    /// wait and parked time included; checked once a minute). At least 1000;
    /// defaults to the worker's `default_pending_timeout_ms`. Fanout copies use
    /// the node's value.
    timeout_ms: Option<u64>,
    /// Refires after a timeout, each in a new session; a failed turn is not
    /// refired (see `read_only`). At most 10; the default refires once, and a
    /// refire repeats the node's side effects. `0` fails the node at its first
    /// timeout.
    retries: Option<u32>,
    /// `true`: the node has no side effects, so a turn that fails on a
    /// transient provider failure is continued once, in the same session, a
    /// minute later, within what is left of `timeout_ms`. The worker neither
    /// checks nor enforces it (`functions` still decides what the node may
    /// call). Default `false`: such a turn fails the node.
    read_only: Option<bool>,
    /// `"fail"` (default): a failed or cancelled node fails the run when the
    /// output needs it. `"continue"` (default on a fanout that follows another
    /// or is followed by one, so a failed copy drops its item): it counts as
    /// finished with a `null` result, so readers still run and the run can
    /// complete; the error stays in `node_errors`. A copy of a fanout that
    /// follows it is skipped, not run on `null`. Retries run first; a run abort
    /// still cancels everything.
    on_error: Option<OnError>,
    /// Run this node only when a condition holds on another node's result, in
    /// `loop.while`'s shape: `{"field": "<id>.<path>", <one operator>}`, for
    /// example `{"field": "triage.risk", "equals": "high"}`. The node runs after
    /// `<id>`, which needs a `schema` that declares the field and lists it in
    /// `required`. When the condition does not hold (also when `<id>` has no
    /// result: it failed under `on_error: "continue"`, or was skipped), the node
    /// is `skipped`: it never runs, it is not a failure, and its readers receive
    /// `null` (a fanout node too). For if/else, give two nodes opposite
    /// conditions. Not allowed on a node of a loop.
    when: Option<LoopCondition>,
    /// `true`: this node is skipped too when a node it reads (or gates on) was
    /// skipped, so a skip passes down a chain. Default `false`: the node runs
    /// and receives `null` for the skipped node. A fanout over a skipped node is
    /// always skipped, and so is a `call` node outside a loop that reads one. Not
    /// allowed on a node of a loop.
    skip_if_read_skipped: Option<bool>,
    /// A function node, in place of `task`: `{"function_id": "fp::uniqBy",
    /// "args": {"path": "/id"}}` calls an fp value transform with `args` plus
    /// `"value": <the node's input>` and stores its response (`{"value": …}`) as
    /// the node's JSON result, checked against `schema`. `"at": "/input"` (a JSON
    /// pointer, or an array of them) passes the value there instead: a body node of
    /// a loop gets `{"input", "loop_previous", "own_previous"}`, the loop node has
    /// no `own_previous`. No session, no tokens:
    /// it settles in the tick. It takes no `task`, `model`, `profile`,
    /// `provider`, `harness`, `system_prompt`, `functions`, `filesystem_root`,
    /// `timeout_ms`, `retries`, `read_only` or `effort`. From an agent turn the function
    /// must be one your session may call. Outside a loop it is skipped when a node
    /// it reads was skipped, since a transform cannot take `null`, even with
    /// `skip_if_read_skipped: false`. In a loop it reads `null` there.
    call: Option<CallSpec>,
    /// Reasoning effort of the node's session: `off`, `minimal`, `low`, `medium`,
    /// `high` or `xhigh` (the provider maps a level the model lacks), or a
    /// provider-native string such as `max`, sent under the node's `provider` (so a
    /// node whose provider is not known here must set `provider`). At most 80
    /// characters. Omit it, or write `default`, to use the profile's
    /// `reasoning_effort`, else the provider default. Fanout copies, loop passes and
    /// retries keep it.
    effort: Option<String>,
}

/// A node id, or an array of node ids.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum NodeRefs {
    One(String),
    Many(Vec<String>),
}

impl NodeRefs {
    fn ids(&self) -> &[String] {
        match self {
            NodeRefs::One(id) => std::slice::from_ref(id),
            NodeRefs::Many(ids) => ids,
        }
    }
}

/// `"<id>.<path to an array>"`, the id of a fanout node to follow item by item,
/// or the array itself.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum Fanout {
    Path(String),
    Items(Vec<Value>),
}

impl JsonSchema for StartRequest {
    fn schema_name() -> String {
        "StartRequest".to_string()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        RequestWire::json_schema(generator)
    }
}

/// Copy-pasteable shape appended to every shape and parse error.
const SHAPE_HINT: &str = "Shape: {\"nodes\":{\"a\":{\"task\":\"<what a does>\"},\"b\":{\"task\":\"<what b \
    does>\",\"reads\":\"a\"}},\"input\":<any JSON>}.\n\
    Node keys: task (required unless call), reads, fanout, schema, model, profile, provider, harness, \
    system_prompt, functions, filesystem_root, loop, label, phase, timeout_ms, retries, \
    read_only, on_error, when, skip_if_read_skipped, call, effort. A node with `call` runs an \
    fp transform on its input and takes no `task`.\n\
    Top-level keys: nodes (required), input, output, max_concurrency, default_functions, \
    idempotency_key, title, max_total_tokens, max_cost_usd, objective, max_parallel, from_run, \
    accept.\n\
    Omit `model` to run a node on your own model. Omit `output` to return every node no other \
    node reads.";

// The hook stamps the two `caller_*` keys, so they are known but not advertised.
const TOP_KEYS: &[&str] = &[
    "nodes",
    "input",
    "output",
    "max_concurrency",
    "default_functions",
    "idempotency_key",
    "notify",
    "caller_session_id",
    "caller_fs_root",
    "title",
    "from_run",
    "max_total_tokens",
    "max_cost_usd",
    "objective",
    "max_parallel",
    "accept",
];
const NODE_KEYS: &[&str] = &[
    "task",
    "reads",
    "fanout",
    "schema",
    "model",
    "profile",
    "provider",
    "harness",
    "system_prompt",
    "functions",
    "filesystem_root",
    "loop",
    "label",
    "phase",
    "timeout_ms",
    "retries",
    "read_only",
    "on_error",
    "when",
    "skip_if_read_skipped",
    "call",
    "effort",
];
const MAX_LISTED_IDS: usize = 20;

const DEFINITION_REMOVED: &str = "`definition` was removed: put `nodes`, `output`, \
    `max_concurrency` and `default_functions` at the top level";
const AGENT_OBJECT_REMOVED: &str = "`agent` was removed: put `model`, `profile`, `provider`, \
    `system_prompt`, `functions` and `filesystem_root` on the node; `agent.output` \
    {\"type\":\"json\",\"schema\":S} is now \"schema\": S";
const AGENT_STRING_REMOVED: &str = "`agent` was removed: a profile id goes in \"profile\":\"x\"";
const INPUT_REMOVED: &str = "a node has no `input`. The run's `input` sits beside `nodes` and \
    reaches every node without `reads`; node-specific text goes in `task`. (Old shape: \
    `input.template` is `task`, `input.from` \"node:x\" is \"reads\":\"x\".)";
const DEPENDS_ON_REMOVED: &str =
    "`depends_on` is not a node field: `reads` orders the nodes and delivers the result";
const NODE_OUTPUT: &str = "`output` is not a node field: a JSON result takes \"schema\": <JSON \
    Schema>; the run's `output` sits beside `nodes`";

fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// The JSON types a known key accepts (as `json_type` names them) and how a
/// message describes them. `None` for a key of any type.
fn key_type(key: &str) -> Option<(&'static [&'static str], &'static str)> {
    const STRING: &[&str] = &["a string"];
    const IDS: &[&str] = &["a string", "an array"];
    const POLICY: &[&str] = &["a string", "an array", "an object"];
    const OBJECT: &[&str] = &["an object"];
    const NUMBER: &[&str] = &["a number"];
    const BOOL: &[&str] = &["a boolean"];
    Some(match key {
        "task" | "model" | "provider" | "profile" | "system_prompt" | "filesystem_root"
        | "label" | "phase" | "idempotency_key" | "caller_session_id" | "caller_fs_root"
        | "title" | "effort" | "objective" | "harness" => (STRING, "a string"),
        "from_run" => (STRING, "a run id string"),
        "reads" | "output" => (IDS, "a node id or an array of ids"),
        "fanout" => (
            IDS,
            "\"<id>.<path to an array>\", a fanout node id, or an array of values",
        ),
        "schema" => (OBJECT, "a JSON Schema object"),
        "functions" | "default_functions" => (
            POLICY,
            "an allow-list array, a string, or {\"allow\":[…],\"deny\":[…]}",
        ),
        "loop" | "notify" | "when" | "accept" => (OBJECT, "an object"),
        "timeout_ms" | "retries" | "max_concurrency" => (NUMBER, "a non-negative integer"),
        "max_total_tokens" | "max_parallel" => (NUMBER, "a positive integer"),
        "max_cost_usd" => (NUMBER, "a positive number"),
        "on_error" => (STRING, "\"fail\" or \"continue\""),
        "read_only" | "skip_if_read_skipped" => (BOOL, "true or false"),
        "call" => (OBJECT, "{\"function_id\":\"fp::…\",\"args\":{…}}"),
        _ => return None,
    })
}

/// `None` when `val` has a JSON type `key` accepts, else the message tail.
fn type_problem(key: &str, val: &Value) -> Option<String> {
    let (types, expected) = key_type(key)?;
    let found = json_type(val);
    if !types.contains(&found) {
        return Some(format!("`{key}` must be {expected}, not {found}"));
    }
    // Every number key but `max_cost_usd` is an integer; the typed parse would
    // refuse -1 or 1.5 without naming the key.
    if found == "a number" && key != "max_cost_usd" && val.as_u64().is_none() {
        return Some(format!("`{key}` must be {expected}, not {val}"));
    }
    // The harness refuses a send whose `allow` or `deny` is not an id array, and a
    // capped run adds its own entries to `deny`.
    if let Some(policy) = val.as_object().filter(|_| key.ends_with("functions")) {
        for field in ["allow", "deny"] {
            if let Some(list) = policy.get(field).filter(|l| {
                !l.as_array()
                    .is_some_and(|ids| ids.iter().all(Value::is_string))
            }) {
                return Some(format!(
                    "`{key}.{field}` must be an array of function ids, not {list}"
                ));
            }
        }
    }
    let ids = matches!(key, "reads" | "output");
    let bad = val
        .as_array()
        .and_then(|a| a.iter().find(|e| ids && !e.is_string()))?;
    Some(format!(
        "`{key}` must be {expected}, not an array holding {}",
        json_type(bad)
    ))
}

/// An object that holds a node key: a node written in the wrong place.
fn looks_like_node(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        ["task", "reads", "agent", "input", "call"]
            .iter()
            .any(|k| o.contains_key(*k))
    })
}

fn list_ids(ids: &[&str]) -> String {
    let shown = ids[..ids.len().min(MAX_LISTED_IDS)].join(", ");
    match ids.len().saturating_sub(MAX_LISTED_IDS) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// A removed-key recipe, said once for every node that needs it.
#[derive(Default)]
struct Recipes(Vec<(&'static str, Vec<String>)>);

impl Recipes {
    fn add(&mut self, recipe: &'static str, node: &str) {
        match self.0.iter_mut().find(|(r, _)| *r == recipe) {
            Some((_, nodes)) => nodes.push(node.to_string()),
            None => self.0.push((recipe, vec![node.to_string()])),
        }
    }

    fn report(self, p: &mut Vec<String>) {
        for (recipe, nodes) in self.0 {
            p.push(match nodes.len() {
                1 => format!("{recipe} (node `{}`)", nodes[0]),
                n => format!("{recipe} (node `{}` and {} more)", nodes[0], n - 1),
            });
        }
    }
}

/// Stage A: collect EVERY shape problem of the raw request in one pass, so a
/// caller fixes them all at once. The typed parse and `validate_def` run after.
fn collect_problems(v: &Value) -> Vec<String> {
    let mut p = Vec::new();
    let Some(top) = v.as_object() else {
        p.push(format!(
            "the request must be an object {{\"nodes\":{{…}}}}, not {}",
            json_type(v)
        ));
        return p;
    };
    // First: the lenient parse would otherwise leave the agent waiting for a reply
    // that never comes.
    if top.get("reply_to").is_some() {
        p.push(
            "`reply_to` was removed: drop it, then make the `harness::observe` call this \
             function's `next` gives and end your turn (workers: `notify`)"
                .to_string(),
        );
    }
    let mut level: BTreeMap<&str, &Value> = top
        .iter()
        .filter(|(k, v)| !v.is_null() && k.as_str() != "reply_to")
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    // Check inside a removed wrapper too, so one refusal names every moved key.
    let mut wrapped = false;
    for wrapper in ["definition", "workflow"] {
        let Some(inner) = level.remove(wrapper) else {
            continue;
        };
        if !wrapped {
            p.push(DEFINITION_REMOVED.to_string());
            wrapped = true;
        }
        for (k, v) in inner.as_object().into_iter().flatten() {
            if !v.is_null() {
                level.entry(k.as_str()).or_insert(v);
            }
        }
    }

    let mut typed_ok: BTreeSet<&str> = BTreeSet::new();
    for (&k, &val) in &level {
        // The engine adds its own `_`-prefixed metadata (`_caller_worker_id`) to every
        // payload; it is not part of the request.
        if k.starts_with('_') {
            continue;
        }
        if k == "version" {
            p.push("`version` was removed: drop it".to_string());
        } else if TOP_KEYS.contains(&k) {
            if k == "output" && val.get("from").is_some() {
                p.push(
                    "`output` is a node id or an array of ids, for example \"output\":\"report\", \
                     not {\"from\":…}"
                        .to_string(),
                );
            } else if let Some(problem) = type_problem(k, val) {
                p.push(problem);
            } else {
                typed_ok.insert(k);
            }
        } else if looks_like_node(val) {
            p.push(format!(
                "`{k}` looks like a node written beside `nodes`: move it inside `nodes`"
            ));
        } else if NODE_KEYS.contains(&k) {
            p.push(format!(
                "`{k}` is a node field: put it inside a node under `nodes`"
            ));
        } else {
            p.push(format!("unknown top-level field `{k}`"));
        }
    }

    let mut ids: Vec<&str> = Vec::new();
    let mut nodes: Vec<(&str, &Value)> = Vec::new();
    match level.get("nodes") {
        None => p.push(
            "missing `nodes`: an object keyed by node id, {\"<id>\":{\"task\":\"…\"}}".to_string(),
        ),
        Some(Value::Object(n)) if n.is_empty() => {
            p.push("`nodes` is empty: add at least one node".to_string())
        }
        Some(Value::Object(n)) => {
            for (id, node) in n {
                if id.contains(['#', '.', '/']) {
                    p.push(format!("node id `{id}` must not contain `#`, `.` or `/`"));
                } else if TOP_KEYS.contains(&id.as_str())
                    && node.get("task").is_none()
                    && node.get("call").is_none()
                {
                    p.push(format!(
                        "`{id}` is a top-level field written inside `nodes`: close `nodes` first"
                    ));
                } else {
                    ids.push(id);
                    nodes.push((id, node));
                }
            }
        }
        Some(other) => p.push(format!(
            "`nodes` must be an object keyed by node id, not {}",
            json_type(other)
        )),
    }

    let mut recipes = Recipes::default();
    for (id, node) in nodes {
        collect_node_problems(id, node, &ids, &mut recipes, &mut p);
    }
    recipes.report(&mut p);

    if typed_ok.contains("output") {
        let out = level["output"];
        if out.as_array().is_some_and(Vec::is_empty) {
            p.push(
                "`output` must name a node; omit it to return every node no other node reads"
                    .to_string(),
            );
        }
        for id in out
            .as_array()
            .map_or_else(|| vec![out], |a| a.iter().collect())
            .into_iter()
            .filter_map(Value::as_str)
        {
            if let Some(bare) = id.strip_prefix("node:") {
                p.push(format!("`output`: write the bare id `{bare}`, not `{id}`"));
            } else if !ids.is_empty() && !ids.contains(&id) {
                p.push(format!(
                    "`output` names `{id}`, which is not a node (nodes: {})",
                    list_ids(&ids)
                ));
            }
        }
    }
    p
}

/// The run input named where a node is expected (`input`, `run_input`, or a
/// path into them), when no node has that id.
fn names_run_input(entry: &str, ids: &[&str]) -> bool {
    let base = entry.split('.').next().unwrap_or(entry);
    (matches!(base, "input" | "run_input") || entry == "workflow.input") && !ids.contains(&base)
}

fn collect_node_problems(
    id: &str,
    node: &Value,
    ids: &[&str],
    recipes: &mut Recipes,
    p: &mut Vec<String>,
) {
    let Some(n) = node.as_object() else {
        p.push(format!(
            "node `{id}` must be an object {{\"task\":\"…\"}}, not {}",
            json_type(node)
        ));
        return;
    };
    let get = |k: &str| n.get(k).filter(|v| !v.is_null());
    let mut typed_ok: BTreeSet<&str> = BTreeSet::new();
    for (k, val) in n.iter().filter(|(_, v)| !v.is_null()) {
        let k = k.as_str();
        match k {
            "agent" if val.is_string() => recipes.add(AGENT_STRING_REMOVED, id),
            "agent" => recipes.add(AGENT_OBJECT_REMOVED, id),
            "input" => recipes.add(INPUT_REMOVED, id),
            "depends_on" => recipes.add(DEPENDS_ON_REMOVED, id),
            "output" => recipes.add(NODE_OUTPUT, id),
            "max_concurrency" | "idempotency_key" | "notify" | "max_total_tokens"
            | "max_cost_usd" => p.push(format!(
                "node `{id}`: `{k}` is a top-level field: put it beside `nodes`"
            )),
            "default_functions" => p.push(format!(
                "node `{id}`: on a node the field is `functions`; `default_functions` sits \
                 beside `nodes`"
            )),
            "task" => {}
            "fanout" if val.get("over").is_some() => p.push(format!(
                "node `{id}`: `fanout` is a string, \"<id>.<path to an array>\" or a fanout node \
                 id, or an array of values, not {{\"over\":…}}"
            )),
            _ if NODE_KEYS.contains(&k) => match type_problem(k, val) {
                Some(problem) => p.push(format!("node `{id}`: {problem}")),
                None => {
                    typed_ok.insert(k);
                }
            },
            _ if looks_like_node(val) => p.push(format!(
                "node `{id}`: `{k}` looks like a node written inside `{id}`; close `{id}` first: \
                 nodes are siblings under `nodes`"
            )),
            _ => p.push(format!("node `{id}`: unknown field `{k}`")),
        }
    }

    let has_task = get("task")
        .and_then(Value::as_str)
        .is_some_and(|t| !t.trim().is_empty());
    if !has_task && get("input").is_none() && get("call").is_none() {
        p.push(format!(
            "node `{id}`: missing `task`, the text that tells this node what to do"
        ));
    }
    if get("call").is_some() {
        call_problems(id, n, typed_ok.contains("call"), p);
    } else {
        p.extend(foreign::node_problems(id, n));
    }

    if typed_ok.contains("reads") {
        let reads = get("reads").unwrap();
        let entries: Vec<&str> = match reads.as_array() {
            Some(a) => a.iter().filter_map(Value::as_str).collect(),
            None => reads.as_str().into_iter().collect(),
        };
        if reads.as_array().is_some_and(Vec::is_empty) {
            p.push(format!(
                "node `{id}`: `reads` is an empty array: name a node, or omit `reads` to receive \
                 the run `input`"
            ));
        }
        for entry in entries {
            let base = entry.split('.').next().unwrap_or(entry);
            if let Some(bare) = entry.strip_prefix("node:") {
                p.push(format!(
                    "node `{id}`: write the bare id `{bare}`, not `{entry}`"
                ));
            } else if names_run_input(entry, ids) {
                p.push(run_input_problem(id));
            } else if !ids.contains(&base) {
                p.push(format!(
                    "node `{id}`: `reads` names `{base}`, which is not a node (nodes: {}). Omit \
                     `reads` to receive the run `input`",
                    list_ids(ids)
                ));
            } else if entry.split('.').any(str::is_empty) {
                p.push(format!(
                    "node `{id}`: `reads` \"{entry}\" has an empty path segment: write \
                     \"{base}\" or \"{base}.<field>\""
                ));
            }
        }
    }

    if typed_ok.contains("fanout") {
        match get("fanout").unwrap() {
            Value::Array(items) if items.is_empty() => p.push(format!(
                "node `{id}`: `fanout` is an empty array, so no copy would run: list at least one \
                 element, or drop `fanout`"
            )),
            Value::String(path) if path.trim_start().starts_with('[') => p.push(format!(
                "node `{id}`: `fanout` holds an array written as a string: write the array itself"
            )),
            Value::String(path) => {
                let base = path.split('.').next().unwrap_or(path);
                if let Some(bare) = path.strip_prefix("node:") {
                    p.push(format!(
                        "node `{id}`: write the bare id `{bare}`, not `{path}`"
                    ));
                } else if names_run_input(path, ids) {
                    p.push(run_input_problem(id));
                } else if !ids.contains(&base) {
                    p.push(format!(
                        "node `{id}`: `fanout` names `{base}`, which is not a node (nodes: {})",
                        list_ids(ids)
                    ));
                }
            }
            _ => {}
        }
    }

    if typed_ok.contains("schema") {
        match get("schema").unwrap().get("type").and_then(Value::as_str) {
            Some("json") => p.push(format!(
                "node `{id}`: `schema` is the JSON Schema itself: use the inner `schema` value, or \
                 {{\"type\":\"object\"}} for any object"
            )),
            Some("text") => p.push(format!("node `{id}`: omit `schema` for a text node")),
            _ => {}
        }
    }

    // `lower` reads a blank `model` or `provider` as omitted, so they count as omitted here too.
    let no_model = get("model").is_none_or(|m| m.as_str().is_some_and(|m| m.trim().is_empty()));
    let has_provider =
        get("provider").is_some_and(|v| v.as_str().is_none_or(|s| !s.trim().is_empty()));
    if has_provider && no_model && get("profile").is_none() && get("call").is_none() {
        p.push(format!(
            "node `{id}`: `provider` needs `model`; name the model, or drop `provider` to run on \
             your own model"
        ));
    }
}

/// Keys a function node refuses: they configure a model session it does not have.
const NOT_ON_CALL: &[&str] = &[
    "task",
    "model",
    "profile",
    "provider",
    "harness",
    "system_prompt",
    "functions",
    "filesystem_root",
    "timeout_ms",
    "retries",
    "read_only",
    "effort",
];

/// The shape problems of a node with `call`; `typed` when `call` is an object.
fn call_problems(id: &str, n: &Map<String, Value>, typed: bool, p: &mut Vec<String>) {
    let mixed: Vec<String> = NOT_ON_CALL
        .iter()
        .filter(|k| n.get(**k).is_some_and(|v| !v.is_null()))
        .map(|k| format!("`{k}`"))
        .collect();
    if !mixed.is_empty() {
        p.push(format!(
            "node `{id}`: a `call` node runs a function, not a model session: remove {}",
            mixed.join(", ")
        ));
    }
    if let Some(t) = n
        .get("schema")
        .and_then(|s| s.get("type"))
        .filter(|t| t.as_str() != Some("object"))
    {
        p.push(format!(
            "node `{id}`: a `call` node's result is {{\"value\": …}}, so its `schema` must \
             describe an object, not type {t}: put the value's schema under `properties.value`"
        ));
    }
    let Some(call) = n.get("call").and_then(Value::as_object).filter(|_| typed) else {
        return;
    };
    for k in call
        .keys()
        .filter(|k| !matches!(k.as_str(), "function_id" | "args" | "at"))
    {
        p.push(format!(
            "node `{id}`: unknown `call` field `{k}` (fields: function_id, args, at)"
        ));
    }
    let pointer = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.is_empty() || s.starts_with('/'))
    };
    let at_ok = match call.get("at") {
        None | Some(Value::Null) => true,
        Some(Value::Array(ps)) => !ps.is_empty() && ps.iter().all(pointer),
        Some(at) => pointer(at),
    };
    if !at_ok {
        p.push(format!(
            "node `{id}`: `call.at` must be a JSON pointer into the node's input (\"\" or \
             starting with \"/\", for example \"/input\"), or a non-empty array of them"
        ));
    }
    if !call
        .get("function_id")
        .and_then(Value::as_str)
        .is_some_and(|f| !f.trim().is_empty())
    {
        p.push(format!(
            "node `{id}`: `call.function_id` must name the function to run, for example \
             \"fp::compact\""
        ));
    }
    match call.get("args") {
        None | Some(Value::Null) => {}
        Some(Value::Object(args)) if args.contains_key("value") => p.push(format!(
            "node `{id}`: `call.args.value` is where the node's input goes: remove it and name \
             the source in `reads`"
        )),
        Some(Value::Object(_)) => {}
        Some(other) => p.push(format!(
            "node `{id}`: `call.args` must be an object, not {}",
            json_type(other)
        )),
    }
}

fn run_input_problem(id: &str) -> String {
    format!(
        "node `{id}`: the run `input` is not a node. A node without `reads` or `fanout` receives \
         it; `reads` takes node results, and `fanout` takes a node's array or an array written in \
         place"
    )
}

fn format_problems(problems: &[String]) -> String {
    let n = problems.len();
    let mut s = format!(
        "workflow::start: {n} problem{}:",
        if n == 1 { "" } else { "s" }
    );
    for pr in problems {
        s.push_str("\n  - ");
        s.push_str(pr);
    }
    s.push('\n');
    s.push_str(SHAPE_HINT);
    s
}

impl<'de> Deserialize<'de> for StartRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let mut v = Value::deserialize(deserializer)?;
        // A caller whose transport sends every argument as text writes the
        // list as its JSON; the harness leaves it, since a string is valid here.
        if let Some(text) = v.get("output").and_then(Value::as_str)
            && v["nodes"].get(text).is_none()
            && let Ok(ids) = serde_json::from_str::<Vec<String>>(text)
        {
            v["output"] = json!(ids);
        }
        let problems = collect_problems(&v);
        if !problems.is_empty() {
            return Err(D::Error::custom(format_problems(&problems)));
        }
        serde_json::from_value::<RequestWire>(v)
            .map(lower)
            .map_err(|e| D::Error::custom(format!("workflow::start: {e}.\n{SHAPE_HINT}")))
    }
}

/// Build the stored definition from a request that passed the shape pass. Pure.
fn lower(w: RequestWire) -> StartRequest {
    fn node_ref(id: &str) -> String {
        format!("node:{id}")
    }
    // Nodes another node names in `reads`, `fanout` or `when`; the rest are the default output.
    let mut read: BTreeSet<&str> = BTreeSet::new();
    for (id, n) in &w.nodes {
        let fanout_src = match &n.fanout {
            Some(Fanout::Path(path)) => path.split('.').next(),
            _ => None,
        };
        let reads = n
            .reads
            .iter()
            .flat_map(NodeRefs::ids)
            .map(|r| r.split('.').next().unwrap_or(r));
        let gate = n.when.as_ref().and_then(|c| c.field.split('.').next());
        read.extend(
            reads
                .chain(fanout_src)
                .chain(gate)
                .filter(|r| *r != id.as_str()),
        );
    }
    let unread: Vec<&String> = w
        .nodes
        .keys()
        .filter(|id| !read.contains(id.as_str()))
        .collect();
    let output = match &w.output {
        Some(NodeRefs::One(id)) => OutputFrom::One(node_ref(id)),
        Some(NodeRefs::Many(ids)) => OutputFrom::Many(ids.iter().map(|id| node_ref(id)).collect()),
        None => {
            // Every node is read, so the reads form a cycle that `validate_def`
            // refuses; name the nodes outside any loop body.
            let in_body: BTreeSet<&String> = w
                .nodes
                .values()
                .filter_map(|n| n.loop_spec.as_ref())
                .flat_map(|l| &l.body)
                .collect();
            let mut out = unread;
            if out.is_empty() {
                out = w.nodes.keys().filter(|id| !in_body.contains(id)).collect();
            }
            if out.is_empty() {
                out = w.nodes.keys().collect();
            }
            match out.as_slice() {
                [one] => OutputFrom::One(node_ref(one)),
                many => OutputFrom::Many(many.iter().map(|id| node_ref(id)).collect()),
            }
        }
    };
    // A stage of an item-by-item chain drops its item on failure unless it says "fail".
    let stages: BTreeSet<String> = w
        .nodes
        .iter()
        .filter_map(|(id, n)| match &n.fanout {
            Some(Fanout::Path(src)) if w.nodes.get(src).is_some_and(|s| s.fanout.is_some()) => {
                Some([id.clone(), src.clone()])
            }
            _ => None,
        })
        .flatten()
        .collect();

    let nodes = w
        .nodes
        .into_iter()
        .map(|(id, n)| {
            let from = match (&n.reads, &n.fanout) {
                (Some(NodeRefs::One(r)), _) => InputFrom::One(node_ref(r)),
                (Some(NodeRefs::Many(rs)), _) => {
                    InputFrom::Many(rs.iter().map(|r| node_ref(r)).collect())
                }
                (None, Some(_)) => "fanout_item".into(),
                (None, None) => "run_input".into(),
            };
            let fanout = n.fanout.map(|f| match f {
                Fanout::Path(path) => FanoutSpec {
                    over: format!("node:{path}"),
                    items: None,
                },
                Fanout::Items(items) => FanoutSpec {
                    over: String::new(),
                    items: Some(items),
                },
            });
            // A function node's result is JSON, so paths, fanouts and loops can read it.
            let output = match n.schema {
                Some(s) => Some(json!({ "type": "json", "schema": s })),
                None => n.call.is_some().then(|| json!({ "type": "json" })),
            };
            let node = NodeDef {
                agent: AgentSpec {
                    model: n.model.filter(|m| !m.trim().is_empty()).unwrap_or_default(),
                    profile: n.profile,
                    provider: n.provider.filter(|p| !p.trim().is_empty()),
                    harness: foreign::named(n.harness.as_deref()).map(str::to_string),
                    system_prompt: n.system_prompt,
                    functions: n.functions,
                    output,
                    filesystem_root: n.filesystem_root,
                    // `default` means unset, as harness profiles read it.
                    effort: n
                        .effort
                        .map(|e| e.trim().to_string())
                        .filter(|e| !e.eq_ignore_ascii_case("default")),
                },
                input: InputSpec {
                    from,
                    template: n.call.is_none().then(|| n.task.unwrap_or_default()),
                },
                depends_on: Vec::new(),
                fanout,
                timeout_ms: n.timeout_ms,
                retries: n.retries,
                read_only: n.read_only.unwrap_or(false),
                on_error: n.on_error.unwrap_or(if stages.contains(&id) {
                    OnError::Continue
                } else {
                    OnError::Fail
                }),
                label: n.label,
                phase: n.phase,
                loop_spec: n.loop_spec,
                when: n.when,
                skip_if_read_skipped: n.skip_if_read_skipped.unwrap_or(false),
                call: n.call,
            };
            (id, node)
        })
        .collect();

    let mut definition = WorkflowDef {
        version: SUPPORTED_DEF_VERSION,
        nodes,
        output: OutputRef { from: output },
        default_functions: w.default_functions,
        max_concurrency: w.max_concurrency,
        accept: w.accept,
    };
    add_read_dependencies(&mut definition);
    StartRequest {
        definition,
        input: w.input,
        idempotency_key: w.idempotency_key,
        notify: w.notify,
        caller_session_id: w.caller_session_id,
        caller_fs_root: w.caller_fs_root,
        title: w
            .title
            .map(|t| {
                t.trim()
                    .chars()
                    .take(MAX_TITLE_CHARS)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .filter(|t| !t.is_empty()),
        from_run: w
            .from_run
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty()),
        budget: (w.max_total_tokens.is_some()
            || w.max_cost_usd.is_some()
            || w.objective.is_some()
            || w.max_parallel.is_some())
        .then_some(crate::budget::RunBudget {
            max_total_tokens: w.max_total_tokens,
            max_cost_usd: w.max_cost_usd,
            objective: w.objective,
            max_parallel: w.max_parallel,
        }),
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StartResponse {
    pub run_id: String,
    /// For an agent caller: the `harness::observe` call that delivers the run's
    /// outcome to this session. Make it exactly as given, then end the turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Value>,
    /// With an objective that earlier runs already have: its limits and what
    /// is left, as `workflow::status` `budget` reads them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<crate::budget::BudgetStatus>,
}

/// How long the `next` observer waits: an hour under the run's retention, so an
/// observer that expires always finds its run still stored.
const NEXT_EXPIRES_IN_MS: i64 = super::sweep::TERMINAL_RETENTION_MS - 3_600_000;

/// What the `next` observer's notification says to a person: the run's title when it
/// has one, never its id (the `label` keeps the id for the agent). Pure.
fn next_action(title: Option<&str>) -> String {
    match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(title) => format!("Workflow finished: {title}"),
        None => "Workflow finished".to_string(),
    }
}

/// The start response; `next` only for a hook-stamped agent caller. Pure.
fn start_response(
    run_id: String,
    caller_session_id: Option<&str>,
    title: Option<&str>,
) -> StartResponse {
    let next = caller_session_id.map(|_| {
        json!({
            "call": "harness::observe",
            "arguments": {
                "function_id": crate::events::ON_RUN_COMPLETED_FN,
                "args": { "run_id": run_id },
                "label": format!("workflow {run_id}"),
                "action": next_action(title),
                "lifecycle": { "expires_in_ms": NEXT_EXPIRES_IN_MS },
            },
            "then": format!(
                "END YOUR TURN after this call; do not poll workflow::status. The outcome \
                 arrives as `[notification] workflow {run_id}: {{…}}`, at once if the run \
                 already ended. Text ending in `…(truncated)`, or an array ending in an \
                 `…N more entries omitted` string, is incomplete: call workflow::status once \
                 for this run. A second notification for this run is a duplicate: ignore it. \
                 If the observe is refused with UNKNOWN_RUN, the run was collected: say so \
                 and do not retry. If this call was never made (an interrupted turn), make it \
                 now. If the observer expires without firing, make this call again as given instead of \
                 reading workflow::status: a finished run replays at once."
            ),
        })
    });
    StartResponse {
        run_id,
        next,
        budget: None,
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Fold each node's `input.from` / `fanout.over` `"node:<id>"` reads and the node
/// its `when.field` names into its `depends_on` (deduped). A read is a data
/// dependency, but scheduling consults only
/// `depends_on` (see `dag::deps_done` / `ready_frontier`); aligning them here means a
/// node never fires before a node it reads, and keeps `validate_def`'s cycle check
/// honest about the graph that actually executes. Run BEFORE `validate_def`. Idempotent.
fn add_read_dependencies(def: &mut WorkflowDef) {
    for node in def.nodes.values_mut() {
        let mut refs: Vec<String> = Vec::new();
        for src in node.input.from.sources() {
            if let Some(rest) = src.strip_prefix("node:") {
                refs.push(rest.split('.').next().unwrap_or(rest).to_string());
            }
        }
        if let Some(fanout) = &node.fanout
            && let Some(rest) = fanout.over.strip_prefix("node:")
        {
            refs.push(rest.split('.').next().unwrap_or(rest).to_string());
        }
        if let Some(when) = &node.when {
            refs.extend(when.field.split('.').next().map(str::to_string));
        }
        for r in refs {
            if !node.depends_on.contains(&r) {
                node.depends_on.push(r);
            }
        }
    }
}

// Mirrors iii-directory's `validate_name`, the rule `directory::agents::get` applies
// to the id the harness resolves, so a malformed profile fails here and not mid-run.
fn is_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

/// A JSON node delivers its result with workflow-result::submit; the harness
/// lets a deny win over the allow tick::with_submit adds, so every submit fails.
/// The first such deny, described; `None` when no JSON node has one. Pure.
fn submit_blocked(def: &WorkflowDef) -> Option<String> {
    let submit = crate::functions::submit::SUBMIT_ID;
    // A function node delivers its result without a session.
    let mut sessions = def.nodes.iter().filter(|(_, n)| n.call.is_none());
    sessions.find_map(|(node_id, node)| {
        node.agent.json_output()?;
        let (policy, from) = match &node.agent.functions {
            Some(own) => (own, "its functions"),
            None => (def.default_functions.as_ref()?, "default_functions"),
        };
        // Same glob rules as the harness's deny set; a glob that does not compile makes
        // the harness deny every call, which the submit failure then reports.
        let glob = policy
            .get("deny")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|g| globset::Glob::new(g).is_ok_and(|g| g.compile_matcher().is_match(submit)))?;
        Some(format!(
            "node '{node_id}': deny entry \"{glob}\" in {from} blocks {submit}, which a JSON \
             node delivers its result with"
        ))
    })
}

/// Validate a lowered `WorkflowDef` for structural correctness. Messages use the
/// request's names (`schema`, `reads`, `fanout`, `output`), not the stored ones.
///
/// Rules:
/// 0. `version` must be supported; node count is bounded; node ids must not
///    contain the reserved separators `#`/`.`; `output.from` must name one or
///    more distinct existing nodes.
/// 1. A profile must be a profile id and excludes `agent.system_prompt`; `timeout_ms`
///    is at least 1000, `retries` at most 10, `max_concurrency` at least 1; a
///    `label` or `phase` is non-empty and at most 80 characters. A missing model is
///    the model step's concern (`handle`).
/// 2. Any node referenced by another node's `fanout.over` (strip `node:`,
///    take the part before the first `.`) MUST have `agent.output` be a JSON
///    object with `"type" == "json"`, unless that fanout follows it item by item
///    (`dag::follows`), which reads no field of it (2b is lifted too). A node
///    read by `input.from` may be text. A `node:<id>.<path>` read needs a JSON,
///    non-fanout `<id>` whose static schema declares the path (2c). Before
///    them, a follower must not read a fanout node of the chain it follows.
/// 3. The `depends_on` graph must be acyclic (and reference existing nodes).
/// 6. A `loop` is well formed (`validate_loops`): `max_repeats` 1 to 100, one
///    `while` operator, a JSON loop node whose declared schema has `while.field`
///    (and `stall.field`) of the type the operator compares (string operands in
///    its enum), a body of distinct other nodes that all feed the loop node, at
///    most one loop per node, no fanout on the loop node, and nothing outside the
///    loop reads a body node; no node of a loop declares `when` or `skip_if_read_skipped`.
///    Runs before Rule 3 and reads `depends_on` after `add_read_dependencies`.
/// 7. A `when` is well formed (`validate_when`): one operator, a field
///    `"<id>.<path>"` naming another node that is not a fanout and has a `schema`
///    declaring the path as for `loop.while`.
/// 8. A function node (`call`) calls an fp value transform, nothing else.
pub fn validate_def(def: &WorkflowDef) -> Result<(), WorkflowError> {
    // Rule 0a: supported schema version.
    if def.version != SUPPORTED_DEF_VERSION {
        return Err(WorkflowError::InvalidDef(format!(
            "unsupported definition version {} (expected {})",
            def.version, SUPPORTED_DEF_VERSION
        )));
    }

    // Rule 0b: bounded node count (untrusted input).
    if def.nodes.len() > MAX_NODES {
        return Err(WorkflowError::InvalidDef(format!(
            "the workflow has {} nodes (max {})",
            def.nodes.len(),
            MAX_NODES
        )));
    }

    // Rule 0c: node ids must not contain the reserved separators '#' (fanout item
    // index), '.' (over-path), or '/' (the run_id/node_uid storage-key separator —
    // see ids::node_result_key), any of which would mis-parse at dispatch time or
    // corrupt result-key composition.
    for node_id in def.nodes.keys() {
        if node_id.contains('#') || node_id.contains('.') || node_id.contains('/') {
            return Err(WorkflowError::InvalidDef(format!(
                "node id '{}' must not contain '#', '.', or '/'",
                node_id
            )));
        }
    }

    // Rule 0d: every output node must reference an existing node, otherwise the
    // run can never reach Completed and hangs in AwaitingNodes forever.
    let out_ids = def.output.from.node_ids();
    if out_ids.is_empty() {
        return Err(WorkflowError::InvalidDef(
            "output must name at least one node".into(),
        ));
    }
    let mut seen_out = BTreeSet::new();
    for out_id in out_ids {
        if !def.nodes.contains_key(out_id) {
            return Err(WorkflowError::InvalidDef(format!(
                "output references unknown node '{}'",
                out_id
            )));
        }
        if !seen_out.insert(out_id) {
            return Err(WorkflowError::InvalidDef(format!(
                "output lists node '{}' twice",
                out_id
            )));
        }
    }

    // Rule 1: a profile replaces the system prompt.
    for (node_id, node) in &def.nodes {
        let agent = &node.agent;
        if let Some(profile) = &agent.profile {
            if !is_profile_id(profile) {
                return Err(WorkflowError::InvalidDef(format!(
                    "node '{node_id}': profile {profile:?} is not a profile id \
                     (lowercase letters, digits, '-' and '_', at most 64 characters)"
                )));
            }
            if agent.system_prompt.is_some() {
                return Err(WorkflowError::InvalidDef(format!(
                    "node '{node_id}': profile supplies the system prompt; drop system_prompt or profile"
                )));
            }
        }
    }

    // Rule 1a: scheduling limits.
    if def.max_concurrency == Some(0) {
        return Err(WorkflowError::InvalidDef(
            "max_concurrency must be at least 1".into(),
        ));
    }
    for (id, node) in &def.nodes {
        if node.timeout_ms.is_some_and(|t| t < MIN_NODE_TIMEOUT_MS) {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': timeout_ms must be at least {MIN_NODE_TIMEOUT_MS} (milliseconds)"
            )));
        }
        if node.retries.is_some_and(|r| r > MAX_NODE_RETRIES) {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': retries must be at most {MAX_NODE_RETRIES}"
            )));
        }
        for (key, text) in [
            ("label", &node.label),
            ("phase", &node.phase),
            ("effort", &node.agent.effort),
        ] {
            if text
                .as_ref()
                .is_some_and(|t| t.trim().is_empty() || t.chars().count() > MAX_LABEL_CHARS)
            {
                return Err(WorkflowError::InvalidDef(format!(
                    "node '{id}': {key} must be non-empty and at most {MAX_LABEL_CHARS} characters"
                )));
            }
        }
    }

    // Rule 1b: functions, if present, must be a shape the worker can coerce
    // into a harness FunctionPolicy — an allow-list array of strings, a single
    // string, or a FunctionPolicy object. A bare array is the common form and is
    // normalized to `{ "allow": [...] }` at dispatch (see tick::normalize_functions).
    // Rejecting other shapes here turns a poison-pill (every tick dead-letters on
    // `harness::send`) into an up-front error the caller sees from workflow::start.
    for (node_id, node) in &def.nodes {
        match &node.agent.functions {
            None | Some(Value::Null) | Some(Value::Object(_)) | Some(Value::String(_)) => {}
            Some(Value::Array(items)) => {
                if let Some(bad) = items.iter().find(|v| !v.is_string()) {
                    return Err(WorkflowError::InvalidDef(format!(
                        "node '{}': functions must be an array of function-id strings; \
                         found a non-string element ({})",
                        node_id, bad
                    )));
                }
            }
            Some(other) => {
                return Err(WorkflowError::InvalidDef(format!(
                    "node '{}': functions must be an allow-list array (e.g. \
                     [\"web::fetch\"]), a string, or a FunctionPolicy object; got {}",
                    node_id, other
                )));
            }
        }
    }

    if let Some(why) = submit_blocked(def) {
        return Err(WorkflowError::InvalidDef(format!(
            "{why}; remove it or narrow it"
        )));
    }

    // Rule 1c: a JSON output contract whose `schema` is an object must give that
    // schema a non-empty `type`. An empty `{}` (or any typeless object) is rejected
    // by the provider at runtime with "input_schema.type: Field required", which
    // fails the node mid-run; catch it up front with an actionable message.
    for (node_id, node) in &def.nodes {
        if let Some(output) = &node.agent.output {
            let is_json = output.get("type").and_then(|t| t.as_str()) == Some("json");
            if is_json && let Some(schema) = crate::reconcile::output_schema(output) {
                if schema.is_object() {
                    let has_type = schema
                        .get("type")
                        .and_then(|t| t.as_str())
                        .map(|t| !t.trim().is_empty())
                        .unwrap_or(false);
                    if !has_type {
                        return Err(WorkflowError::InvalidDef(format!(
                            "node '{}': schema has no top-level \"type\" — an \
                                 empty/typeless schema is rejected by the provider (\"input_schema.type: Field required\"). Use a real JSON \
                                 Schema, e.g. {{\"type\":\"object\",\"properties\":{{...}}}}.",
                            node_id
                        )));
                    }
                }
                // The model cannot repair a schema that does not compile; every answer would be denied.
                if let Err(e) = jsonschema::JSONSchema::compile(schema) {
                    return Err(WorkflowError::InvalidDef(format!(
                        "node '{node_id}': schema is not a valid JSON Schema: {e}"
                    )));
                }
            }
        }
    }

    // `reads` waits for every copy of what it names, so a follower reading a fanout of
    // its own chain would bring back the barrier following removes. Bounded: Rule 3
    // reports a cycle later.
    for (id, node) in &def.nodes {
        let chain: Vec<&str> = std::iter::successors(crate::dag::follows(def, id), |s| {
            crate::dag::follows(def, s)
        })
        .take(def.nodes.len())
        .collect();
        if let Some(dep) = node
            .input
            .from
            .sources()
            .iter()
            .filter_map(|s| s.strip_prefix("node:"))
            .find(|d| chain.contains(d))
        {
            // `chain[0]` is the source; a stage before it reaches a copy only through it.
            let pass_on = if dep == chain[0] {
                String::new()
            } else {
                format!(
                    "; only the previous stage's result arrives, so have '{}' pass on in its own \
                     result what '{id}' needs from '{dep}'",
                    chain[0]
                )
            };
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': reads \"{dep}\", a fanout node of the chain it follows, so every \
                 copy of '{id}' would wait for all of '{dep}'. A copy already receives its own \
                 item's previous result as `fanout_item`; drop \"{dep}\" from `reads`{pass_on}. \
                 A plain node that reads \"{dep}\" gets all its results as one array"
            )));
        }
    }

    // Collect nodes that must have JSON output. `input.from` reads a node whole, so
    // a text node there arrives as one JSON string; an unknown `input.from` ref is
    // caught by Rule 3 once `add_read_dependencies` folded it into `depends_on`.
    let mut must_have_json_output: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for (id, node) in &def.nodes {
        // fanout.over: "node:<dep_id>.<path...>" → extract dep_id. A follower does not
        // walk into its source's value, so that source may be text (Rule 2b alike).
        if let Some(fanout) = &node.fanout
            && crate::dag::follows(def, id).is_none()
            && let Some(rest) = fanout.over.strip_prefix("node:")
        {
            let dep_id = rest.split('.').next().unwrap_or(rest);
            must_have_json_output.insert(dep_id.to_string());
        }
    }

    // Rule 2: those deps must have output.type == "json".
    for dep_id in &must_have_json_output {
        let dep_node = def.nodes.get(dep_id.as_str()).ok_or_else(|| {
            WorkflowError::InvalidDef(format!("node '{}' referenced but not defined", dep_id))
        })?;

        let has_json_output = dep_node
            .agent
            .output
            .as_ref()
            .and_then(|o| o.get("type"))
            .and_then(|t| t.as_str())
            .map(|t| t == "json")
            .unwrap_or(false);

        if !has_json_output {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{dep_id}' is read by a fanout but has no `schema`; a fanout walks a JSON \
                 value to an array (`reads` may read a text node whole)"
            )));
        }
    }

    // Rule 2b: when a fanout's `over` path can be STATICALLY PROVEN to land on a
    // non-array field in the upstream's declared output schema, reject at start.
    // Without this the run burns every upstream node, then dies at expansion time
    // in `dag::resolve_over_path` ("value at path is string (not an array)") —
    // minutes and real tokens into a paid run. We only fail when we can PROVE it
    // (a constant `node:` path landing on an explicitly-typed non-array leaf);
    // dynamic shapes ($ref / anyOf / untyped / undeclared segment) fall through
    // to the runtime guard, so this never rejects a legitimate def.
    for (node_id, node) in &def.nodes {
        if let Some(fanout) = &node.fanout
            && crate::dag::follows(def, node_id).is_none()
            && let Some(leaf_type) = fanout_over_proven_nonarray(def, &fanout.over)
        {
            let path = fanout.over.strip_prefix("node:").unwrap_or(&fanout.over);
            let dep = path.split('.').next().unwrap_or(path);
            return Err(WorkflowError::InvalidDef(format!(
                "node '{node_id}': fanout \"{path}\" resolves to a {leaf_type} in node \
                     '{dep}'s declared schema, but a fanout iterates an ARRAY. Point `fanout` at a \
                     field that node '{dep}'s schema declares as {{\"type\":\"array\"}}. (To run \
                     several agents over one value, for example several critics over one draft, \
                     write the angles as an array in `fanout` and name the value in `reads`: \
                     {{\"fanout\":[\"security\",\"cost\"],\"reads\":\"draft\"}}.)"
            )));
        }
    }

    // Rule 2c: a `reads` path picks a field of a JSON node's result, so a fanout
    // node (an array) or a text node cannot have one, and a segment a static
    // schema does not declare is refused as `loop.while.field` is. A dynamic or
    // unprovable shape defers to the run, where a missing field reads `null`.
    for (node_id, node) in &def.nodes {
        for src in node.input.from.sources() {
            let Some((dep, path)) = src.strip_prefix("node:").and_then(|r| r.split_once('.'))
            else {
                continue;
            };
            // Rule 3 names an unknown node.
            let Some(producer) = def.nodes.get(dep) else {
                continue;
            };
            let segs: Vec<&str> = path.split('.').collect();
            let why = match producer.agent.json_output() {
                _ if producer.fanout.is_some() => format!(
                    "picks a field, but '{dep}' is a fanout node: its result is the array of its \
                     copies' results. Read \"{dep}\" whole"
                ),
                None => format!(
                    "picks a field, but '{dep}' has no `schema`, so its result is text. Give \
                     '{dep}' a `schema` that declares the field, or read \"{dep}\" whole"
                ),
                Some(output) => match output.get("schema").filter(|s| s.is_object()) {
                    Some(schema) => match schema_at(schema, &segs) {
                        Err(Some(seg)) => format!(
                            "is not declared in node '{dep}'s schema (missing segment '{seg}')"
                        ),
                        _ => continue,
                    },
                    None => continue,
                },
            };
            return Err(WorkflowError::InvalidDef(format!(
                "node '{node_id}': reads \"{dep}.{path}\" {why}"
            )));
        }
    }

    // Rule 7, before Rule 3: a gate on the node itself gets the `when` error.
    validate_when(def).map_err(WorkflowError::InvalidDef)?;

    // Rule 6, before Rule 3: a body node reading its loop node gets the loop error.
    validate_loops(def).map_err(WorkflowError::InvalidDef)?;

    // Rule 3: no cycles.
    crate::dag::validate_acyclic(def).map_err(WorkflowError::InvalidDef)?;

    // Rule 9, after Rule 3: `required_set` walks the reads.
    validate_accept(def).map_err(WorkflowError::InvalidDef)?;

    // Rule 8: a function node's call skips every session gate, so only pure fp transforms.
    for (node_id, node) in &def.nodes {
        let Some(id) = node.call.as_ref().map(|c| c.function_id.as_str()) else {
            continue;
        };
        if !callable(id) {
            let pipe = if id == "fp::pipe" {
                "; fp::pipe returns receipts, not the value: chain function nodes instead"
            } else {
                ""
            };
            return Err(WorkflowError::InvalidDef(format!(
                "node '{node_id}': call.function_id \"{id}\" cannot run in a function node: only \
                 fp value transforms can (fp::compact, fp::flatten, fp::uniqBy, fp::countBy, …). \
                 The call runs without a session, so no approval gate or pre-call hook would see \
                 another function{pipe}"
            )));
        }
    }

    Ok(())
}

// shortcut: a hand list of the transforms `fp::util::apply` runs (a test checks each), so a
// new fp function is refused until added here. Other workers need the harness observe-binding
// gates (refusal list, approval::evaluate, fs_scope) before a function node may call them.
const CALLABLE: &[&str] = &[
    "fp::get",
    "fp::pick",
    "fp::omit",
    "fp::take",
    "fp::drop",
    "fp::map",
    "fp::filter",
    "fp::split",
    "fp::join",
    "fp::uniq",
    "fp::uniqBy",
    "fp::differenceBy",
    "fp::size",
    "fp::compact",
    "fp::nth",
    "fp::getOr",
    "fp::flatten",
    "fp::sortBy",
    "fp::reverse",
    "fp::sum",
    "fp::mean",
    "fp::min",
    "fp::max",
    "fp::groupBy",
    "fp::countBy",
    "fp::coverage",
];

/// A function a function node may call: an fp value transform. Pure.
fn callable(id: &str) -> bool {
    CALLABLE.contains(&id)
}

/// Rule 6: the `loop` rules (6a to 6o). Safe on a graph with cycles or unknown
/// dependencies (Rule 3 reports those). Pure.
fn validate_loops(def: &WorkflowDef) -> Result<(), String> {
    // node id → the loop node of its loop (6i: at most one).
    let mut group: BTreeMap<&str, &str> = BTreeMap::new();
    for (id, node) in &def.nodes {
        let Some(spec) = &node.loop_spec else {
            continue;
        };
        if !(1..=MAX_LOOP_REPEATS).contains(&spec.max_repeats) {
            return Err(format!(
                "node '{id}': loop.max_repeats must be between 1 and {MAX_LOOP_REPEATS}"
            ));
        }
        // More quiet passes than passes could never end the loop on its condition.
        if let Some(quiet) = spec.quiet_passes
            && !(1..=spec.max_repeats + 1).contains(&quiet)
        {
            return Err(format!(
                "node '{id}': loop.quiet_passes must be between 1 and {} (loop.max_repeats + 1); \
                 got {quiet}",
                spec.max_repeats + 1
            ));
        }
        let c = &spec.cond;
        let op = cond_op(id, "loop.while", c)?;
        let output = node.agent.output.as_ref();
        if output.and_then(|o| o.get("type")).and_then(Value::as_str) != Some("json") {
            return Err(format!(
                "node '{id}': loop.while reads this node's result, so the node needs a `schema`"
            ));
        }
        let schema = output
            .and_then(|o| o.get("schema"))
            .filter(|s| s.is_object());
        check_loop_field(
            id,
            "loop.while",
            &c.field,
            &c.field,
            "the node's",
            op,
            schema,
        )?;
        if let Some(stall) = &spec.stall {
            // A stall over `max_repeats` passes could fire only when the repeats ran out.
            if stall.passes == 0 || stall.passes >= spec.max_repeats {
                return Err(format!(
                    "node '{id}': loop.stall.passes must be at least 1 and below \
                     loop.max_repeats ({})",
                    spec.max_repeats
                ));
            }
            let op = ("stall", NUMBER, vec![]);
            check_loop_field(
                id,
                "loop.stall",
                &stall.field,
                &stall.field,
                "the node's",
                op,
                schema,
            )?;
        }
        let mut seen = BTreeSet::new();
        for b in &spec.body {
            if !def.nodes.contains_key(b) {
                return Err(format!(
                    "node '{id}': loop.body references unknown node '{b}'"
                ));
            }
            if b == id || !seen.insert(b.as_str()) {
                return Err(format!(
                    "node '{id}': loop.body must list other nodes once each; got '{b}'"
                ));
            }
        }
        for m in std::iter::once(id).chain(&spec.body) {
            if let Some(other) = group.insert(m.as_str(), id.as_str()) {
                return Err(format!(
                    "node '{m}' belongs to the loops of '{other}' and '{id}'; a node belongs to \
                     at most one loop"
                ));
            }
        }
    }
    for (m, c) in &group {
        let node = &def.nodes[*m];
        // `while` reads one result; a fanout's result is an array of copies.
        if m == c && node.fanout.is_some() {
            return Err(format!(
                "node '{c}': a loop node must not declare fanout; put the fanout in loop.body"
            ));
        }
        // A pass is all or none: a skipped pass would end the loop or leave a gap.
        if node.when.is_some() || node.skip_if_read_skipped {
            return Err(format!(
                "node '{m}': a node of the loop '{c}' must not declare when or \
                 skip_if_read_skipped"
            ));
        }
    }
    for (id, node) in &def.nodes {
        let Some(spec) = &node.loop_spec else {
            continue;
        };
        // 6k: walk back from the loop node through body nodes only.
        let mut fed: BTreeSet<&str> = BTreeSet::new();
        let mut stack: Vec<&str> = vec![id.as_str()];
        while let Some(n) = stack.pop() {
            for dep in &def.nodes[n].depends_on {
                if spec.body.contains(dep) && fed.insert(dep.as_str()) {
                    stack.push(dep.as_str());
                }
            }
        }
        if let Some(b) = spec.body.iter().find(|b| !fed.contains(b.as_str())) {
            return Err(format!(
                "node '{id}': loop.body node '{b}' does not feed '{id}'; '{id}' must read every \
                 body node, directly or through other body nodes"
            ));
        }
    }
    let is_body = |n: &str| group.get(n).is_some_and(|c| *c != n);
    for (x, node) in &def.nodes {
        for dep in &node.depends_on {
            let Some(c) = group.get(dep.as_str()) else {
                continue;
            };
            if group.get(x.as_str()) == Some(c) {
                if dep == c && x != c {
                    return Err(format!(
                        "node '{x}' reads '{c}', the node that carries its loop; the previous \
                         result arrives as `loop_previous`"
                    ));
                }
            } else if is_body(dep) {
                return Err(format!(
                    "node '{x}' reads '{dep}', a loop.body node of '{c}'; outside the loop read \
                     '{c}', which returns the last pass"
                ));
            }
        }
    }
    Ok(())
}

/// A condition's one operator: (operator, the declared types it can hold on, its
/// string operands). `key` names the condition (`loop.while`, `when`) in errors.
fn cond_op<'a>(
    id: &str,
    key: &str,
    c: &'a LoopCondition,
) -> Result<(&'static str, &'static [&'static str], Vec<&'a str>), String> {
    let ops: Vec<(&str, &[&str], Vec<&str>)> = [
        c.equals.as_deref().map(|v| ("equals", STRING, vec![v])),
        c.not_equals
            .as_deref()
            .map(|v| ("not_equals", STRING, vec![v])),
        c.one_of
            .as_ref()
            .map(|vs| ("in", STRING, vs.iter().map(String::as_str).collect())),
        c.lt.as_ref().map(|_| ("lt", NUMBER, vec![])),
        c.lte.as_ref().map(|_| ("lte", NUMBER, vec![])),
        c.gt.as_ref().map(|_| ("gt", NUMBER, vec![])),
        c.gte.as_ref().map(|_| ("gte", NUMBER, vec![])),
        c.is.map(|_| ("is", BOOLEAN, vec![])),
    ]
    .into_iter()
    .flatten()
    .collect();
    let given: Vec<&str> = ops.iter().map(|o| o.0).collect();
    let Ok([(op, types, values)]) = <[_; 1]>::try_from(ops) else {
        return Err(format!(
            "node '{id}': {key} takes exactly one operator of equals, not_equals, in, \
             lt, lte, gt, gte and is; got {}",
            if given.is_empty() {
                "none".to_string()
            } else {
                given.join(", ")
            }
        ));
    };
    if types == STRING && (values.is_empty() || values.contains(&"")) {
        return Err(format!("node '{id}': {key}.{op} must not be empty"));
    }
    Ok((op, types, values))
}

/// Rule 6 for a loop's `while.field` or `stall.field`, and Rule 7 for a `when`
/// (`key`, the condition's full name): `field` as written; `path`, the dotted path
/// into the result, which `owner`'s `schema` (`"the node's"`, `"node 'y's"`),
/// where it declares the path, types as one of the types `op` compares, with each
/// of its string operands in its `enum`, and lists in `required`.
fn check_loop_field(
    id: &str,
    key: &str,
    field: &str,
    path: &str,
    owner: &str,
    (op, types, values): (&str, &[&str], Vec<&str>),
    schema: Option<&Value>,
) -> Result<(), String> {
    let segs: Vec<&str> = path.split('.').collect();
    if segs.iter().any(|s| s.is_empty()) {
        return Err(format!(
            "node '{id}': {key}.field must be a dotted path without empty segments; got \"{field}\""
        ));
    }
    let Some(schema) = schema else {
        return Ok(());
    };
    match schema_at(schema, &segs) {
        Err(Some(seg)) => {
            return Err(format!(
                "node '{id}': {key}.field = \"{field}\" is not declared in {owner} \
                 schema (missing segment '{seg}')"
            ));
        }
        Ok(leaf) => {
            // `dag::leaf_holds` and `dag::stalled` never hold on another type.
            let declared: Vec<&str> = match leaf.get("type") {
                Some(Value::String(t)) => vec![t.as_str()],
                Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
                _ => vec![],
            };
            if !schema_is_dynamic(leaf)
                && !declared.is_empty()
                && !declared.iter().any(|t| types.contains(t))
            {
                return Err(format!(
                    "node '{id}': {key}.field = \"{field}\" is declared as {}; `{op}` \
                     compares {}s",
                    declared.join("|"),
                    types[0]
                ));
            }
            if let Some(allowed) = leaf.get("enum").and_then(Value::as_array)
                && let Some(v) = values
                    .iter()
                    .find(|v| !allowed.iter().any(|a| a.as_str() == Some(**v)))
            {
                let listed: Vec<String> = allowed
                    .iter()
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                    .collect();
                return Err(format!(
                    "node '{id}': {key}.{op} = \"{v}\" is not one of the values the \
                     schema declares for '{field}' ({})",
                    listed.join(", ")
                ));
            }
        }
        Err(None) => {}
    }
    if let Some(seg) = unrequired_segment(schema, &segs) {
        let at = if segs.len() > 1 {
            format!(" (segment '{seg}')")
        } else {
            String::new()
        };
        let without = match key {
            "loop.stall" => "counts as a stalled pass",
            "when" => "skips the node",
            k if k.starts_with("accept") => "is not accepted",
            _ => "ends the loop after one pass",
        };
        return Err(format!(
            "node '{id}': {key}.field = \"{field}\" must be listed in the schema's \
             `required`{at}; a result without it {without}"
        ));
    }
    Ok(())
}

/// Rule 7: a `when` names another, non-fanout JSON node as `"<id>.<path>"` and
/// takes one operator whose field that node's schema declares, as `loop.while`
/// does. Runs before Rule 3, which reports a cycle through the gate. Pure.
fn validate_when(def: &WorkflowDef) -> Result<(), String> {
    for (id, node) in &def.nodes {
        let Some(c) = &node.when else {
            continue;
        };
        let op = cond_op(id, "when", c)?;
        let field = &c.field;
        let Some((dep, path)) = field
            .split_once('.')
            .filter(|(dep, path)| !dep.is_empty() && !path.split('.').any(str::is_empty))
        else {
            return Err(format!(
                "node '{id}': when.field must be \"<node id>.<field>\", a dotted path without \
                 empty segments; got \"{field}\""
            ));
        };
        let Some(producer) = def.nodes.get(dep) else {
            return Err(format!(
                "node '{id}': when.field names '{dep}', which is not a node"
            ));
        };
        if dep == id {
            return Err(format!(
                "node '{id}': when.field names the node itself; a condition reads another \
                 node's result"
            ));
        }
        if producer.fanout.is_some() {
            return Err(format!(
                "node '{id}': when.field \"{field}\" picks a field, but '{dep}' is a fanout \
                 node: its result is an array"
            ));
        }
        let Some(output) = producer.agent.json_output() else {
            return Err(format!(
                "node '{id}': when reads '{dep}'s result, so '{dep}' needs a `schema`"
            ));
        };
        let schema = output.get("schema").filter(|s| s.is_object());
        let owner = format!("node '{dep}'s");
        check_loop_field(id, "when", field, path, &owner, op, schema)?;
    }
    Ok(())
}

/// Rule 9: `accept`'s conditions read a JSON node that is not a fanout, as
/// `when` does, and that `output` reads; `subject` and `reviewer` come
/// together, are session nodes read by `output`, are two nodes, the reviewer
/// reads the whole subject, and a condition reads the reviewer. Pure.
fn validate_accept(def: &WorkflowDef) -> Result<(), String> {
    let Some(accept) = &def.accept else {
        return Ok(());
    };
    let n = accept.when.len();
    if !(1..=MAX_ACCEPT_CONDITIONS).contains(&n) {
        return Err(format!(
            "accept.when must hold 1 to {MAX_ACCEPT_CONDITIONS} conditions; got {n}"
        ));
    }
    let required = crate::dag::required_set(def);
    for (i, c) in accept.when.iter().enumerate() {
        let key = format!("accept.when[{i}]");
        let field = &c.field;
        let Some((dep, path)) = field
            .split_once('.')
            .filter(|(dep, path)| !dep.is_empty() && !path.split('.').any(str::is_empty))
        else {
            return Err(format!(
                "{key}.field must be \"<node id>.<field>\", a dotted path without empty \
                 segments; got \"{field}\""
            ));
        };
        let Some(node) = def.nodes.get(dep) else {
            return Err(format!("{key}.field names '{dep}', which is not a node"));
        };
        if node.fanout.is_some() {
            return Err(format!(
                "{key}.field \"{field}\" picks a field, but '{dep}' is a fanout node: its \
                 result is an array"
            ));
        }
        let op = cond_op(dep, &key, c)?;
        let Some(output) = node.agent.json_output() else {
            return Err(format!(
                "{key} reads '{dep}'s result, so '{dep}' needs a `schema`"
            ));
        };
        let schema = output.get("schema").filter(|s| s.is_object());
        check_loop_field(
            dep,
            &key,
            field,
            path,
            &format!("node '{dep}'s"),
            op,
            schema,
        )?;
        if !required.contains(dep) {
            return Err(format!(
                "{key} reads '{dep}', which is not in the closure of `output`, so the run may \
                 end before it does: add '{dep}' to `output`, or make it a dependency of a node \
                 there"
            ));
        }
    }
    let (subject, reviewer) = match (&accept.subject, &accept.reviewer) {
        (None, None) => return Ok(()),
        (Some(s), Some(r)) => (s, r),
        _ => {
            return Err(
                "accept.subject and accept.reviewer go together: name both, or neither".into(),
            );
        }
    };
    for (role, id) in [("subject", subject), ("reviewer", reviewer)] {
        let Some(node) = def.nodes.get(id) else {
            return Err(format!("accept.{role} names '{id}', which is not a node"));
        };
        if node.call.is_some() {
            return Err(format!(
                "accept.{role} '{id}' is a function node: name a session node"
            ));
        }
        if node.fanout.is_some() {
            return Err(format!(
                "accept.{role} '{id}' is a fanout node: name one session node"
            ));
        }
        if !required.contains(id) {
            return Err(format!(
                "accept.{role} '{id}' is not in the closure of `output`, so it may never \
                 run: put it, or a node that reads it, in `output`"
            ));
        }
    }
    if subject == reviewer {
        return Err(
            "accept.reviewer must not be accept.subject: a node cannot approve its own result"
                .into(),
        );
    }
    // `acceptance.reviewed` digests the whole subject, so a field is not enough.
    let reads = |src: &String| src.strip_prefix("node:") == Some(subject.as_str());
    if !def.nodes[reviewer].input.from.sources().iter().any(reads) {
        return Err(format!(
            "accept.reviewer '{reviewer}' must read accept.subject '{subject}' whole: add \
             \"{subject}\" to the reviewer's `reads`"
        ));
    }
    if !accept
        .when
        .iter()
        .any(|c| c.field.split('.').next() == Some(reviewer.as_str()))
    {
        return Err(format!(
            "accept.when has no condition on accept.reviewer '{reviewer}': add one, for \
             example {{\"field\":\"{reviewer}.verdict\",\"equals\":\"pass\"}}"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Static fanout-type checking (Rule 2b)
// ---------------------------------------------------------------------------

/// JSON Schema composition / reference keys that make a schema's effective type
/// impossible to pin down statically. If any is present we cannot prove the
/// shape, so the static check bails and the runtime guard takes over.
/// `additionalProperties` and `patternProperties` are not here: they never change
/// a declared property or the schema's own `type` (see `schema_at`).
fn schema_is_dynamic(schema: &Value) -> bool {
    const DYNAMIC_KEYS: [&str; 5] = ["$ref", "$dynamicRef", "anyOf", "oneOf", "allOf"];
    DYNAMIC_KEYS.iter().any(|k| schema.get(*k).is_some())
}

/// If `schema`'s declared `type` PROVES the value is not (and cannot be) an
/// array, return that type name; otherwise None (it is an array, a union that
/// includes "array", untyped, or a dynamic schema we won't second-guess).
fn proven_nonarray_type(schema: &Value) -> Option<String> {
    if schema_is_dynamic(schema) {
        return None;
    }
    match schema.get("type") {
        Some(Value::String(t)) if t != "array" => Some(t.clone()),
        Some(Value::Array(types)) => {
            let names: Vec<&str> = types.iter().filter_map(Value::as_str).collect();
            if names.is_empty() || names.contains(&"array") {
                None
            } else {
                Some(names.join("|"))
            }
        }
        _ => None,
    }
}

/// Walk a `fanout.over` path (`"node:<id>.<seg>.<seg>"`) into the upstream node's
/// DECLARED output schema and, if the leaf is provably non-array, return its type
/// name. Mirrors `dag::resolve_over_path`'s path protocol but walks the schema
/// instead of a runtime value. Returns
/// None whenever the type can't be proven — missing node/schema, a non-JSON
/// output, an undeclared segment, a dynamic schema, or an array leaf — so the
/// run proceeds and the runtime guard decides.
fn fanout_over_proven_nonarray(def: &WorkflowDef, over: &str) -> Option<String> {
    let path = over.strip_prefix("node:")?;
    let mut it = path.splitn(2, '.');
    let node_id = it.next()?;
    let rest = it.next().unwrap_or("");

    let dep = def.nodes.get(node_id)?;
    let output = dep.agent.output.as_ref()?;
    if output.get("type").and_then(Value::as_str) != Some("json") {
        return None;
    }
    let schema = output.get("schema")?;
    if !schema.is_object() {
        return None;
    }

    let segments: Vec<&str> = rest.split('.').filter(|s| !s.is_empty()).collect();
    proven_nonarray_type(schema_at(schema, &segments).ok()?)
}

/// Walk `segs` through a declared schema's `properties`: `Ok(leaf)`, `Err(Some(seg))`
/// when a static object schema does not declare `seg`, `Err(None)` when the shape
/// cannot be proven (a dynamic schema, no `properties` to check, or an undeclared
/// `seg` that `additionalProperties` other than `false` or `patternProperties`
/// may admit). A declared `seg` is walked whatever `additionalProperties` says.
fn schema_at<'a>(schema: &'a Value, segs: &[&str]) -> Result<&'a Value, Option<String>> {
    let mut cur = schema;
    for seg in segs {
        if schema_is_dynamic(cur) {
            return Err(None);
        }
        let props = cur.get("properties").ok_or(None)?;
        cur = match props.get(*seg) {
            Some(next) => next,
            None if cur.get("patternProperties").is_some()
                || cur.get("additionalProperties").is_some_and(|a| *a != false) =>
            {
                return Err(None);
            }
            None => return Err(Some(seg.to_string())),
        };
    }
    Ok(cur)
}

/// The first of `segs` that its enclosing object schema does not list in
/// `required`. None when every one is listed, when a level uses `anyOf`, `oneOf`,
/// `allOf` or `$ref`, or when the schema stops declaring the path.
fn unrequired_segment<'a>(schema: &Value, segs: &[&'a str]) -> Option<&'a str> {
    let mut cur = schema;
    for seg in segs {
        if ["anyOf", "oneOf", "allOf", "$ref"]
            .iter()
            .any(|k| cur.get(*k).is_some())
        {
            return None;
        }
        let required = cur.get("required").and_then(Value::as_array);
        if !required.is_some_and(|r| r.iter().any(|v| v.as_str() == Some(*seg))) {
            return Some(seg);
        }
        cur = cur.get("properties").and_then(|p| p.get(*seg))?;
    }
    None
}

// ---------------------------------------------------------------------------
// Model validation (against the live router catalog)
// ---------------------------------------------------------------------------

/// Distinct node `model`s not registered on this engine, sorted. When a node pins
/// `agent.provider`, the `(provider, model)` PAIR must be registered — a model
/// served only by a *different* provider does NOT count (otherwise the node fails
/// mid-run with "no provider registered for model"). A node with no provider pin is
/// satisfied by the model id under any provider. A node of another harness is
/// checked in that harness's own list (`foreign::check_catalogue`). Pure, so it's
/// unit-testable.
pub fn unknown_models(def: &WorkflowDef, registered: &BTreeSet<(String, String)>) -> Vec<String> {
    let ids: BTreeSet<&str> = registered.iter().map(|(_, id)| id.as_str()).collect();
    let mut bad: BTreeSet<String> = BTreeSet::new();
    for node in def.nodes.values() {
        let m = node.agent.model.trim();
        if m.is_empty() || node.agent.harness.is_some() {
            continue;
        }
        let pinned = node
            .agent
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let known = match pinned {
            Some(p) => registered.contains(&(p.to_string(), m.to_string())),
            None => ids.contains(m),
        };
        if !known {
            bad.insert(match pinned {
                Some(p) => format!("{m} (provider {p})"),
                None => m.to_string(),
            });
        }
    }
    bad.into_iter().collect()
}

/// Read the set of registered `(provider, model-id)` pairs from
/// `router::models::list`. Returns None if the catalog can't be read (router down
/// / unexpected shape / empty) — the caller then SKIPS model validation rather
/// than blocking a legitimate run; the node-level failure surfaced via
/// `result_error` remains the backstop.
async fn fetch_registered_models(deps: &Deps) -> Option<BTreeSet<(String, String)>> {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    let resp = deps
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "router::models::list".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .ok()?;

    let set: BTreeSet<(String, String)> = resp
        .get("models")?
        .as_array()?
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|v| v.as_str())?.to_string();
            let provider = m.get("provider").and_then(|v| v.as_str())?.to_string();
            Some((provider, id))
        })
        .collect();

    if set.is_empty() { None } else { Some(set) }
}

/// The caller's model, for nodes that omit `model`.
#[derive(Debug, Clone, PartialEq)]
enum CallerModel {
    /// No hook-stamped caller session (a worker or CLI caller).
    NoSession,
    /// `harness::status` failed, or its snapshot carried no model.
    Unreadable,
    Known {
        model: String,
        provider: Option<String>,
    },
}

/// A node that runs on the caller's model: `model` and `provider` both omitted, in
/// iii (another harness has models and a default of its own).
fn inherits_model(node: &NodeDef) -> bool {
    node.call.is_none()
        && node.agent.harness.is_none()
        && node.agent.model.is_empty()
        && node.agent.provider.is_none()
}

/// Write the caller's model into every node that inherits it, so retries, loop
/// passes and fanout copies stay on it. A profile node takes the model but not the
/// provider: the profile's pinned model could otherwise be routed to the wrong
/// provider. Returns the nodes without a profile left without a model. Pure.
fn inherit_caller_model(def: &mut WorkflowDef, caller: &CallerModel) -> Vec<String> {
    let mut missing = Vec::new();
    for (id, node) in def.nodes.iter_mut().filter(|(_, n)| inherits_model(n)) {
        match caller {
            CallerModel::Known { model, provider } => {
                node.agent.model = model.clone();
                if node.agent.profile.is_none() {
                    node.agent.provider = provider.clone();
                }
            }
            _ if node.agent.profile.is_some() => {}
            _ => missing.push(id.clone()),
        }
    }
    missing
}

/// `harness::status {verbose: true}` → the session's `context.model` and
/// `context.provider`. Pure.
fn caller_model_from_status(resp: &Value) -> CallerModel {
    let context = &resp["context"];
    match context["model"].as_str().map(str::trim) {
        Some(model) if !model.is_empty() => CallerModel::Known {
            model: model.to_string(),
            provider: context["provider"]
                .as_str()
                .filter(|p| !p.trim().is_empty())
                .map(str::to_string),
        },
        _ => CallerModel::Unreadable,
    }
}

/// Read the caller session's model; the snapshot exists while its turn runs.
async fn read_caller_model(deps: &Deps, caller_session_id: Option<&str>) -> CallerModel {
    let Some(session_id) = caller_session_id else {
        return CallerModel::NoSession;
    };
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    match deps
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "harness::status".into(),
            payload: json!({ "session_id": session_id, "verbose": true }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
    {
        Ok(resp) => caller_model_from_status(&resp),
        Err(error) => {
            tracing::warn!(%session_id, %error, "caller model unreadable");
            CallerModel::Unreadable
        }
    }
}

/// The model step's refusal, every problem at once: `unknown` written ids, and
/// `missing` nodes left without a model. `registered` is `None` when the catalog
/// could not be read. Pure.
fn model_problems(
    unknown: &[String],
    missing: &[String],
    caller: &CallerModel,
    registered: Option<&BTreeSet<(String, String)>>,
) -> Option<String> {
    let choices = match registered {
        Some(set) => {
            let ids: BTreeSet<&str> = set.iter().map(|(_, id)| id.as_str()).collect();
            format!("one of: {}", ids.into_iter().collect::<Vec<_>>().join(", "))
        }
        None => "an id from router::models::list".to_string(),
    };
    let mut problems = Vec::new();
    if !unknown.is_empty() {
        problems.push(format!(
            "unknown model(s) {unknown:?}: not registered on this engine. Omit `model` to run on \
             your own model, or use {choices}"
        ));
    }
    if !missing.is_empty() {
        let nodes: Vec<String> = missing.iter().map(|id| format!("`{id}`")).collect();
        let why = match caller {
            CallerModel::NoSession => "this call has no caller session to inherit one from",
            _ => "your session's model could not be read",
        };
        problems.push(format!(
            "node(s) {}: no `model`, and {why}; set `model` to {choices}",
            nodes.join(", ")
        ));
    }
    (!problems.is_empty()).then(|| problems.join("; "))
}

/// Check the written model ids, then fill the inherited ones. The order matters:
/// an inherited model runs the caller right now, so it is not checked. Pure.
fn model_step(
    def: &mut WorkflowDef,
    registered: Option<&BTreeSet<(String, String)>>,
    caller: &CallerModel,
) -> Result<(), String> {
    let unknown = registered
        .map(|set| unknown_models(def, set))
        .unwrap_or_default();
    let missing = inherit_caller_model(def, caller);
    model_problems(&unknown, &missing, caller, registered).map_or(Ok(()), Err)?;
    // After inheritance: an inherited caller provider counts.
    let unsent: Vec<String> = def
        .nodes
        .iter()
        .filter(|(_, n)| {
            n.agent.effort.is_some()
                && n.agent.thinking_level().is_none()
                && n.agent.provider.is_none()
        })
        .map(|(id, _)| format!("`{id}`"))
        .collect();
    if unsent.is_empty() {
        return Ok(());
    }
    Err(format!(
        "node(s) {}: `effort` is not one of off, minimal, low, medium, high, xhigh, so it is \
         sent under the node's provider, which is not known here; set `provider`, and `model` \
         on a node without `profile`",
        unsent.join(", ")
    ))
}

/// The caller session's dispatch policy, as its harness turn record holds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CallerPolicy {
    pub(crate) allow: Vec<String>,
    pub(crate) deny: Vec<String>,
}

/// The string entries of a policy list; anything else reads as empty.
fn glob_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// A `harness_turn` record's `options.functions`; `None` when the record or its
/// policy is missing. Pure.
fn caller_policy_from_turn(turn: &Value) -> Option<CallerPolicy> {
    let functions = turn
        .pointer("/options/functions")
        .filter(|f| f.is_object())?;
    Some(CallerPolicy {
        allow: glob_list(functions.get("allow")),
        deny: glob_list(functions.get("deny")),
    })
}

/// `laptop/shell::*` → `(Some("laptop"), "shell::*")`; an id holding a `/`
/// (`api::get/x`) stays whole. Same rule as the harness's `split_namespace_pattern`.
fn split_namespace(pattern: &str) -> (Option<&str>, &str) {
    match pattern.split_once('/') {
        Some((namespace, id)) if !namespace.is_empty() && !namespace.contains(':') => {
            (Some(namespace), id)
        }
        _ => (None, pattern),
    }
}

/// Whether glob `wide` matches every id `narrow` matches: equal, `*`, or a
/// `<prefix>::*` that `narrow` starts with. Same rule as the harness's `glob_covered`.
fn covers(wide: &str, narrow: &str) -> bool {
    wide == narrow
        || wide == "*"
        || wide
            .strip_suffix('*')
            .is_some_and(|prefix| prefix.ends_with("::") && narrow.starts_with(prefix))
}

/// The one glob matching what both `a` and `b` match; `None` when they share nothing.
// shortcut: globs that overlap without one covering the other (`shell::ex*` vs `shell::exec`) count as disjoint, so the node loses the entry; use globset if policies start writing those
fn intersect_glob(a: &str, b: &str) -> Option<String> {
    let ((ns_a, a), (ns_b, b)) = (split_namespace(a), split_namespace(b));
    let namespace = match (ns_a, ns_b) {
        (Some(x), Some(y)) if x != y => return None,
        (x, y) => x.or(y),
    };
    let id = if covers(a, b) {
        b
    } else if covers(b, a) {
        a
    } else {
        return None;
    };
    Some(namespace.map_or_else(|| id.to_string(), |ns| format!("{ns}/{id}")))
}

/// `policy` (any `functions` shape) narrowed to `caller`: each allow glob
/// intersected with each of the caller's, the caller's denies added, other keys
/// (`expose`) kept. Pure.
fn clamp_policy(policy: Value, caller: &CallerPolicy) -> Value {
    let mut policy = super::tick::normalize_functions(Some(policy)).unwrap_or_else(|| json!({}));
    let Some(obj) = policy.as_object_mut() else {
        // validate_def refuses other shapes; never let one through unclamped.
        return json!({ "allow": [], "deny": caller.deny });
    };
    let mut allow: Vec<String> = Vec::new();
    for ours in glob_list(obj.get("allow")) {
        for theirs in &caller.allow {
            if let Some(both) = intersect_glob(&ours, theirs)
                && !allow.contains(&both)
            {
                allow.push(both);
            }
        }
    }
    let mut deny = glob_list(obj.get("deny"));
    for glob in &caller.deny {
        if !deny.contains(glob) {
            deny.push(glob.clone());
        }
    }
    obj.insert("allow".into(), json!(allow));
    obj.insert("deny".into(), json!(deny));
    policy
}

/// Whether `caller` may call `function_id`: an allow glob matches and no deny glob
/// does. An empty allow, or a glob that does not compile, denies, as the harness's
/// compiled policy does. Pure.
// shortcut: the run's namespace is unknown here, so a namespaced allow (`laptop/fp::*`) never grants and a namespaced deny always denies; fail-closed, revisit if callers grant fp per namespace
fn caller_allows(caller: &CallerPolicy, function_id: &str) -> bool {
    let hit = |glob: &str| {
        globset::Glob::new(split_namespace(glob).1)
            .map(|g| g.compile_matcher().is_match(function_id))
    };
    let mut allowed = false;
    for glob in &caller.allow {
        match hit(glob) {
            Err(_) => return false,
            Ok(m) => allowed |= m && split_namespace(glob).0.is_none(),
        }
    }
    caller.deny.iter().all(|glob| hit(glob) == Ok(false)) && allowed
}

/// The first function node whose function `caller` may not call, described. Pure.
fn call_blocked(def: &WorkflowDef, caller: &CallerPolicy) -> Option<String> {
    def.nodes.iter().find_map(|(node_id, node)| {
        let id = &node.call.as_ref()?.function_id;
        (!caller_allows(caller, id))
            .then(|| format!("node '{node_id}': call.function_id \"{id}\" is not permitted"))
    })
}

/// Narrow `def` to the dispatch policy in session `session_id`'s harness turn record
/// (MOT-6005), and refuse the run if that policy blocks a function node's call or a
/// JSON node's submit. Pure.
fn narrow_to_caller(
    def: &mut WorkflowDef,
    turn: &Value,
    session_id: &str,
) -> Result<(), WorkflowError> {
    let caller = caller_policy_from_turn(turn).ok_or_else(|| {
        WorkflowError::InvalidDef(format!(
            "the dispatch policy of session `{session_id}` could not be read, so the run was \
             not started"
        ))
    })?;
    clamp_to_caller(def, &caller);
    // A function node's call skips the harness, so the caller's policy is checked here.
    if let Some(why) = call_blocked(def, &caller) {
        return Err(WorkflowError::InvalidDef(format!(
            "{why} by the dispatch policy of session `{session_id}`: a function node can only \
             call what its caller can"
        )));
    }
    // validate_def checked the def's own denies; the caller's were just added.
    if let Some(why) = submit_blocked(def) {
        return Err(WorkflowError::InvalidDef(format!(
            "{why}; the entry comes from the dispatch policy of session `{session_id}`"
        )));
    }
    Ok(())
}

/// `engine::functions::info`'s answer for an id no worker registered. Pure.
fn not_registered(function_id: &str, error: &iii_sdk::Error) -> bool {
    matches!(error, iii_sdk::Error::Remote { code, message, .. }
        if code == "NOT_FOUND" && *message == format!("Function '{function_id}' is not registered."))
}

/// Refuse a function node whose function no worker registered, as an unknown model
/// is refused: it would fail mid-run, after paid nodes ran. Any other lookup
/// failure only warns, as the model catalog does.
async fn check_calls_registered(deps: &Deps, def: &WorkflowDef) -> Result<(), WorkflowError> {
    let mut checked = BTreeSet::new();
    for (node_id, node) in &def.nodes {
        let Some(id) = node.call.as_ref().map(|c| c.function_id.as_str()) else {
            continue;
        };
        if !checked.insert(id) {
            continue;
        }
        let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
        let info = deps
            .iii
            .call(iii_sdk::CallRequest {
                function_id: "engine::functions::info".into(),
                payload: json!({ "function_id": id }),
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await;
        match info {
            Err(e) if not_registered(id, &e) => {
                return Err(WorkflowError::InvalidDef(format!(
                    "node '{node_id}': \"{id}\" is not registered on this engine: install or \
                     update the fp worker"
                )));
            }
            Err(error) => tracing::warn!(%id, %error, "function lookup failed; not checked"),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Narrow every node's policy to the caller's: the run default (or the implicit
/// one) and each node's own `functions`. Pure.
pub(crate) fn clamp_to_caller(def: &mut WorkflowDef, caller: &CallerPolicy) {
    let default = def
        .default_functions
        .take()
        .unwrap_or_else(super::tick::implicit_node_functions);
    def.default_functions = Some(clamp_policy(default, caller));
    for node in def.nodes.values_mut() {
        if let Some(own) = node.agent.functions.take() {
            node.agent.functions = Some(clamp_policy(own, caller));
        }
    }
}

/// Every `filesystem_root` must be absolute, without `..`, and lie inside
/// the caller's folder with symlinks resolved on this host, so a symlink inside
/// the caller's folder cannot root a node outside it. Checked once, at start.
fn validate_folders(def: &WorkflowDef, caller_fs_root: Option<&str>) -> Result<(), WorkflowError> {
    use std::path::{Component, Path};
    for (id, node) in &def.nodes {
        let Some(folder) = node.agent.filesystem_root.as_deref() else {
            continue;
        };
        let path = Path::new(folder);
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': filesystem_root must be an absolute path without '..', \
                 got {folder:?}"
            )));
        }
        let Some(root) = caller_fs_root else {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': filesystem_root needs the caller's folder to confine it, \
                 and this run has none; start the run from an agent session that has a \
                 folder, or drop filesystem_root"
            )));
        };
        let Ok(caller) = std::fs::canonicalize(root) else {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': filesystem_root cannot be checked: the caller's folder \
                 {root:?} does not exist on the workflow worker's host"
            )));
        };
        // `Path::starts_with` compares whole components, so `/repo2` is not inside `/repo`.
        if !resolve_confined(path).is_some_and(|p| p.starts_with(&caller)) {
            return Err(WorkflowError::InvalidDef(format!(
                "node '{id}': filesystem_root {folder:?} is outside the caller's folder \
                 {root:?}; a node folder must lie inside it"
            )));
        }
    }
    Ok(())
}

/// Where `path` leads, symlinks resolved: its longest existing ancestor
/// canonicalized, then the part that does not exist yet as written. `None` when
/// that part could lead elsewhere once created (a `..`, or a dangling symlink).
// Same rule as the harness's spawn confinement, so a node folder that a run
// creates later (a ticket worktree) is still accepted.
fn resolve_confined(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let (mut cur, mut missing) = (path, Vec::new());
    loop {
        if let Ok(resolved) = std::fs::canonicalize(cur) {
            return Some(missing.iter().rev().fold(resolved, |p, n| p.join(n)));
        }
        match std::fs::symlink_metadata(cur) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
        // `file_name` is None for a trailing `..`.
        missing.push(cur.file_name()?);
        cur = cur.parent()?;
    }
}

// ---------------------------------------------------------------------------
// Enqueue helper
// ---------------------------------------------------------------------------

pub async fn enqueue_tick(
    iii: &iii_sdk::IIIClient,
    run_id: &str,
    step: u64,
) -> Result<(), WorkflowError> {
    enqueue_tick_payload(iii, json!({"run_id": run_id, "step": step})).await
}

/// An observer tick (from `workflow::advance`) runs even below the run's step floor
/// (see `tick_is_stale`).
pub async fn enqueue_observer_tick(
    iii: &iii_sdk::IIIClient,
    run_id: &str,
    step: u64,
) -> Result<(), WorkflowError> {
    enqueue_tick_payload(
        iii,
        json!({"run_id": run_id, "step": step, "observer": true}),
    )
    .await
}

async fn enqueue_tick_payload(
    iii: &iii_sdk::IIIClient,
    payload: Value,
) -> Result<(), WorkflowError> {
    iii.call(iii_sdk::CallRequest {
        function_id: "workflow::tick".into(),
        payload,
        action: Some(iii_sdk::CallAction::Enqueue {
            queue: crate::queue::WORKFLOW_QUEUE.into(),
        }),
        timeout_ms: None,
    })
    .await
    .map_err(|e| WorkflowError::Call(e.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Handler
// ---------------------------------------------------------------------------

/// Namespace an idempotency key by its caller. The key is stored in a flat global
/// keyspace (`SCOPE_IDEM`), so an un-scoped key lets two different callers using
/// the same string (e.g. "daily-report") collide: the second caller is handed
/// back the first's `run_id`, leaking it — and, via `workflow::status` /
/// `workflow::node-result`, the run's results. `caller_session_id` is hook-stamped
/// from the caller's real session (never trusted from the agent), and session ids
/// contain no `|`, so the prefix unambiguously isolates callers. Non-agent (trusted)
/// callers share the `_anon` namespace.
fn scoped_idem_key(key: &str, caller_session_id: Option<&str>) -> String {
    format!("{}|{}", caller_session_id.unwrap_or("_anon"), key)
}

/// One `WorkflowLocks` key serializes every idempotency check-and-set (start)
/// and its GC delete (sweep). Run ids start with `r_`, so it never names a run.
pub const IDEM_LOCK: &str = "idem";

#[derive(Debug)]
enum IdemHit {
    Hit,
    /// The key names a run that is gone or unreadable; a new start overwrites it.
    Dangling,
    Err(WorkflowError),
}

/// Classify the `get_run` of the run an idempotency key points at. Pure.
fn idem_hit_decision(run: Result<Option<WorkflowRunRecord>, WorkflowError>) -> IdemHit {
    match run {
        Ok(Some(_)) => IdemHit::Hit,
        Ok(None) | Err(WorkflowError::Serde(_)) => IdemHit::Dangling,
        Err(e) => IdemHit::Err(e),
    }
}

/// The run an idempotency key already started, if that run still exists: its id
/// and title.
async fn idem_hit(
    deps: &Deps,
    key: &str,
) -> Result<Option<(String, Option<String>)>, WorkflowError> {
    let Some(run_id) = state::get_idem(&deps.iii, key).await? else {
        return Ok(None);
    };
    let run = state::get_run(&deps.iii, &run_id).await;
    let title = run.as_ref().ok().and_then(|r| r.as_ref()?.title.clone());
    match idem_hit_decision(run) {
        IdemHit::Hit => Ok(Some((run_id, title))),
        IdemHit::Dangling => Ok(None),
        IdemHit::Err(e) => Err(e),
    }
}

/// The `from_run` source from its `get_run` and `get_def`: a run that ended, with
/// its definition. Pure.
fn reuse_source(
    id: &str,
    run: Result<Option<WorkflowRunRecord>, WorkflowError>,
    def: Result<Option<WorkflowDef>, WorkflowError>,
) -> Result<(WorkflowRunRecord, WorkflowDef), WorkflowError> {
    let refuse = |why: String| Err(WorkflowError::InvalidDef(format!("from_run `{id}`{why}")));
    let gone = ": no such run. A run is deleted 24 hours after it ends; start without \
                `from_run` to run every node";
    let run = match run {
        Ok(Some(run)) => run,
        Ok(None) => return refuse(gone.into()),
        Err(WorkflowError::Serde(e)) => return refuse(format!(" cannot be read: {e}")),
        Err(e) => return Err(e),
    };
    if !run.status.is_terminal() {
        if run.abort {
            return refuse(" is being stopped: retry in a moment".into());
        }
        return refuse(format!(
            " is still running (status `{}`): wait for it to end or stop it with workflow::stop",
            crate::telemetry::status_label(run.status)
        ));
    }
    match def {
        Ok(Some(def)) => Ok((run, def)),
        // The GC deletes the definition before the run record.
        Ok(None) => refuse(gone.into()),
        Err(WorkflowError::Serde(e)) => refuse(format!(" cannot be read: {e}")),
        Err(e) => Err(e),
    }
}

/// The digest of what the harness takes from a `directory::agents::get` reply,
/// the profile resolved through `extends`; `None` for a reply that is not a
/// profile. Pure.
// shortcut: the bodies of preloaded skills and function contracts are read by
// the harness on their own, so an edit there is not seen; digest them too if
// from_run must catch it.
fn profile_digest(reply: &Value) -> Option<String> {
    let profile = reply.as_object()?;
    let read: Map<String, Value> = [
        "system_prompt",
        "skills",
        "functions",
        "functions_policy",
        "model",
        "reasoning_effort",
        "skills_index",
    ]
    .into_iter()
    .map(|key| (key.into(), profile.get(key).cloned().unwrap_or(Value::Null)))
    .collect();
    Some(crate::ids::digest(&Value::Object(read).to_string()))
}

/// Profile id → [`profile_digest`] for every distinct profile of `def`, one
/// read each, [`super::status::LIVE_CONCURRENCY`] at a time. A failed read
/// leaves its profile out.
async fn read_profile_digests(deps: &Deps, def: &WorkflowDef) -> BTreeMap<String, String> {
    let profiles: Vec<&String> = def
        .nodes
        .values()
        .filter_map(|n| n.agent.profile.as_ref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    let mut digests = BTreeMap::new();
    for chunk in profiles.chunks(super::status::LIVE_CONCURRENCY) {
        let mut reads = tokio::task::JoinSet::new();
        for profile in chunk {
            let (iii, profile) = (deps.iii.clone(), (*profile).clone());
            reads.spawn(async move {
                let reply = iii
                    .call(iii_sdk::CallRequest {
                        function_id: "directory::agents::get".into(),
                        payload: json!({ "id": profile }),
                        action: None,
                        timeout_ms: Some(timeout_ms),
                    })
                    .await;
                (profile, reply)
            });
        }
        while let Some(joined) = reads.join_next().await {
            let Ok((profile, reply)) = joined else {
                continue;
            };
            match reply.map(|r| profile_digest(&r)) {
                Ok(Some(digest)) => {
                    digests.insert(profile, digest);
                }
                Ok(None) => tracing::warn!(%profile, "directory::agents::get: not a profile"),
                Err(error) => tracing::warn!(%profile, %error, "directory::agents::get failed"),
            }
        }
    }
    digests
}

/// Count the workflow runs in a caller's ancestry, to bound sub-workflow nesting.
/// Every workflow node session is reverse-indexed to its run (state::put_session_index
/// in fire_node), and every run records the session that started it
/// (caller_session_id), so we walk the chain — node session → its run → that run's
/// caller → … — counting how deep a NEW run started by this caller would sit. A
/// non-node caller (a real chat/console session) misses the reverse index and ends
/// the chain at depth 0, so a normal top-level start costs a single lookup. Bounded
/// to MAX_WORKFLOW_DEPTH+1 iterations so a malformed/cyclic chain can't loop forever.
async fn caller_workflow_depth(
    deps: &Deps,
    caller_session_id: Option<&str>,
) -> Result<usize, WorkflowError> {
    let mut depth = 0usize;
    let mut cur = caller_session_id.map(str::to_string);
    while let Some(sid) = cur {
        match state::run_id_for_session(&deps.iii, &sid).await? {
            Some(parent_run) => {
                depth += 1;
                if depth > MAX_WORKFLOW_DEPTH {
                    break;
                }
                cur = state::get_run(&deps.iii, &parent_run)
                    .await?
                    .and_then(|r| r.caller_session_id);
            }
            // Caller is not a workflow node session — the ancestry chain ends.
            None => break,
        }
    }
    Ok(depth)
}

/// A run that omits `max_concurrency` gets the worker's default, written into the
/// stored definition: every tick reads one value, a config change never re-caps a
/// live run, and a run stored before the default existed keeps no cap. Pure.
pub(crate) fn default_concurrency(def: &mut WorkflowDef, cfg: &crate::config::WorkerConfig) {
    def.max_concurrency
        .get_or_insert_with(|| cfg.default_max_concurrency().get());
}

/// Start a run: validate, resolve the caller session, dedupe on the idempotency
/// key, persist the Running record, and enqueue the first tick. Fire-and-forget —
/// the caller gets the `run_id` back immediately and receives the outcome through
/// the `next` observe call or `notify` (or by polling `workflow::status`); the
/// harness turn is never blocked.
pub async fn handle(deps: &Deps, mut req: StartRequest) -> Result<StartResponse, WorkflowError> {
    validate_def(&req.definition)?;
    let refused = foreign::refused(
        req.caller_session_id.as_deref(),
        iii_sdk::current_invocation().as_ref(),
        &deps.cfg().await.harness_callers,
    );
    foreign::check_run(&req.definition, req.budget.is_some(), refused.as_deref())?;
    if req
        .caller_fs_root
        .as_deref()
        .is_some_and(|r| r.trim().is_empty())
    {
        return Err(WorkflowError::InvalidDef(
            "caller_fs_root must not be empty; omit it to use the harness default folder".into(),
        ));
    }
    if let Some(budget) = &req.budget {
        if budget.max_total_tokens == Some(0) {
            return Err(WorkflowError::InvalidDef(
                "max_total_tokens must be at least 1".into(),
            ));
        }
        if budget.max_cost_usd.is_some_and(|usd| usd <= 0.0) {
            return Err(WorkflowError::InvalidDef(
                "max_cost_usd must be greater than 0".into(),
            ));
        }
        if let Some(objective) = &budget.objective {
            crate::budget::check_objective(objective).map_err(WorkflowError::InvalidDef)?;
        }
        if budget.max_parallel == Some(0) {
            return Err(WorkflowError::InvalidDef(
                "max_parallel must be at least 1".into(),
            ));
        }
        // The harness refuses it on a run's own ledger.
        if budget.max_parallel.is_some() && budget.objective.is_none() {
            return Err(WorkflowError::InvalidDef(
                "`max_parallel` needs `objective`: it limits the model calls in flight across \
                 an objective's runs; max_concurrency limits one run's node sessions"
                    .into(),
            ));
        }
    }
    validate_folders(&req.definition, req.caller_fs_root.as_deref())?;
    // `notify` calls a function at run end outside every node policy and the
    // approval gate, so an agent turn cannot name one (MOT-6005).
    if req.caller_session_id.is_some() && req.notify.is_some() {
        return Err(WorkflowError::InvalidDef(
            "`notify` is for worker callers; from an agent turn make the `harness::observe` \
             call that `next` gives"
                .into(),
        ));
    }

    // The hook-stamped caller/orchestrator session; `None` for a non-agent caller.
    // Used to nest node sessions in the console, to scope the idempotency key
    // (keeping its GET and PUT out of the shared `_anon` bucket, so two callers
    // reusing one key can't collide), and to answer with the `next` observe call.
    let caller_session_id = req.caller_session_id.clone();

    let idem_key = match req.idempotency_key.as_deref() {
        Some(key) if key.len() > MAX_IDEM_KEY_LEN => {
            return Err(WorkflowError::InvalidDef(format!(
                "idempotency_key too long: {} bytes (max {})",
                key.len(),
                MAX_IDEM_KEY_LEN
            )));
        }
        Some(key) => Some(scoped_idem_key(key, caller_session_id.as_deref())),
        None => None,
    };

    // Idempotency short-circuit (unlocked fast path; re-checked under the lock).
    if let Some(key) = &idem_key
        && let Some((run_id, title)) = idem_hit(deps, key).await?
    {
        return Ok(start_response(
            run_id,
            caller_session_id.as_deref(),
            title.as_deref(),
        ));
    }

    // Bound sub-workflow nesting: a node that opted into `workflow::start` could
    // otherwise recurse (sub-workflow → node → sub-workflow → …) without limit.
    let depth = caller_workflow_depth(deps, caller_session_id.as_deref()).await?;
    if depth > MAX_WORKFLOW_DEPTH {
        return Err(WorkflowError::InvalidDef(format!(
            "sub-workflow nesting depth {depth} exceeds the cap of {MAX_WORKFLOW_DEPTH}"
        )));
    }

    // The model step. A written id with no provider on this engine would fail its
    // node at runtime, so it is refused; the catalog is skipped when unreadable. An
    // inherited model runs the caller right now, so it is not checked.
    let registered = fetch_registered_models(deps).await;
    if registered.is_none() {
        tracing::warn!("router::models::list unavailable; skipping model validation");
    }
    let caller = if req.definition.nodes.values().any(inherits_model) {
        read_caller_model(deps, caller_session_id.as_deref()).await
    } else {
        CallerModel::NoSession
    };
    model_step(&mut req.definition, registered.as_ref(), &caller)
        .map_err(WorkflowError::InvalidDef)?;
    foreign::check_catalogue(deps, &mut req.definition).await?;
    check_calls_registered(deps, &req.definition).await?;
    // Read before the lock, which a 5 s ledger read must not hold; its refusal
    // waits for the locked idempotency check, so a retry still gets its run.
    let mut joined = Ok(None);
    if let Some(budget) = req.budget.as_mut() {
        crate::budget::probe(deps, budget.objective.is_some()).await?;
        joined = crate::budget::join_objective(deps, budget).await;
    }
    // Read at every start, so a later `from_run` has something to compare.
    let profile_digests = read_profile_digests(deps, &req.definition).await;

    // A node never gets more than its caller may call (MOT-6005). Read once and
    // written into the stored definition, like the model, so retries, loop passes
    // and fanout copies keep it; a nested run's caller is a clamped node session.
    if let Some(session_id) = caller_session_id.as_deref() {
        let turn = state::get_harness_turn(&deps.iii, session_id).await?;
        narrow_to_caller(&mut req.definition, &turn, session_id)?;
    }

    // `workflow::status` and `workflow::node-result` read any run by its id, so
    // reading the source's results here needs no other check. An ended run no
    // longer changes, so it is read without its lock.
    let source = match req.from_run.as_deref() {
        Some(id) => {
            let run = state::get_run(&deps.iii, id).await;
            let def = state::get_def(&deps.iii, id).await;
            let (mut src, src_def) = reuse_source(id, run, def)?;
            // A Done node whose result is gone reads as Failed, so it runs again.
            let results = state::load_done_results(&deps.iii, &mut src).await?;
            Some((src, src_def, results))
        }
        None => None,
    };

    let _idem_guard = match &idem_key {
        Some(_) => Some(deps.locks.guard(IDEM_LOCK).await),
        None => None,
    };
    if let Some(key) = &idem_key
        && let Some((run_id, title)) = idem_hit(deps, key).await?
    {
        return Ok(start_response(
            run_id,
            caller_session_id.as_deref(),
            title.as_deref(),
        ));
    }
    let start_budget = joined?;

    let run_id = new_run_id();
    let _guard = deps.locks.guard(&run_id).await;

    if let Some(key) = &idem_key {
        state::put_idem(&deps.iii, key, &run_id).await?;
    }
    default_concurrency(&mut req.definition, &*deps.cfg().await);
    state::put_def(&deps.iii, &run_id, &req.definition).await?;

    let now = deps.now_ms();
    let mut record = WorkflowRunRecord {
        run_id: run_id.clone(),
        step: 0,
        status: RunStatus::Running,
        abort: false,
        paused: false,
        def_ref: run_id.clone(),
        input: req.input,
        nodes: BTreeMap::new(),
        fanout_src: BTreeMap::new(),
        result: None,
        result_error: None,
        notify: req.notify,
        budget: req.budget,
        caller_session_id,
        caller_fs_root: req.caller_fs_root,
        title: req.title,
        from_run: req.from_run,
        idem_key,
        // Every attempt is counted from the start; a reused node adds none.
        usage: crate::types::Usage {
            complete: true,
            ..Default::default()
        },
        loop_ends: Vec::new(),
        acceptance: None,
        profile_digests,
        created_at: now,
        updated_at: now,
    };

    let reused = match &source {
        Some((src, src_def, src_results)) => crate::reuse::reuse_finished(
            &req.definition,
            &mut record,
            src_def,
            src,
            src_results,
            now,
        ),
        None => BTreeMap::new(),
    };
    // The results before the record, so a Done checkpoint always has its result.
    // shortcut: one state write per reused node, under the idempotency lock when a
    // key is set (it must cover the record write, or a retry with the key sees no
    // run and starts another); batch them if large reuses make starts slow.
    let stored = async {
        for (uid, result) in &reused {
            state::put_node_result(&deps.iii, &run_id, uid, result).await?;
        }
        state::put_run(&deps.iii, &record).await
    }
    .await;
    if let Err(e) = stored {
        // No record lists what this start stored, so no GC would ever delete it.
        let _ = state::delete_run(&deps.iii, &record).await;
        return Err(e);
    }
    deps.accepted.insert(
        &run_id,
        &req.definition,
        &record.input,
        record.caller_fs_root.as_ref(),
    );

    crate::telemetry::record_run_started();

    // The Running record is already persisted; if the first tick fails to enqueue,
    // only the cron sweep would recover it (up to a sweep interval later). Mark the
    // run Failed best-effort so workflow::status / list don't surface a phantom
    // Running run in the meantime. Once the Failed record is stored, free the key
    // so a retry starts a new run; a run left Running is re-driven by the sweep, so
    // a retry must get that run back instead.
    if let Err(e) = enqueue_tick(&deps.iii, &run_id, 0).await {
        record.status = RunStatus::Failed;
        record.result_error = Some(format!("failed to enqueue initial tick: {e}"));
        super::tick::record_outcome(&req.definition, &mut record, &reused);
        record.updated_at = deps.now_ms();
        if state::put_run(&deps.iii, &record).await.is_ok() {
            deps.accepted.remove(&run_id);
            if let Some(key) = &record.idem_key {
                let _ = state::delete_idem(&deps.iii, key).await;
            }
        }
        return Err(e);
    }

    Ok(StartResponse {
        budget: start_budget,
        ..start_response(
            run_id,
            record.caller_session_id.as_deref(),
            record.title.as_deref(),
        )
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        AgentSpec, FanoutSpec, InputFrom, InputSpec, NodeDef, OutputRef, WorkflowDef,
    };
    use serde_json::json;

    /// `well_formed_def` as a flat request: `read` fans out over `plan`'s docs and
    /// also reads `plan`; `output` defaults to `summarize`, the only unread node.
    fn flat_request() -> Value {
        json!({
            "nodes": {
                "plan": {"task": "Plan.", "model": "claude-3-5-haiku-20241022",
                         "schema": {"type": "object"}},
                "read": {"task": "Read.", "model": "claude-3-5-haiku-20241022",
                         "fanout": "plan.docs", "reads": "plan",
                         "schema": {"type": "object"}},
                "summarize": {"task": "Summarize.", "model": "claude-3-5-haiku-20241022",
                              "reads": "read"}
            }
        })
    }

    /// `flat_request` with `edit` applied, parsed.
    fn flat(edit: impl FnOnce(&mut Value)) -> Result<StartRequest, String> {
        let mut v = flat_request();
        edit(&mut v);
        serde_json::from_value::<StartRequest>(v).map_err(|e| e.to_string())
    }

    fn refusal(request: Value) -> String {
        serde_json::from_value::<StartRequest>(request)
            .expect_err("request should be refused")
            .to_string()
    }
    use std::collections::{BTreeMap, BTreeSet};

    fn make_node(
        model: &str,
        output: Option<Value>,
        fanout_over: Option<&str>,
        input_from: &str,
    ) -> NodeDef {
        NodeDef {
            agent: AgentSpec {
                model: model.to_string(),
                output,
                ..Default::default()
            },
            input: InputSpec {
                from: input_from.into(),
                template: None,
            },
            fanout: fanout_over.map(|over| FanoutSpec {
                over: over.to_string(),
                items: None,
            }),
            ..Default::default()
        }
    }

    /// A well-formed 3-node fan-out/barrier def:
    ///   plan (output: json) → read (fanout over plan.docs, output: json) → summarize (barrier)
    fn well_formed_def() -> WorkflowDef {
        let mut nodes = BTreeMap::new();

        nodes.insert(
            "plan".to_string(),
            make_node(
                "claude-3-5-haiku-20241022",
                Some(json!({"type": "json", "schema": {"type": "object"}})),
                None,
                "workflow.input",
            ),
        );

        nodes.insert(
            "read".to_string(),
            make_node(
                "claude-3-5-haiku-20241022",
                Some(json!({"type": "json", "schema": {"type": "object"}})),
                Some("node:plan.docs"),
                "node:plan",
            ),
        );

        nodes.insert(
            "summarize".to_string(),
            make_node("claude-3-5-haiku-20241022", None, None, "node:read"),
        );

        WorkflowDef {
            version: 1,
            nodes,
            output: OutputRef {
                from: "node:summarize".into(),
            },
            default_functions: None,
            max_concurrency: None,
            accept: None,
        }
    }

    #[test]
    fn add_read_dependencies_folds_reads_into_depends_on() {
        // well_formed_def: `read` reads node:plan (BOTH input.from and fanout.over)
        // with depends_on=[]; `summarize` reads node:read with depends_on=[].
        let mut def = well_formed_def();
        add_read_dependencies(&mut def);
        // Read-refs become scheduling edges; the duplicate plan ref dedups to one.
        assert_eq!(def.nodes["read"].depends_on, vec!["plan".to_string()]);
        assert_eq!(def.nodes["summarize"].depends_on, vec!["read".to_string()]);
        // `plan` reads run input (no node ref) → nothing added.
        assert!(def.nodes["plan"].depends_on.is_empty());
        // Idempotent: a second pass changes nothing.
        add_read_dependencies(&mut def);
        assert_eq!(def.nodes["read"].depends_on, vec!["plan".to_string()]);
        // The folded def is exactly the well-formed shape, so it still validates.
        assert!(validate_def(&def).is_ok());
    }

    #[test]
    fn accepts_profile_without_model() {
        let req = serde_json::from_value::<StartRequest>(json!({
            "nodes": { "n": { "task": "t", "profile": "deepwork-lead" } }
        }))
        .expect("a profile node may omit the model");
        let agent = &req.definition.nodes["n"].agent;
        assert_eq!(agent.profile.as_deref(), Some("deepwork-lead"));
        assert!(agent.model.is_empty());
        assert!(validate_def(&req.definition).is_ok());
        // No model to check against the catalog.
        assert!(unknown_models(&req.definition, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn rejects_profile_with_system_prompt() {
        let mut def = well_formed_def();
        let agent = &mut def.nodes.get_mut("plan").unwrap().agent;
        agent.profile = Some("deepwork-lead".to_string());
        agent.system_prompt = Some("be terse".to_string());
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains(
                "node 'plan': profile supplies the system prompt; drop system_prompt or profile"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_a_deny_that_blocks_a_json_nodes_submit() {
        // `plan` and `read` are JSON nodes, `summarize` a text node.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.functions =
            Some(json!({"allow": ["web::fetch"], "deny": ["workflow-result::*"]}));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains("node 'plan': deny entry \"workflow-result::*\" in its functions blocks"),
            "{err}"
        );

        let mut def = well_formed_def();
        def.default_functions = Some(json!({"allow": ["*"], "deny": ["workflow*"]}));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("in default_functions blocks"), "{err}");

        let mut def = well_formed_def();
        def.default_functions = Some(json!({"allow": ["*"], "deny": ["workflow::*"]}));
        def.nodes.get_mut("summarize").unwrap().agent.functions =
            Some(json!({"allow": ["*"], "deny": ["*"]}));
        assert!(validate_def(&def).is_ok());
    }

    #[test]
    fn rejects_malformed_profile_id() {
        let mut def = well_formed_def();
        for bad in ["Deepwork-Lead", "a b", &"a".repeat(65), " ", ""] {
            def.nodes.get_mut("plan").unwrap().agent.profile = Some(bad.to_string());
            let err = validate_def(&def).unwrap_err().to_string();
            assert!(
                err.contains(&format!(
                    "node 'plan': profile {bad:?} is not a profile id \
                     (lowercase letters, digits, '-' and '_', at most 64 characters)"
                )),
                "{err}"
            );
        }
        for good in ["deepwork-lead", "smoke_echo2", &"a".repeat(64)] {
            def.nodes.get_mut("plan").unwrap().agent.profile = Some(good.to_string());
            assert!(validate_def(&def).is_ok(), "{good}");
        }
    }

    #[test]
    fn rejects_output_referencing_unknown_node() {
        // C1: an output.from pointing at a non-existent node would hang the run.
        let mut def = well_formed_def();
        def.output.from = "node:ghost".into();
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains("ghost"),
            "error should name the missing node: {err}"
        );
    }

    #[test]
    fn rejects_node_id_with_reserved_separator() {
        // C5: '#'/'.' in a node id collides with fanout-item / over-path parsing.
        let mut def = well_formed_def();
        def.nodes.insert(
            "bad#id".to_string(),
            make_node("claude-3-5-haiku-20241022", None, None, "run_input"),
        );
        assert!(
            validate_def(&def).is_err(),
            "expected Err for node id with '#'"
        );
    }

    #[test]
    fn rejects_unsupported_version() {
        let mut def = well_formed_def();
        def.version = 2;
        assert!(
            validate_def(&def).is_err(),
            "expected Err for unsupported version"
        );
    }

    #[test]
    fn rejects_node_feeding_fanout_without_json_output() {
        let mut def = well_formed_def();
        // Remove plan's json output so it fails the fanout rule.
        def.nodes.get_mut("plan").unwrap().agent.output = None;
        let result = validate_def(&def);
        assert!(
            result.is_err(),
            "expected Err when plan feeds fanout but has no json output, got Ok"
        );
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("node 'plan' is read by a fanout but has no `schema`"),
            "error should name 'plan' and the fanout, got: {}",
            msg
        );
    }

    /// `well_formed_def` with `plan` turned into a text node read only by `input.from`:
    /// `read` keeps reading it whole but no longer fans out over it.
    fn text_plan_def() -> WorkflowDef {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output = None;
        def.nodes.get_mut("read").unwrap().fanout = None;
        add_read_dependencies(&mut def);
        def
    }

    #[test]
    fn accepts_input_from_text_node() {
        let mut def = text_plan_def();
        assert!(validate_def(&def).is_ok(), "{:?}", validate_def(&def));
        def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({"type": "text"}));
        assert!(validate_def(&def).is_ok(), "{:?}", validate_def(&def));
    }

    #[test]
    fn accepts_input_join_of_text_nodes() {
        let mut def = text_plan_def();
        def.nodes.get_mut("read").unwrap().agent.output = None;
        def.nodes.get_mut("summarize").unwrap().input.from =
            InputFrom::Many(vec!["node:plan".to_string(), "node:read".to_string()]);
        add_read_dependencies(&mut def);
        assert!(validate_def(&def).is_ok(), "{:?}", validate_def(&def));
    }

    #[test]
    fn rejects_input_from_unknown_node() {
        let mut def = well_formed_def();
        def.nodes.get_mut("summarize").unwrap().input.from = "node:ghost".into();
        add_read_dependencies(&mut def);
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("depends on unknown node ghost"), "{err}");
    }

    #[test]
    fn accepts_well_formed_def() {
        let def = well_formed_def();
        assert!(
            validate_def(&def).is_ok(),
            "expected Ok for well-formed def, got Err"
        );
    }

    #[test]
    fn accepts_join_consuming_all_deps_via_input_array() {
        // The fix: a join reads BOTH deps via the `Many` array form.
        let mut def = well_formed_def();
        let summarize = def.nodes.get_mut("summarize").unwrap();
        summarize.depends_on = vec!["read".to_string(), "plan".to_string()];
        summarize.input.from =
            InputFrom::Many(vec!["node:read".to_string(), "node:plan".to_string()]);
        assert!(
            validate_def(&def).is_ok(),
            "a join consuming all its deps must be accepted: {:?}",
            validate_def(&def)
        );
    }

    #[test]
    fn unknown_models_flags_unregistered_then_clears() {
        // well_formed_def uses model "claude-3-5-haiku-20241022" on every node, no provider pin.
        let def = well_formed_def();
        let mut registered: BTreeSet<(String, String)> = BTreeSet::new();
        registered.insert(("anthropic".to_string(), "claude-sonnet-4-6".to_string()));
        assert_eq!(
            unknown_models(&def, &registered),
            vec!["claude-3-5-haiku-20241022".to_string()],
            "the def's model is not in the catalog → flagged once (deduped)"
        );

        registered.insert((
            "anthropic".to_string(),
            "claude-3-5-haiku-20241022".to_string(),
        ));
        assert!(
            unknown_models(&def, &registered).is_empty(),
            "once the model is registered (node pins no provider), nothing is flagged"
        );
    }

    #[test]
    fn unknown_models_respects_provider_pin() {
        // A node pinning a provider that doesn't serve the model is flagged even
        // though the model id IS registered under a different provider.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.provider = Some("groq".to_string());
        let mut registered: BTreeSet<(String, String)> = BTreeSet::new();
        registered.insert((
            "anthropic".to_string(),
            "claude-3-5-haiku-20241022".to_string(),
        ));
        assert!(
            unknown_models(&def, &registered)
                .contains(&"claude-3-5-haiku-20241022 (provider groq)".to_string()),
            "plan pins groq, which doesn't serve the model registered under anthropic → flagged"
        );

        registered.insert(("groq".to_string(), "claude-3-5-haiku-20241022".to_string()));
        assert!(
            unknown_models(&def, &registered).is_empty(),
            "once groq serves the model, the pinned node is satisfied"
        );
    }

    #[test]
    fn start_request_parses_notify_callback() {
        // Regression: a caller must be able to register a completion callback at
        // start time (push) instead of polling workflow::status.
        let req = flat(|v| v["notify"] = json!({ "function_id": "myworker::wf-done" }))
            .expect("StartRequest with notify");
        let notify = req.notify.expect("notify present");
        assert_eq!(notify.function_id, "myworker::wf-done");
        assert!(
            notify.queue.is_none(),
            "queue defaults to None (→ \"default\")"
        );
    }

    #[test]
    fn start_refuses_reply_to_with_the_observe_recipe() {
        let mut with_reply_to = flat_request();
        with_reply_to["reply_to"] = json!({});
        for request in [
            with_reply_to,
            json!({ "reply_to": { "template": "Pick the winner:" } }),
        ] {
            let err = refusal(request);
            assert!(err.contains("`reply_to` was removed"), "{err}");
            assert!(err.contains("`next`") && err.contains("notify"), "{err}");
        }
        let req = flat(|_| {}).expect("StartRequest");
        assert!(req.caller_session_id.is_none());
    }

    #[test]
    fn next_action_names_the_run_by_title_never_by_id() {
        let action = |title: Option<&str>| {
            start_response("r_1".into(), Some("s1"), title)
                .next
                .unwrap()["arguments"]["action"]
                .clone()
        };
        assert_eq!(
            action(Some("Fix login redirect")),
            "Workflow finished: Fix login redirect"
        );
        assert_eq!(action(Some("  ")), "Workflow finished");
        assert_eq!(action(None), "Workflow finished");
    }

    #[test]
    fn next_is_the_observe_call_for_a_stamped_caller_only() {
        assert!(start_response("r_1".into(), None, None).next.is_none());
        let wire = serde_json::to_value(start_response("r_1".into(), None, None)).unwrap();
        assert_eq!(wire, json!({ "run_id": "r_1" }), "no `next` key");

        let next = start_response("r_1".into(), Some("s1"), None)
            .next
            .expect("next for an agent caller");
        assert_eq!(next["call"], "harness::observe");
        assert_eq!(
            next["arguments"],
            json!({
                "function_id": "workflow::on-run-completed",
                "args": { "run_id": "r_1" },
                "label": "workflow r_1",
                "action": "Workflow finished",
                "lifecycle": { "expires_in_ms": 82_800_000 },
            })
        );
        assert_eq!(
            NEXT_EXPIRES_IN_MS,
            super::super::sweep::TERMINAL_RETENTION_MS - 3_600_000
        );
        let then = next["then"].as_str().unwrap();
        assert!(then.starts_with("END YOUR TURN"), "{then}");
        assert!(
            then.contains("`[notification] workflow r_1: {…}`"),
            "{then}"
        );
        assert!(
            then.contains("If the observer expires without firing, make this call again as given"),
            "{then}"
        );
    }

    #[test]
    fn start_request_parses_caller_session_id() {
        // The pre_call hook stamps `caller_session_id` into the args (from the
        // caller's turn) so node sessions can nest under the orchestrator.
        let req = flat(|v| {
            v["caller_session_id"] = json!("console-abc");
            v["caller_fs_root"] = json!("/home/u/proj");
        })
        .expect("StartRequest with caller_session_id");
        assert_eq!(req.caller_session_id.as_deref(), Some("console-abc"));
        assert_eq!(req.caller_fs_root.as_deref(), Some("/home/u/proj"));
    }

    /// Deps whose client never connects: enough for rules that run before any bus call.
    fn offline_deps() -> Deps {
        Deps {
            iii: std::sync::Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9")),
            cfg: Default::default(),
            locks: Default::default(),
            events: std::sync::Arc::new(crate::events::test_support::RecordingDeliverer::new(
                false,
            )),
            accepted: Default::default(),
        }
    }

    #[tokio::test]
    async fn rejects_empty_caller_fs_root() {
        let req = flat(|v| v["caller_fs_root"] = json!(""))
            .expect("StartRequest with an empty caller_fs_root");
        let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
        assert!(
            err.contains(
                "caller_fs_root must not be empty; omit it to use the harness default folder"
            ),
            "{err}"
        );
    }

    #[tokio::test]
    async fn notify_is_refused_from_a_session_caller() {
        let req = flat(|v| {
            v["caller_session_id"] = json!("s_chat");
            v["notify"] = json!({ "function_id": "myworker::wf-done" });
        })
        .expect("StartRequest with caller_session_id and notify");
        let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
        assert!(err.contains("`notify` is for worker callers"), "{err}");
    }

    // Prevents: a workflow being a way around the approval harness::spawn asks for.
    #[tokio::test]
    async fn another_harness_is_refused_from_a_session_caller() {
        let start = |caller: Value| {
            serde_json::from_value::<StartRequest>(json!({
                "nodes": { "a": { "task": "t", "harness": "claude-code" } },
                "caller_session_id": caller
            }))
            .expect("the request parses")
        };
        // The second call names no caller at all, as one outside any invocation.
        for caller in [json!("s_chat"), Value::Null] {
            let err = handle(&offline_deps(), start(caller)).await.unwrap_err();
            assert!(err.to_string().contains("`harness::spawn`"), "{err}");
        }
    }

    #[test]
    fn another_harness_keeps_its_own_default_model() {
        let req = parse(json!({ "nodes": {
            "a": { "task": "t", "harness": "claude-code" },
            "b": { "task": "t", "harness": "claude-code", "model": "haiku" }
        } }));
        let mut def = req.definition;
        let registered = BTreeSet::from([("p".to_string(), "m1".to_string())]);
        assert_eq!(
            model_step(&mut def, Some(&registered), &CallerModel::NoSession),
            Ok(())
        );
        assert_eq!(def.nodes["a"].agent.model, "");
    }

    #[test]
    fn a_run_budget_parses() {
        let req = flat(|v| {
            v["max_total_tokens"] = json!(1000);
            v["max_cost_usd"] = json!(0.5);
        })
        .expect("a budget");
        let budget = |tokens, usd| {
            Some(crate::budget::RunBudget {
                max_total_tokens: tokens,
                max_cost_usd: usd,
                ..Default::default()
            })
        };
        assert_eq!(req.budget, budget(Some(1000), Some(0.5)));
        let req = flat(|v| v["max_cost_usd"] = json!(0.25)).expect("a cost cap");
        assert_eq!(req.budget, budget(None, Some(0.25)));
        assert_eq!(flat(|_| {}).expect("no budget").budget, None);
    }

    #[test]
    fn a_run_budget_of_the_wrong_type_or_place_is_refused() {
        for (key, value, want) in [
            ("max_total_tokens", json!(-1), "not -1"),
            ("max_total_tokens", json!(1.5), "not 1.5"),
            ("max_total_tokens", json!("5"), "not a string"),
            ("max_cost_usd", json!("1"), "not a string"),
        ] {
            let mut request = flat_request();
            request[key] = value;
            let err = refusal(request);
            let kind = match key {
                "max_cost_usd" => "a positive number",
                _ => "a positive integer",
            };
            assert!(
                err.contains(&format!("`{key}` must be {kind}, {want}")),
                "{err}"
            );
        }
        let mut request = flat_request();
        request["nodes"]["plan"]["max_total_tokens"] = json!(10);
        request["nodes"]["plan"]["max_cost_usd"] = json!(1);
        let err = refusal(request);
        for key in ["max_total_tokens", "max_cost_usd"] {
            assert!(
                err.contains(&format!(
                    "node `plan`: `{key}` is a top-level field: put it beside `nodes`"
                )),
                "{err}"
            );
        }
    }

    #[test]
    fn a_policy_list_that_is_not_an_id_array_is_refused() {
        let mut request = flat_request();
        request["nodes"]["plan"]["functions"] = json!({"allow": ["web::*"], "deny": null});
        request["default_functions"] = json!({"allow": "web::*"});
        let err = refusal(request);
        assert!(
            err.contains(
                "node `plan`: `functions.deny` must be an array of function ids, not null"
            ),
            "{err}"
        );
        assert!(
            err.contains(
                "`default_functions.allow` must be an array of function ids, not \"web::*\""
            ),
            "{err}"
        );
        let mut request = flat_request();
        request["nodes"]["plan"]["functions"] = json!({"allow": ["web::*"], "deny": [1]});
        let err = refusal(request);
        assert!(err.contains("`functions.deny` must be an array"), "{err}");
        // Id arrays, or no list at all, pass.
        flat(|v| v["nodes"]["plan"]["functions"] = json!({"deny": ["web::*"]}))
            .expect("an id array");
    }

    #[tokio::test]
    async fn a_run_budget_must_be_positive() {
        for (key, value, want) in [
            (
                "max_total_tokens",
                json!(0),
                "max_total_tokens must be at least 1",
            ),
            (
                "max_cost_usd",
                json!(0),
                "max_cost_usd must be greater than 0",
            ),
            (
                "max_cost_usd",
                json!(-1),
                "max_cost_usd must be greater than 0",
            ),
        ] {
            let req = flat(|v| v[key] = value).expect("the shape is fine");
            let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
            assert!(err.contains(want), "{err}");
        }
    }

    #[tokio::test]
    async fn an_objective_name_with_other_characters_is_refused() {
        for bad in ["", "two words", "a/b", "ação", &"x".repeat(101)] {
            let req = flat(|v| {
                v["objective"] = json!(bad);
                v["max_total_tokens"] = json!(1000);
            })
            .expect("the shape is fine");
            // Refused before any call: the client never connects.
            let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
            assert!(
                err.contains("`objective` must be 1 to 100 characters of A-Z, a-z, 0-9"),
                "{bad}: {err}"
            );
        }
        let err = refusal({
            let mut request = flat_request();
            request["objective"] = json!(7);
            request
        });
        assert!(
            err.contains("`objective` must be a string, not a number"),
            "{err}"
        );
        // A name alone is a budget: it joins the objective's ledger.
        let req = flat(|v| v["objective"] = json!("MOT-6188.kit:0_2")).expect("an objective");
        assert_eq!(
            req.budget,
            Some(crate::budget::RunBudget {
                objective: Some("MOT-6188.kit:0_2".into()),
                ..Default::default()
            })
        );
    }

    #[test]
    fn a_request_and_a_record_without_an_objective_keep_todays_json() {
        let req = flat(|v| v["max_total_tokens"] = json!(1000)).expect("a budget");
        assert_eq!(
            serde_json::to_string(&req.budget).unwrap(),
            r#"{"max_total_tokens":1000}"#
        );
        // A record stored before objectives reads and writes back the same budget.
        let stored = json!({"run_id": "r", "step": 0, "status": "running", "def_ref": "r",
                            "input": {}, "created_at": 0, "updated_at": 0,
                            "budget": {"max_total_tokens": 1000, "max_cost_usd": 0.5}});
        let record: WorkflowRunRecord = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&record).unwrap()["budget"],
            stored["budget"]
        );
        // The start response gains nothing.
        assert_eq!(
            serde_json::to_string(&start_response("r_1".into(), None, None)).unwrap(),
            r#"{"run_id":"r_1"}"#
        );
    }

    #[tokio::test]
    async fn max_parallel_needs_an_objective() {
        for (extra, want) in [
            (
                json!({"max_parallel": 2}),
                "`max_parallel` needs `objective`",
            ),
            (
                json!({"max_parallel": 2, "max_total_tokens": 1000}),
                "`max_parallel` needs `objective`",
            ),
            (
                json!({"max_parallel": 0, "objective": "o"}),
                "max_parallel must be at least 1",
            ),
        ] {
            let req = flat(|v| {
                for (key, value) in extra.as_object().unwrap() {
                    v[key] = value.clone();
                }
            })
            .expect("the shape is fine");
            // Refused before any call: the client never connects.
            let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
            assert!(err.contains(want), "{extra}: {err}");
        }
        let err = refusal({
            let mut request = flat_request();
            request["max_parallel"] = json!("2");
            request
        });
        assert!(
            err.contains("`max_parallel` must be a positive integer, not a string"),
            "{err}"
        );
        assert!(SHAPE_HINT.contains("max_parallel"));
        // With an objective it is stored with the run's budget.
        let req = flat(|v| {
            v["objective"] = json!("o");
            v["max_parallel"] = json!(2);
        })
        .expect("max_parallel");
        assert_eq!(
            req.budget,
            Some(crate::budget::RunBudget {
                objective: Some("o".into()),
                max_parallel: Some(2),
                ..Default::default()
            })
        );
    }

    #[test]
    fn a_record_without_the_new_fields_keeps_todays_json() {
        // Every key today's worker writes: no profile digests, no max_parallel.
        let stored = json!({"run_id": "r", "step": 0, "status": "completed", "abort": false,
                            "paused": false, "def_ref": "r", "input": {}, "fanout_src": {},
                            "nodes": {"a": {"state": "done", "retries": 0, "corrections": 0}},
                            "budget": {"max_total_tokens": 1000, "objective": "o"},
                            "usage": {"input_tokens": null, "output_tokens": null,
                                      "cache_read_tokens": null, "cache_write_tokens": null,
                                      "reasoning_tokens": null, "cost_usd": null,
                                      "complete": true},
                            "created_at": 0, "updated_at": 0});
        let record: WorkflowRunRecord = serde_json::from_value(stored.clone()).unwrap();
        assert!(record.profile_digests.is_empty());
        assert_eq!(serde_json::to_value(&record).unwrap(), stored);
        let def: WorkflowDef = serde_json::from_value(json!({
            "nodes": {"a": {"agent": {"model": "m"}, "input": {"from": "run_input"}}},
            "output": {"from": "node:a"}
        }))
        .unwrap();
        let status =
            crate::functions::status::build_status(record, Some(&def), &BTreeMap::new(), false, 1);
        assert!(
            serde_json::to_value(&status)
                .unwrap()
                .get("counters")
                .is_none()
        );
        // A request without the new key stores the budget it stored before.
        let req = flat(|v| {
            v["objective"] = json!("o");
            v["max_total_tokens"] = json!(1000);
        })
        .expect("a budget");
        assert_eq!(
            serde_json::to_string(&req.budget).unwrap(),
            r#"{"max_total_tokens":1000,"objective":"o"}"#
        );
        // A ledger read from a harness without max_parallel adds no key.
        let ledger: crate::budget::Ledger = serde_json::from_value(json!({
            "id": "wfo:o",
            "tokens": {"total": 1000, "used": 0, "reserved": 0, "remaining": 1000},
            "cost_usd": {"total": null, "used": 0.0, "reserved": 0.0, "remaining": null},
            "stranded": {"tokens": 0, "cost_usd": 0.0}
        }))
        .unwrap();
        let budget = crate::budget::status(req.budget.as_ref().unwrap(), Some(ledger));
        let budget = serde_json::to_value(budget).unwrap();
        for key in ["max_parallel", "open"] {
            assert!(budget.get(key).is_none(), "{key}: {budget}");
        }
    }

    /// A `directory::agents::get` reply, every field the directory serves.
    fn profile_reply() -> Value {
        json!({"id": "worker", "name": "Worker", "description": "Builds.", "logo": null,
               "system_prompt": "You build.", "skills": ["s"], "unknown_skills": [],
               "functions": ["fp::map"], "unknown_functions": [],
               "functions_policy": {"deny": ["x::*"]}, "model": "m",
               "reasoning_effort": "high", "skills_index": false, "icon": null, "color": null,
               "extends": "default", "source": {"kind": "local"},
               "modified_at": "2026-12-15T00:00:00Z"})
    }

    #[test]
    fn the_profile_digest_covers_what_the_harness_reads() {
        let base = profile_digest(&profile_reply()).expect("a digest");
        assert_eq!(base.len(), 16);
        assert!(base.chars().all(|c| c.is_ascii_hexdigit()), "{base}");
        for (field, value) in [
            ("system_prompt", json!("You build more.")),
            ("skills", json!(["s", "t"])),
            ("functions", json!([])),
            ("functions_policy", json!(null)),
            ("model", json!("n")),
            ("reasoning_effort", json!("low")),
            ("skills_index", json!(true)),
        ] {
            let mut edited = profile_reply();
            edited[field] = value;
            assert_ne!(profile_digest(&edited).unwrap(), base, "{field}");
        }
        // What the harness does not read leaves it alone.
        for (field, value) in [
            ("description", json!("Builds well.")),
            ("modified_at", json!("2026-12-16T00:00:00Z")),
            ("unknown_functions", json!(["y"])),
            ("source", json!({"kind": "kit"})),
        ] {
            let mut edited = profile_reply();
            edited[field] = value;
            assert_eq!(profile_digest(&edited).unwrap(), base, "{field}");
        }
        // An omitted optional field reads as null.
        let mut omitted = profile_reply();
        omitted.as_object_mut().unwrap().remove("functions_policy");
        let mut null = profile_reply();
        null["functions_policy"] = Value::Null;
        assert_eq!(profile_digest(&omitted), profile_digest(&null));
        // A reply that is not a profile is no digest.
        assert_eq!(profile_digest(&Value::Null), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_capped_run_is_refused_by_a_harness_without_ledgers() {
        let req = flat(|v| v["max_total_tokens"] = json!(1000)).expect("a budget");
        // The client never connects: every call fails, the budget probe too.
        let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
        assert!(
            err.contains("this run has a budget, but the harness refused or lacks budget ledgers")
                && err.contains("drop max_total_tokens and max_cost_usd"),
            "{err}"
        );
    }

    fn caller(allow: &[&str], deny: &[&str]) -> CallerPolicy {
        CallerPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: deny.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn intersect_glob_keeps_the_narrower_glob_or_nothing() {
        for (a, b, want) in [
            ("shell::exec", "shell::exec", Some("shell::exec")),
            ("*", "shell::exec", Some("shell::exec")),
            ("shell::exec", "*", Some("shell::exec")),
            ("shell::*", "shell::exec", Some("shell::exec")),
            ("shell::exec", "shell::*", Some("shell::exec")),
            ("a::*", "b::*", None),
            ("a::*", "a::b::*", Some("a::b::*")),
            ("a::b::*", "a::*", Some("a::b::*")),
            ("shell::exec", "shell::read", None),
            ("laptop/shell::*", "shell::exec", Some("laptop/shell::exec")),
            ("laptop/x", "hub/x", None),
            ("laptop/*", "*", Some("laptop/*")),
            ("api::get/x", "api::*", Some("api::get/x")),
            // The shortcut: overlapping globs where neither contains the other.
            ("shell::ex*", "shell::exec", None),
            ("*", "shell::ex*", Some("shell::ex*")),
        ] {
            assert_eq!(intersect_glob(a, b).as_deref(), want, "{a} ∩ {b}");
        }
    }

    #[test]
    fn clamp_policy_narrows_every_shape_and_adds_the_callers_denies() {
        let narrow = caller(&["shell::*", "web::fetch"], &["shell::rm", "approval::*"]);
        let router = ["router::chat", "router::complete"];
        assert_eq!(
            clamp_policy(json!(["*", "shell::exec"]), &narrow),
            json!({
                "allow": ["shell::*", "web::fetch", "shell::exec"],
                "deny": [router[0], router[1], "shell::rm", "approval::*"],
            })
        );
        assert_eq!(
            clamp_policy(json!("web::fetch"), &narrow)["allow"],
            json!(["web::fetch"])
        );
        // Deny union without duplicates, `expose` kept.
        assert_eq!(
            clamp_policy(
                json!({"allow": ["db::*"], "deny": ["approval::*"], "expose": "native"}),
                &narrow
            ),
            json!({
                "allow": [],
                "deny": ["approval::*", router[0], router[1], "shell::rm"],
                "expose": "native",
            })
        );
        // A deny-only policy stays allow-empty; a caller allowing nothing empties the allow.
        assert_eq!(
            clamp_policy(json!({"deny": ["x"]}), &narrow)["allow"],
            json!([])
        );
        assert_eq!(
            clamp_policy(json!(["*"]), &caller(&[], &[]))["allow"],
            json!([])
        );
    }

    #[test]
    fn a_console_caller_adds_its_denies_to_an_allow_everything_node() {
        let console = caller(&["*"], &["approval::*", "configuration::register"]);
        let got = clamp_policy(json!(["*"]), &console);
        assert_eq!(got["allow"], json!(["*"]));
        let deny = got["deny"].as_array().unwrap();
        assert!(deny.contains(&json!("approval::*")), "{got}");
        assert!(deny.contains(&json!("configuration::register")), "{got}");
    }

    #[test]
    fn a_sub_run_node_keeps_workflow_start_only_when_the_caller_may() {
        let node = json!(["workflow::start", "workflow::on-run-completed"]);
        assert_eq!(
            clamp_policy(node.clone(), &caller(&["*"], &[]))["allow"],
            node
        );
        assert_eq!(
            clamp_policy(node, &caller(&["shell::*"], &[]))["allow"],
            json!([])
        );
    }

    #[test]
    fn clamp_to_caller_narrows_the_default_and_each_node() {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.functions = Some(json!(["*"]));
        clamp_to_caller(&mut def, &caller(&["web::fetch"], &["approval::*"]));
        // No default_functions: the implicit default is narrowed and stored.
        let default = def.default_functions.as_ref().unwrap();
        assert_eq!(default["allow"], json!(["web::fetch"]));
        assert!(
            default["deny"]
                .as_array()
                .unwrap()
                .contains(&json!("workflow::*")),
            "{default}"
        );
        let plan = def.nodes["plan"].agent.functions.as_ref().unwrap();
        assert_eq!(plan["allow"], json!(["web::fetch"]));
        assert!(
            plan["deny"]
                .as_array()
                .unwrap()
                .contains(&json!("approval::*"))
        );
        assert!(def.nodes["summarize"].agent.functions.is_none());
    }

    #[test]
    fn a_caller_deny_on_submit_is_caught_after_the_clamp() {
        // `plan` and `read` are JSON nodes; the def itself passes validate_def.
        let mut def = well_formed_def();
        assert_eq!(submit_blocked(&def), None);
        clamp_to_caller(&mut def, &caller(&["*"], &["workflow-result::*"]));
        let why = submit_blocked(&def).expect("the caller's deny blocks submit");
        assert!(why.contains("deny entry \"workflow-result::*\""), "{why}");

        // Any glob the harness would match counts, not only exact and trailing `*`.
        for glob in [
            "workflow-result::submi?",
            "workflow-*::submit",
            "{a,workflow-result}::*",
        ] {
            let mut def = well_formed_def();
            clamp_to_caller(&mut def, &caller(&["*"], &[glob]));
            assert!(submit_blocked(&def).is_some(), "{glob}");
        }

        let mut def = well_formed_def();
        clamp_to_caller(&mut def, &caller(&["*"], &["approval::*"]));
        assert_eq!(submit_blocked(&def), None);
    }

    #[test]
    fn caller_policy_is_the_turn_records_options_functions() {
        let turn = json!({"options": {"functions": {"allow": ["*"], "deny": ["approval::*"], "expose": "agent_call"}}});
        assert_eq!(
            caller_policy_from_turn(&turn),
            Some(caller(&["*"], &["approval::*"]))
        );
        assert_eq!(
            caller_policy_from_turn(&json!({"options": {"functions": {"allow": ["x"]}}})),
            Some(caller(&["x"], &[]))
        );
        for missing in [
            Value::Null,
            json!({}),
            json!({"options": {}}),
            json!({"options": {"functions": null}}),
        ] {
            assert_eq!(caller_policy_from_turn(&missing), None, "{missing}");
        }
    }

    /// `well_formed_def` with `plan` rooted at `folder`.
    fn folder_def(folder: &str) -> WorkflowDef {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.filesystem_root = Some(folder.to_string());
        def
    }

    fn folder_err(folder: &str, caller_fs_root: Option<&str>) -> String {
        validate_folders(&folder_def(folder), caller_fs_root)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn filesystem_root_is_a_node_key() {
        let req = serde_json::from_value::<StartRequest>(json!({
            "nodes": { "a": { "task": "t", "model": "m", "filesystem_root": "/repo/wt" } }
        }))
        .expect("filesystem_root parses");
        assert_eq!(
            req.definition.nodes["a"].agent.filesystem_root.as_deref(),
            Some("/repo/wt")
        );
    }

    #[test]
    fn node_filesystem_root_must_be_absolute_without_dotdot() {
        let caller = tempfile::tempdir().unwrap();
        let caller = caller.path().to_str().unwrap();
        for bad in ["wt", "", "/repo/../etc", "/repo/wt/.."] {
            let err = folder_err(bad, Some(caller));
            assert!(
                err.contains(&format!(
                    "node 'plan': filesystem_root must be an absolute path without '..', \
                     got {bad:?}"
                )),
                "{bad}: {err}"
            );
        }
    }

    #[tokio::test]
    async fn node_filesystem_root_needs_caller_fs_root() {
        let req = flat(|v| v["nodes"]["plan"]["filesystem_root"] = json!("/repo/wt"))
            .expect("StartRequest with a node folder");
        let err = handle(&offline_deps(), req).await.unwrap_err().to_string();
        assert!(
            err.contains(
                "node 'plan': filesystem_root needs the caller's folder to confine it, \
                 and this run has none"
            ),
            "{err}"
        );
    }

    #[test]
    fn node_filesystem_root_must_lie_inside_caller_fs_root() {
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("repo");
        std::fs::create_dir_all(repo.join("wt")).unwrap();
        std::fs::create_dir(base.path().join("repo2")).unwrap();
        let caller = repo.to_str().unwrap();
        let at = |rel: &str| base.path().join(rel).to_str().unwrap().to_string();

        // Inside (existing or created later by the run) and equal.
        for good in [at("repo/wt"), at("repo/.worktrees/kan-12"), at("repo")] {
            assert!(
                validate_folders(&folder_def(&good), Some(caller)).is_ok(),
                "{good}"
            );
        }
        // A sibling sharing the prefix, and a folder elsewhere.
        for bad in [at("repo2"), at("repo2/wt"), "/etc".to_string()] {
            let err = folder_err(&bad, Some(caller));
            assert!(
                err.contains(&format!(
                    "node 'plan': filesystem_root {bad:?} is outside the caller's folder \
                     {caller:?}; a node folder must lie inside it"
                )),
                "{bad}: {err}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn node_filesystem_root_through_a_symlink_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let repo = base.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        std::os::unix::fs::symlink(outside.path(), repo.join("evil")).unwrap();
        std::os::unix::fs::symlink(base.path().join("gone"), repo.join("dangling")).unwrap();
        let caller = repo.to_str().unwrap();

        for rel in ["evil", "evil/wt", "dangling", "dangling/wt"] {
            let folder = repo.join(rel).to_str().unwrap().to_string();
            let err = folder_err(&folder, Some(caller));
            assert!(
                err.contains("is outside the caller's folder"),
                "{rel}: {err}"
            );
        }
    }

    #[test]
    fn node_filesystem_root_needs_the_caller_folder_on_this_host() {
        let base = tempfile::tempdir().unwrap();
        let caller = base.path().join("missing");
        let caller = caller.to_str().unwrap();
        let err = folder_err(&format!("{caller}/wt"), Some(caller));
        assert!(
            err.contains(&format!(
                "node 'plan': filesystem_root cannot be checked: the caller's folder \
                 {caller:?} does not exist on the workflow worker's host"
            )),
            "{err}"
        );
    }

    #[test]
    fn start_request_notify_is_optional() {
        let req = flat(|_| {}).expect("StartRequest without notify");
        assert!(req.notify.is_none());
    }

    #[test]
    fn engine_metadata_keys_are_not_refused() {
        let plain = flat(|_| {}).expect("plain request");
        let req = flat(|v| v["_caller_worker_id"] = json!("harness")).expect("engine key ignored");
        assert_eq!(req.definition, plain.definition);
    }

    #[test]
    fn stray_await_flag_is_refused() {
        // The blocking `await` mechanism was removed; an unknown top-level key is
        // refused rather than ignored, so a stale caller learns the contract.
        let schema = serde_json::to_value(schemars::schema_for!(StartRequest)).unwrap();
        assert!(
            schema["properties"].get("await").is_none(),
            "`await` must not appear in the request schema: {schema:#}"
        );
        let err = flat(|v| v["await"] = json!(true)).unwrap_err();
        assert!(err.contains("unknown top-level field `await`"), "{err}");
        assert!(err.contains("1 problem:"), "{err}");
    }

    #[test]
    fn collects_all_structural_problems_at_once() {
        // One refusal lists every problem (no whack-a-mole).
        let err = refusal(json!({
            "nodes": {
                "gen": { "fanout": "x.items" },
                "crit": { "task": "t", "reads": "gen", "depends_on": ["gen"] }
            },
            "output": { "from": "node:crit" }
        }));
        assert!(err.contains("node `gen`: missing `task`"), "{err}");
        assert!(
            err.contains("node `gen`: `fanout` names `x`, which is not a node (nodes: crit, gen)"),
            "{err}"
        );
        assert!(err.contains("`depends_on` is not a node field"), "{err}");
        assert!(err.contains("not {\"from\":…}"), "{err}");
        assert!(err.starts_with("workflow::start: 4 problems:"), "{err}");
        assert!(
            err.contains("Node keys: task (required unless call)"),
            "{err}"
        );
    }

    #[test]
    fn flags_misplaced_fields_with_hints() {
        // A node field at the top level, a top-level field on a node, and a node
        // written inside another node.
        let err = refusal(json!({
            "reads": "a",
            "nodes": { "n": {
                "task": "t",
                "max_concurrency": 2,
                "m": { "task": "inner" }
            } }
        }));
        assert!(
            err.contains("`reads` is a node field: put it inside a node under `nodes`"),
            "{err}"
        );
        assert!(
            err.contains("node `n`: `max_concurrency` is a top-level field: put it beside `nodes`"),
            "{err}"
        );
        assert!(
            err.contains("node `n`: `m` looks like a node written inside `n`; close `n` first"),
            "{err}"
        );
    }

    #[test]
    fn rejects_timeout_999_and_retries_11() {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().timeout_ms = Some(999);
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains("node 'plan': timeout_ms must be at least 1000 (milliseconds)"),
            "{err}"
        );

        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().timeout_ms = Some(1000);
        def.nodes.get_mut("plan").unwrap().retries = Some(11);
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains("node 'plan': retries must be at most 10"),
            "{err}"
        );

        def.nodes.get_mut("plan").unwrap().retries = Some(10);
        assert!(validate_def(&def).is_ok());
    }

    #[test]
    fn rejects_zero_concurrency() {
        let mut def = well_formed_def();
        def.max_concurrency = Some(0);
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("max_concurrency must be at least 1"), "{err}");
        def.max_concurrency = Some(1);
        assert!(validate_def(&def).is_ok());
    }

    #[test]
    fn accepts_node_options_keys() {
        let req = serde_json::from_value::<StartRequest>(json!({
            "nodes": { "n": { "task": "t", "model": "m", "timeout_ms": 120000, "retries": 0,
                              "read_only": true } },
            "max_concurrency": 2
        }))
        .expect("node options parse");
        assert_eq!(req.definition.max_concurrency, Some(2));
        assert_eq!(req.definition.nodes["n"].timeout_ms, Some(120_000));
        assert_eq!(req.definition.nodes["n"].retries, Some(0));
        assert!(req.definition.nodes["n"].read_only);
        assert!(validate_def(&req.definition).is_ok());
    }

    #[test]
    fn label_and_phase_parse_and_are_length_checked() {
        let req = serde_json::from_value::<StartRequest>(json!({
            "nodes": { "n": { "task": "t", "label": "KAN-12 · fix", "phase": "code" } }
        }))
        .expect("label and phase parse");
        assert_eq!(
            req.definition.nodes["n"].label.as_deref(),
            Some("KAN-12 · fix")
        );
        assert!(validate_def(&req.definition).is_ok());

        let mut def = req.definition.clone();
        def.nodes.get_mut("n").unwrap().phase = Some(" ".into());
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(
            err.contains("node 'n': phase must be non-empty and at most 80 characters"),
            "{err}"
        );
        let mut def = req.definition;
        def.nodes.get_mut("n").unwrap().label = Some("é".repeat(81));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("node 'n': label must be"), "{err}");
        def.nodes.get_mut("n").unwrap().label = Some("é".repeat(80));
        assert!(validate_def(&def).is_ok());
    }

    /// Three independent text nodes with `output` as given.
    fn text_nodes_request(output: Value) -> StartRequest {
        serde_json::from_value::<StartRequest>(json!({
            "nodes": { "a": { "task": "t" }, "b": { "task": "t" }, "c": { "task": "t" } },
            "output": output
        }))
        .expect("parse")
    }

    #[test]
    fn output_sent_as_the_json_text_of_a_list_is_read_as_the_list() {
        let req = text_nodes_request(json!("[\"a\", \"b\"]"));
        assert_eq!(req.definition.output.from.node_ids(), vec!["a", "b"]);
        // A node with that exact id keeps the text as its id.
        let id = "[\"a\"]";
        let req = serde_json::from_value::<StartRequest>(json!({
            "nodes": { id: { "task": "x" }, "a": { "task": "y" } },
            "output": id,
        }))
        .unwrap();
        assert_eq!(req.definition.output.from.node_ids(), vec![id]);
        // Text that is not a list of strings stays one id, and is refused as before.
        let err = serde_json::from_value::<StartRequest>(json!({
            "nodes": { "a": { "task": "x" } },
            "output": "[1]",
        }))
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("`output` names `[1]`, which is not a node"),
            "{err}"
        );
    }

    #[test]
    fn output_array_of_text_nodes_validates() {
        let req = text_nodes_request(json!(["a", "b", "c"]));
        assert_eq!(req.definition.output.from.node_ids(), vec!["a", "b", "c"]);
        assert_eq!(
            req.definition.output.from,
            OutputFrom::Many(vec!["node:a".into(), "node:b".into(), "node:c".into()])
        );
        assert!(validate_def(&req.definition).is_ok());
    }

    #[test]
    fn stored_output_rejects_run_input_dotted_path_and_unknown_node() {
        for (bad, id) in [
            ("run_input", "run_input"),
            ("node:a.result", "a.result"),
            ("node:ghost", "ghost"),
        ] {
            let mut def = text_nodes_request(json!("a")).definition;
            def.output.from = OutputFrom::Many(vec!["node:b".into(), bad.into()]);
            let err = validate_def(&def).unwrap_err().to_string();
            assert!(
                err.contains(&format!("output references unknown node '{id}'")),
                "{err}"
            );
        }
    }

    #[test]
    fn stored_output_rejects_duplicates_and_empty() {
        let mut def = text_nodes_request(json!("a")).definition;
        def.output.from = OutputFrom::Many(vec![]);
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("output must name at least one node"), "{err}");
        let err = validate_def(&text_nodes_request(json!(["a", "a"])).definition)
            .unwrap_err()
            .to_string();
        assert!(err.contains("output lists node 'a' twice"), "{err}");
    }

    #[test]
    fn rejects_unknown_on_error_value() {
        let parse = |on_error: &str| {
            serde_json::from_value::<StartRequest>(json!({
                "nodes": { "n": { "task": "t", "on_error": on_error } }
            }))
        };
        let req = parse("continue").expect("continue parses");
        assert_eq!(
            req.definition.nodes["n"].on_error,
            crate::types::OnError::Continue
        );
        let err = parse("skip").expect_err("skip is rejected").to_string();
        assert!(err.contains("unknown variant `skip`"), "{err}");
    }

    #[test]
    fn accepts_functions_allow_list_array() {
        // The natural shorthand an agent writes; normalized to {allow:[...]} at dispatch.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.functions = Some(json!(["web::fetch"]));
        assert!(
            validate_def(&def).is_ok(),
            "allow-list array should be accepted"
        );
    }

    #[test]
    fn rejects_functions_with_non_string_element() {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.functions = Some(json!(["web::fetch", 7]));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("plan"), "error should name the node: {err}");
        assert!(
            err.contains("non-string"),
            "error should explain the cause: {err}"
        );
    }

    #[test]
    fn rejects_functions_of_wrong_type() {
        // A number is neither an allow-list, a string, nor a FunctionPolicy object.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.functions = Some(json!(42));
        assert!(
            validate_def(&def).is_err(),
            "a number is not a valid functions shape"
        );
    }

    #[test]
    fn rejects_json_output_with_empty_schema() {
        // The live foot-gun: {type:json, schema:{}} fails at the provider with
        // "input_schema.type: Field required". Catch it at start.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output =
            Some(json!({"type": "json", "schema": {}}));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("plan"), "names the node: {err}");
        assert!(err.contains("type"), "explains the missing type: {err}");
    }

    #[test]
    fn rejects_json_output_with_typeless_schema() {
        let mut def = well_formed_def();
        // properties but no top-level "type" → still invalid as a tool input_schema.
        def.nodes.get_mut("plan").unwrap().agent.output =
            Some(json!({"type": "json", "schema": {"properties": {"x": {"type": "string"}}}}));
        assert!(
            validate_def(&def).is_err(),
            "a schema without a top-level type must be rejected"
        );
    }

    #[test]
    fn accepts_json_output_with_typed_schema() {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output = Some(
            json!({"type": "json", "schema": {"type": "object", "properties": {"x": {"type": "string"}}}}),
        );
        assert!(validate_def(&def).is_ok(), "a typed object schema is valid");
    }

    #[test]
    fn json_output_schema_must_compile_and_null_is_none() {
        let mut def = well_formed_def();
        let plan = |def: &mut WorkflowDef, schema: Value| {
            def.nodes.get_mut("plan").unwrap().agent.output =
                Some(json!({"type": "json", "schema": schema}));
        };
        plan(&mut def, json!("not a schema"));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("not a valid JSON Schema"), "{err}");
        plan(&mut def, Value::Null);
        assert!(validate_def(&def).is_ok(), "schema: null means no schema");
    }

    #[test]
    fn rejects_fanout_over_non_array_leaf() {
        // The live foot-gun (run r_fe25cffc): a node fans out over a field its
        // upstream declares as a string. A fanout needs an array; reject at start
        // instead of after every upstream node has already run.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({
            "type": "json",
            "schema": {"type": "object", "properties": {"docs": {"type": "string"}}}
        }));
        let err = validate_def(&def).unwrap_err().to_string();
        assert!(err.contains("read"), "names the fanout node: {err}");
        assert!(err.contains("string"), "names the proven leaf type: {err}");
        assert!(
            err.contains("array"),
            "explains a fanout needs an array: {err}"
        );
    }

    #[test]
    fn accepts_fanout_over_array_leaf() {
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({
            "type": "json",
            "schema": {"type": "object", "properties": {"docs": {"type": "array"}}}
        }));
        assert!(
            validate_def(&def).is_ok(),
            "fanout over an array-typed field is valid"
        );
    }

    #[test]
    fn rejects_fanout_over_non_array_leaf_in_closed_schema() {
        // `additionalProperties: false` (OpenAI strict mode) closes the object; it
        // does not hide the type of a declared property.
        let mut def = well_formed_def();
        for (docs, ty) in [
            (json!({"type": "string"}), "string"),
            (
                json!({"type": "object", "additionalProperties": false}),
                "object",
            ),
        ] {
            def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({
                "type": "json",
                "schema": {"type": "object", "additionalProperties": false,
                           "properties": {"docs": docs}, "required": ["docs"]}
            }));
            let err = validate_def(&def).unwrap_err().to_string();
            assert!(err.contains(&format!("resolves to a {ty}")), "{err}");
        }
        // An undeclared key that `additionalProperties` may admit defers to the runtime.
        def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({
            "type": "json",
            "schema": {"type": "object", "properties": {},
                       "additionalProperties": {"type": "array"}}
        }));
        assert!(validate_def(&def).is_ok());
    }

    #[test]
    fn fanout_over_unprovable_leaf_defers_to_runtime() {
        // A union that includes "array" (or any dynamic schema) can't be proven
        // non-array statically, so start must NOT reject it — the runtime guard
        // decides once the real value exists. The default well_formed_def (plan's
        // schema is a typeless `{"type":"object"}` with no `properties`) already
        // exercises the missing-segment bail; this covers the dynamic-leaf bail.
        let mut def = well_formed_def();
        def.nodes.get_mut("plan").unwrap().agent.output = Some(json!({
            "type": "json",
            "schema": {"type": "object", "properties": {
                "docs": {"anyOf": [{"type": "array"}, {"type": "null"}]}
            }}
        }));
        assert!(
            validate_def(&def).is_ok(),
            "an unprovable (dynamic) leaf must defer to the runtime guard"
        );
    }

    #[test]
    fn rejects_cyclic_def() {
        // b -> c, c -> b
        let d: WorkflowDef = serde_json::from_value(serde_json::json!({
            "version":1, "output":{"from":"node:b"}, "nodes":{
              "b":{"depends_on":["c"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:c","template":"t"}},
              "c":{"depends_on":["b"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:b","template":"t"}}
            }})).unwrap();
        assert!(validate_def(&d).is_err());
    }

    // Prevents: a key whose run was deleted handing back a dead run_id forever.
    #[test]
    fn idem_hit_only_when_run_exists() {
        let run: WorkflowRunRecord = serde_json::from_value(json!({
            "run_id": "r_1", "step": 0, "status": "running", "def_ref": "r_1",
            "input": {}, "created_at": 0, "updated_at": 0
        }))
        .unwrap();
        assert!(matches!(idem_hit_decision(Ok(Some(run))), IdemHit::Hit));
        assert!(matches!(idem_hit_decision(Ok(None)), IdemHit::Dangling));
        assert!(matches!(
            idem_hit_decision(Err(WorkflowError::State("state::get timed out".into()))),
            IdemHit::Err(_)
        ));
    }

    #[test]
    fn idem_parse_error_is_dangling() {
        let parse = serde_json::from_value::<WorkflowRunRecord>(json!({"run_id": 1})).unwrap_err();
        assert!(matches!(
            idem_hit_decision(Err(WorkflowError::Serde(parse))),
            IdemHit::Dangling
        ));
    }

    // -----------------------------------------------------------------------
    // Rule 6: loops
    // -----------------------------------------------------------------------

    /// The README's loop example: `work` → `verify` (loop over `work`) → `report`.
    fn loop_json() -> Value {
        json!({
            "nodes": {
                "work": {
                    "agent": {"profile": "deepwork-impl"},
                    "input": {"from": "run_input", "template": "Implement KAN-12; fix every finding in loop_previous."},
                    "on_error": "continue"
                },
                "verify": {
                    "agent": {"profile": "deepwork-adversary", "output": {"type": "json", "schema": {
                        "type": "object",
                        "properties": {
                            "verdict": {"type": "string", "enum": ["pass", "reject"]},
                            "findings": {"type": "array", "items": {"type": "string"}}
                        },
                        "required": ["verdict", "findings"]}}},
                    "input": {"from": "node:work", "template": "Review the work."},
                    "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "reject"},
                             "max_repeats": 2},
                    "on_error": "continue"
                },
                "report": {"agent": {"model": "m"}, "input": {"from": "node:verify"}}
            },
            "output": {"from": "node:report"}
        })
    }

    /// Parse a stored definition, fold reads, validate.
    fn check_loop(definition: Value) -> Result<(), String> {
        let mut def: WorkflowDef = serde_json::from_value(definition).map_err(|e| e.to_string())?;
        add_read_dependencies(&mut def);
        validate_def(&def).map_err(|e| e.to_string())
    }

    fn loop_err(edit: impl FnOnce(&mut Value)) -> String {
        let mut v = loop_json();
        edit(&mut v);
        check_loop(v).expect_err("definition should be rejected")
    }

    #[test]
    fn valid_loop_definition_passes() {
        assert_eq!(check_loop(loop_json()), Ok(()));
        let err = loop_err(|v| v["nodes"]["verify"]["loop"]["until"] = json!(1));
        assert!(err.contains("until"), "{err}");
        // In a request, a loop's inner shape error comes from the typed parse, with the hint.
        let err = refusal(json!({"nodes": {"v": {"task": "t", "loop": {
            "while": {"field": "verdict", "equals": "x"}, "max_repeats": 1, "until": 1}}}}));
        assert!(err.contains("until") && err.contains("Shape: "), "{err}");
        // A request with a number operator, a stall stop and more than 9 repeats.
        let req: StartRequest = serde_json::from_value(json!({"nodes": {
            "w": {"task": "t"},
            "v": {"task": "t", "reads": "w", "schema": {"type": "object",
                    "properties": {"errors": {"type": "integer"}}, "required": ["errors"]},
                  "loop": {"body": ["w"], "while": {"field": "errors", "gt": 0},
                           "max_repeats": 20, "stall": {"field": "errors", "passes": 2}}}}}))
        .expect("request parses");
        let spec = req.definition.nodes["v"].loop_spec.as_ref().expect("loop");
        assert_eq!(
            (spec.cond.gt.clone(), spec.max_repeats),
            (Some(serde_json::Number::from(0)), 20)
        );
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
    }

    #[test]
    fn rejects_loop_max_repeats_out_of_range() {
        for n in [0, 101] {
            let err = loop_err(|v| v["nodes"]["verify"]["loop"]["max_repeats"] = json!(n));
            assert!(
                err.contains("node 'verify': loop.max_repeats must be between 1 and 100"),
                "{err}"
            );
        }
        for n in [9, 10, 100] {
            let mut v = loop_json();
            v["nodes"]["verify"]["loop"]["max_repeats"] = json!(n);
            assert_eq!(check_loop(v), Ok(()), "{n}");
        }
    }

    #[test]
    fn rejects_loop_field_with_empty_segment() {
        for field in ["", "a..b", ".verdict", "verdict."] {
            let err = loop_err(|v| v["nodes"]["verify"]["loop"]["while"]["field"] = json!(field));
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.while.field must be a dotted path without empty segments; got \"{field}\""
                )),
                "{err}"
            );
        }
    }

    #[test]
    fn rejects_empty_loop_equals() {
        let err = loop_err(|v| v["nodes"]["verify"]["loop"]["while"]["equals"] = json!(""));
        assert!(
            err.contains("node 'verify': loop.while.equals must not be empty"),
            "{err}"
        );
        for (op, operand) in [
            ("not_equals", json!("")),
            ("in", json!([])),
            ("in", json!(["pass", ""])),
        ] {
            let err = loop_err(|v| {
                v["nodes"]["verify"]["loop"]["while"] = json!({"field": "verdict", op: operand});
            });
            assert!(
                err.contains(&format!("node 'verify': loop.while.{op} must not be empty")),
                "{err}"
            );
        }
    }

    #[test]
    fn loop_while_takes_exactly_one_operator() {
        for (cond, got) in [
            (json!({"field": "verdict"}), "none"),
            (
                json!({"field": "verdict", "equals": "reject", "not_equals": "pass"}),
                "equals, not_equals",
            ),
        ] {
            let err = loop_err(|v| v["nodes"]["verify"]["loop"]["while"] = cond);
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.while takes exactly one operator of equals, not_equals, \
                     in, lt, lte, gt, gte and is; got {got}"
                )),
                "{err}"
            );
        }
    }

    /// `loop_json` with `verify` answering `{"verdict", "errors": integer, "done": boolean}`.
    fn typed_loop(edit: impl FnOnce(&mut Value)) -> Result<(), String> {
        let mut v = loop_json();
        let schema = &mut v["nodes"]["verify"]["agent"]["output"]["schema"];
        schema["properties"]["errors"] = json!({"type": "integer"});
        schema["properties"]["done"] = json!({"type": "boolean"});
        schema["required"] = json!(["verdict", "findings", "errors", "done"]);
        edit(&mut v);
        check_loop(v)
    }

    #[test]
    fn loop_operators_are_checked_against_the_declared_type() {
        let ok = [
            json!({"field": "verdict", "not_equals": "pass"}),
            json!({"field": "verdict", "in": ["reject"]}),
            json!({"field": "errors", "lt": 1}),
            json!({"field": "errors", "lte": 0}),
            json!({"field": "errors", "gt": 0}),
            json!({"field": "errors", "gte": 1.5}),
            json!({"field": "done", "is": false}),
        ];
        for cond in ok {
            assert_eq!(
                typed_loop(|v| v["nodes"]["verify"]["loop"]["while"] = cond.clone()),
                Ok(()),
                "{cond}"
            );
        }
        let bad = [
            (
                json!({"field": "errors", "equals": "0"}),
                "errors",
                "integer",
                "`equals` compares strings",
            ),
            (
                json!({"field": "verdict", "gt": 0}),
                "verdict",
                "string",
                "`gt` compares numbers",
            ),
            (
                json!({"field": "errors", "is": true}),
                "errors",
                "integer",
                "`is` compares booleans",
            ),
            (
                json!({"field": "done", "lt": 1}),
                "done",
                "boolean",
                "`lt` compares numbers",
            ),
        ];
        for (cond, field, ty, tail) in bad {
            let err = typed_loop(|v| v["nodes"]["verify"]["loop"]["while"] = cond.clone())
                .expect_err("a type the operator does not compare is refused");
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.while.field = \"{field}\" is declared as {ty}; {tail}"
                )),
                "{err}"
            );
        }
        // A number field may be declared `number` or `integer`.
        assert_eq!(
            typed_loop(|v| {
                v["nodes"]["verify"]["agent"]["output"]["schema"]["properties"]["errors"] =
                    json!({"type": ["number", "null"]});
                v["nodes"]["verify"]["loop"]["while"] = json!({"field": "errors", "gt": 0});
            }),
            Ok(())
        );
    }

    #[test]
    fn closed_schema_still_checks_loop_fields() {
        // OpenAI strict mode puts `additionalProperties: false` on every object.
        let strict = |v: &mut Value| {
            let schema = &mut v["nodes"]["verify"]["agent"]["output"]["schema"];
            schema["additionalProperties"] = json!(false);
            schema["properties"]["meta"] = json!({"type": "object",
                "additionalProperties": false,
                "properties": {"n": {"type": "string"}}, "required": ["n"]});
            schema["required"] = json!(["verdict", "findings", "errors", "done", "meta"]);
        };
        let gt = |field: &str| json!({"field": field, "gt": 0});
        let cases = [
            (
                gt("meta.n"),
                "loop.while.field = \"meta.n\" is declared as string; `gt` compares numbers",
            ),
            (
                gt("meta"),
                "loop.while.field = \"meta\" is declared as object; `gt` compares numbers",
            ),
            (
                gt("meta.gone"),
                "loop.while.field = \"meta.gone\" is not declared in the node's schema \
                 (missing segment 'gone')",
            ),
        ];
        for (cond, msg) in cases {
            let err = typed_loop(|v| {
                strict(v);
                v["nodes"]["verify"]["loop"]["while"] = cond.clone();
            })
            .expect_err("a closed schema is still checked");
            assert!(err.contains(&format!("node 'verify': {msg}")), "{err}");
        }
        let err = typed_loop(|v| {
            strict(v);
            v["nodes"]["verify"]["loop"]["max_repeats"] = json!(5);
            v["nodes"]["verify"]["loop"]["stall"] = json!({"field": "verdict", "passes": 1});
        })
        .expect_err("a closed schema is still checked");
        assert!(
            err.contains(
                "loop.stall.field = \"verdict\" is declared as string; `stall` compares numbers"
            ),
            "{err}"
        );
        assert_eq!(
            typed_loop(|v| {
                strict(v);
                v["nodes"]["verify"]["loop"]["while"] = gt("errors");
            }),
            Ok(())
        );
    }

    #[test]
    fn rejects_loop_string_operand_outside_declared_enum() {
        for (op, operand, bad) in [
            ("not_equals", json!("fail"), "fail"),
            ("in", json!(["reject", "redo"]), "redo"),
        ] {
            let err = loop_err(|v| {
                v["nodes"]["verify"]["loop"]["while"] = json!({"field": "verdict", op: operand});
            });
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.while.{op} = \"{bad}\" is not one of the values the \
                     schema declares for 'verdict' (pass, reject)"
                )),
                "{err}"
            );
        }
    }

    #[test]
    fn loop_stall_needs_a_required_number_field_and_fewer_passes_than_repeats() {
        let with_stall = |stall: Value| {
            typed_loop(|v| {
                v["nodes"]["verify"]["loop"]["max_repeats"] = json!(5);
                v["nodes"]["verify"]["loop"]["stall"] = stall;
            })
        };
        assert_eq!(with_stall(json!({"field": "errors", "passes": 2})), Ok(()));
        for passes in [0, 5] {
            let err = with_stall(json!({"field": "errors", "passes": passes}))
                .expect_err("passes out of range");
            assert!(
                err.contains(
                    "node 'verify': loop.stall.passes must be at least 1 and below \
                     loop.max_repeats (5)"
                ),
                "{err}"
            );
        }
        let cases = [
            (
                "verdict",
                "loop.stall.field = \"verdict\" is declared as string; `stall` compares numbers",
            ),
            (
                "gone",
                "loop.stall.field = \"gone\" is not declared in the node's schema (missing segment 'gone')",
            ),
            (
                "a..b",
                "loop.stall.field must be a dotted path without empty segments; got \"a..b\"",
            ),
        ];
        for (field, msg) in cases {
            let err = with_stall(json!({"field": field, "passes": 1})).expect_err(field);
            assert!(err.contains(&format!("node 'verify': {msg}")), "{err}");
        }
        let err = typed_loop(|v| {
            v["nodes"]["verify"]["loop"]["max_repeats"] = json!(5);
            v["nodes"]["verify"]["loop"]["stall"] = json!({"field": "errors", "passes": 1});
            v["nodes"]["verify"]["agent"]["output"]["schema"]["required"] =
                json!(["verdict", "findings"]);
        })
        .expect_err("an unrequired stall field is refused");
        assert!(
            err.contains(
                "node 'verify': loop.stall.field = \"errors\" must be listed in the schema's \
                 `required`; a result without it counts as a stalled pass"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_loop_on_text_node() {
        let err = loop_err(|v| {
            v["nodes"]["verify"]["agent"]
                .as_object_mut()
                .unwrap()
                .remove("output");
        });
        assert!(
            err.contains(
                "node 'verify': loop.while reads this node's result, so the node needs a `schema`"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_loop_field_missing_from_declared_schema() {
        let err =
            loop_err(|v| v["nodes"]["verify"]["loop"]["while"]["field"] = json!("review.verdict"));
        assert!(
            err.contains(
                "node 'verify': loop.while.field = \"review.verdict\" is not declared in the \
                 node's schema (missing segment 'review')"
            ),
            "{err}"
        );
        // A dynamic schema cannot be checked for declared fields, but `required` still is.
        let mut v = loop_json();
        v["nodes"]["verify"]["loop"]["while"]["field"] = json!("review.verdict");
        v["nodes"]["verify"]["agent"]["output"]["schema"]["additionalProperties"] = json!(true);
        let err = check_loop(v.clone()).expect_err("an unrequired field is refused");
        assert!(
            err.contains(
                "node 'verify': loop.while.field = \"review.verdict\" must be listed in the \
                 schema's `required` (segment 'review')"
            ),
            "{err}"
        );
        v["nodes"]["verify"]["agent"]["output"]["schema"]["required"] =
            json!(["verdict", "findings", "review"]);
        assert_eq!(check_loop(v), Ok(()));
    }

    #[test]
    fn rejects_loop_field_missing_from_required() {
        let check = |schema: Value| {
            let mut v = loop_json();
            v["nodes"]["verify"]["loop"]["while"]["equals"] = json!("fail");
            v["nodes"]["verify"]["agent"]["output"]["schema"] = schema;
            check_loop(v)
        };
        let enum_schema = json!({"type": "object",
            "properties": {"verdict": {"type": "string", "enum": ["pass", "fail"]}},
            "required": ["verdict"]});
        assert_eq!(check(enum_schema), Ok(()));
        assert_eq!(
            check(json!({"type": "object", "required": ["verdict"]})),
            Ok(())
        );
        let err = check(json!({"type": "object", "properties": {"verdict": {"type": "string"}}}))
            .expect_err("an unrequired field is refused");
        assert!(
            err.contains(
                "node 'verify': loop.while.field = \"verdict\" must be listed in the schema's \
                 `required`; a result without it ends the loop after one pass"
            ),
            "{err}"
        );
        // additionalProperties does not skip the lookup; a composition keyword does.
        let err = check(json!({"type": "object", "additionalProperties": true}))
            .expect_err("additionalProperties still needs `required`");
        assert!(
            err.contains("must be listed in the schema's `required`"),
            "{err}"
        );
        for k in ["anyOf", "oneOf", "allOf"] {
            let schema = json!({"type": "object", k: [{"required": ["verdict"]}]});
            assert_eq!(check(schema), Ok(()), "{k}");
        }
        let schema = json!({"type": "object", "$ref": "#/$defs/v",
            "$defs": {"v": {"required": ["verdict"]}}});
        assert_eq!(check(schema), Ok(()));
        // A nested field needs each segment listed by its enclosing object.
        let mut v = loop_json();
        v["nodes"]["verify"]["loop"]["while"]["field"] = json!("review.verdict");
        v["nodes"]["verify"]["agent"]["output"]["schema"] = json!({"type": "object",
            "properties": {"review": {"type": "object",
                "properties": {"verdict": {"type": "string"}}}},
            "required": ["review"]});
        let err = check_loop(v.clone()).expect_err("inner segment is not required");
        assert!(err.contains("(segment 'verdict')"), "{err}");
        v["nodes"]["verify"]["agent"]["output"]["schema"]["properties"]["review"]["required"] =
            json!(["verdict"]);
        assert_eq!(check_loop(v), Ok(()));
    }

    #[test]
    fn rejects_loop_equals_outside_declared_enum() {
        let err = loop_err(|v| v["nodes"]["verify"]["loop"]["while"]["equals"] = json!("fail"));
        assert!(
            err.contains(
                "node 'verify': loop.while.equals = \"fail\" is not one of the values the \
                 schema declares for 'verdict' (pass, reject)"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_loop_body_unknown_self_or_duplicate() {
        let err = loop_err(|v| v["nodes"]["verify"]["loop"]["body"] = json!(["work", "ghost"]));
        assert!(
            err.contains("node 'verify': loop.body references unknown node 'ghost'"),
            "{err}"
        );
        for (body, bad) in [
            (json!(["verify"]), "verify"),
            (json!(["work", "work"]), "work"),
        ] {
            let err = loop_err(|v| v["nodes"]["verify"]["loop"]["body"] = body);
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.body must list other nodes once each; got '{bad}'"
                )),
                "{err}"
            );
        }
    }

    #[test]
    fn rejects_node_in_two_loops() {
        let err = loop_err(|v| {
            let second = v["nodes"]["verify"].clone();
            v["nodes"]["verify2"] = second;
        });
        assert!(
            err.contains(
                "node 'work' belongs to the loops of 'verify' and 'verify2'; a node belongs to \
                 at most one loop"
            ),
            "{err}"
        );
    }

    #[test]
    fn a_body_node_may_fan_out_but_not_the_loop_node() {
        let plan = json!({
            "agent": {"model": "m", "output": {"type": "json", "schema": {
                "type": "object", "properties": {"items": {"type": "array"}}}}},
            "input": {"from": "run_input"}
        });
        let mut v = loop_json();
        v["nodes"]["plan"] = plan.clone();
        v["nodes"]["work"]["input"] = json!({"from": "fanout_item"});
        v["nodes"]["work"]["fanout"] = json!({"over": "node:plan.items"});
        assert_eq!(check_loop(v), Ok(()));
        let err = loop_err(|v| {
            v["nodes"]["plan"] = plan;
            v["nodes"]["verify"]["input"] = json!({"from": "fanout_item"});
            v["nodes"]["verify"]["fanout"] = json!({"over": "node:plan.items"});
        });
        assert!(
            err.contains(
                "node 'verify': a loop node must not declare fanout; put the fanout in loop.body"
            ),
            "{err}"
        );
        // A body fanout over its own loop node reads the node that carries its loop.
        let err = loop_err(|v| {
            v["nodes"]["work"]["input"] = json!({"from": "fanout_item"});
            v["nodes"]["work"]["fanout"] = json!({"over": "node:verify.findings"});
        });
        assert!(
            err.contains("node 'work' reads 'verify', the node that carries its loop"),
            "{err}"
        );
    }

    #[test]
    fn rejects_loop_field_with_non_string_type() {
        for (ty, shown) in [
            (json!("boolean"), "boolean"),
            (json!(["integer", "null"]), "integer|null"),
        ] {
            let err = loop_err(|v| {
                v["nodes"]["verify"]["agent"]["output"]["schema"]["properties"]["verdict"] =
                    json!({"type": ty});
            });
            assert!(
                err.contains(&format!(
                    "node 'verify': loop.while.field = \"verdict\" is declared as {shown}; \
                     `equals` compares strings"
                )),
                "{err}"
            );
        }
        // A string union still passes.
        let mut v = loop_json();
        v["nodes"]["verify"]["agent"]["output"]["schema"]["properties"]["verdict"]["type"] =
            json!(["string", "null"]);
        assert_eq!(check_loop(v), Ok(()));
    }

    #[test]
    fn rejects_loop_body_that_does_not_feed_loop_node() {
        let err = loop_err(|v| {
            v["nodes"]["side"] = json!({"agent": {"model": "m"}, "input": {"from": "run_input"}});
            v["nodes"]["verify"]["loop"]["body"] = json!(["work", "side"]);
        });
        assert!(
            err.contains(
                "node 'verify': loop.body node 'side' does not feed 'verify'; 'verify' must read \
                 every body node, directly or through other body nodes"
            ),
            "{err}"
        );
        // Through another body node is enough.
        let mut v = loop_json();
        v["nodes"]["fix"] = json!({"agent": {"model": "m"}, "input": {"from": "node:work"}});
        v["nodes"]["verify"]["input"] = json!({"from": "node:fix"});
        v["nodes"]["verify"]["loop"]["body"] = json!(["work", "fix"]);
        assert_eq!(check_loop(v), Ok(()));
    }

    #[test]
    fn rejects_body_reading_its_loop_node() {
        let err = loop_err(|v| v["nodes"]["work"]["input"] = json!({"from": "node:verify"}));
        assert!(
            err.contains(
                "node 'work' reads 'verify', the node that carries its loop; the previous result \
                 arrives as `loop_previous`"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_outside_read_of_loop_body() {
        let err = loop_err(|v| {
            v["nodes"]["report"]["input"] = json!({"from": ["node:verify", "node:work"]})
        });
        assert!(
            err.contains(
                "node 'report' reads 'work', a loop.body node of 'verify'; outside the loop read \
                 'verify', which returns the last pass"
            ),
            "{err}"
        );
    }

    #[test]
    fn output_may_name_a_loop_body_node() {
        for output in [
            json!({"from": "node:work"}),
            json!({"from": ["node:report", "node:work"]}),
        ] {
            let mut v = loop_json();
            v["output"] = output;
            assert_eq!(check_loop(v), Ok(()));
        }
        let req = parse(json!({"nodes": {
            "work": {"task": "t"},
            "check": {"task": "t", "reads": "work",
                      "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                                 "required": ["verdict"]},
                      "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "fail"},
                               "max_repeats": 2}}
        }, "output": ["check", "work"]}));
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
        assert_eq!(
            req.definition.output.from,
            OutputFrom::Many(vec!["node:check".into(), "node:work".into()])
        );
    }

    #[test]
    fn a_fanout_outside_the_loop_iterates_the_loop_node() {
        let mut v = loop_json();
        v["nodes"]["report"]["input"] = json!({"from": "fanout_item"});
        v["nodes"]["report"]["fanout"] = json!({"over": "node:verify.findings"});
        assert_eq!(check_loop(v), Ok(()));
    }

    // -----------------------------------------------------------------------
    // Rule 7: when
    // -----------------------------------------------------------------------

    /// `triage` → `review`, gated on `triage.risk`, as a flat request.
    fn when_request() -> Value {
        json!({"nodes": {
            "triage": {"task": "t", "schema": {"type": "object",
                "properties": {"risk": {"type": "string", "enum": ["low", "high"]},
                               "score": {"type": "integer"}},
                "required": ["risk", "score"]}},
            "review": {"task": "t", "when": {"field": "triage.risk", "equals": "high"}}
        }})
    }

    fn when_err(edit: impl FnOnce(&mut Value)) -> String {
        let mut v = when_request();
        edit(&mut v);
        let req: StartRequest = serde_json::from_value(v).expect("request parses");
        validate_def(&req.definition)
            .expect_err("definition should be rejected")
            .to_string()
    }

    #[test]
    fn a_when_folds_its_producer_into_depends_on_and_output() {
        let req = parse(when_request());
        let review = &req.definition.nodes["review"];
        assert_eq!(review.depends_on, ["triage"]);
        assert_eq!(review.input.from, InputFrom::from("run_input"));
        assert_eq!(
            review.when.as_ref().map(|c| c.field.as_str()),
            Some("triage.risk")
        );
        assert!(!review.skip_if_read_skipped);
        // A gate is a read: only `review` is the default output.
        assert_eq!(
            req.definition.output.from,
            OutputFrom::One("node:review".into())
        );
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
        let mut v = when_request();
        v["nodes"]["review"]["when"] = json!({"field": "triage.score", "gte": 3});
        v["nodes"]["review"]["skip_if_read_skipped"] = json!(true);
        let req = parse(v);
        assert!(req.definition.nodes["review"].skip_if_read_skipped);
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
        // An unknown operator is the condition's own parse error.
        let err = refusal(json!({"nodes": {"a": {"task": "t"},
            "b": {"task": "t", "when": {"field": "a.x", "matches": "y"}}}}));
        assert!(err.contains("matches") && err.contains("Shape: "), "{err}");
    }

    #[test]
    fn rejects_malformed_when() {
        let when = |cond: Value| move |v: &mut Value| v["nodes"]["review"]["when"] = cond;
        let cases: Vec<(Value, String)> = vec![
            (
                json!({"field": "triage.risk"}),
                "when takes exactly one operator of equals, not_equals, in, lt, lte, gt, gte \
                 and is; got none"
                    .into(),
            ),
            (
                json!({"field": "triage.risk", "equals": "high", "is": true}),
                "when takes exactly one operator of equals, not_equals, in, lt, lte, gt, gte \
                 and is; got equals, is"
                    .into(),
            ),
            (
                json!({"field": "triage.risk", "in": []}),
                "when.in must not be empty".into(),
            ),
            (
                json!({"field": "triage", "equals": "high"}),
                "when.field must be \"<node id>.<field>\", a dotted path without empty \
                 segments; got \"triage\""
                    .into(),
            ),
            (
                json!({"field": "triage..risk", "equals": "high"}),
                "when.field must be \"<node id>.<field>\", a dotted path without empty \
                 segments; got \"triage..risk\""
                    .into(),
            ),
            (
                json!({"field": "ghost.risk", "equals": "high"}),
                "when.field names 'ghost', which is not a node".into(),
            ),
            (
                json!({"field": "review.risk", "equals": "high"}),
                "when.field names the node itself; a condition reads another node's result".into(),
            ),
            (
                json!({"field": "triage.gone", "equals": "high"}),
                "when.field = \"triage.gone\" is not declared in node 'triage's schema \
                 (missing segment 'gone')"
                    .into(),
            ),
            (
                json!({"field": "triage.score", "equals": "3"}),
                "when.field = \"triage.score\" is declared as integer; `equals` compares strings"
                    .into(),
            ),
            (
                json!({"field": "triage.risk", "equals": "medium"}),
                "when.equals = \"medium\" is not one of the values the schema declares for \
                 'triage.risk' (low, high)"
                    .into(),
            ),
        ];
        for (cond, msg) in cases {
            let err = when_err(when(cond.clone()));
            assert!(
                err.contains(&format!("node 'review': {msg}")),
                "{cond}: {err}"
            );
        }
        let err = when_err(|v| {
            v["nodes"]["triage"]["schema"]["required"] = json!(["risk"]);
            v["nodes"]["review"]["when"] = json!({"field": "triage.score", "gt": 0});
        });
        assert!(
            err.contains(
                "node 'review': when.field = \"triage.score\" must be listed in the schema's \
                 `required`; a result without it skips the node"
            ),
            "{err}"
        );
        let err = when_err(|v| {
            v["nodes"]["triage"]
                .as_object_mut()
                .unwrap()
                .remove("schema");
        });
        assert!(
            err.contains(
                "node 'review': when reads 'triage's result, so 'triage' needs a `schema`"
            ),
            "{err}"
        );
        let err = when_err(|v| {
            v["nodes"]["list"] = json!({"task": "t", "fanout": ["x"], "schema": {"type": "object",
                "properties": {"ok": {"type": "boolean"}}, "required": ["ok"]}});
            v["nodes"]["review"]["when"] = json!({"field": "list.ok", "is": true});
        });
        assert!(
            err.contains(
                "node 'review': when.field \"list.ok\" picks a field, but 'list' is a fanout \
                 node: its result is an array"
            ),
            "{err}"
        );
    }

    #[test]
    fn rejects_when_on_a_node_of_a_loop() {
        for key in ["work", "verify"] {
            for (k, v) in [
                ("when", json!({"field": "gate.verdict", "equals": "go"})),
                ("skip_if_read_skipped", json!(true)),
            ] {
                let err = loop_err(|d| {
                    d["nodes"]["gate"] = json!({"agent": {"model": "m", "output": {"type": "json",
                        "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                                   "required": ["verdict"]}}},
                        "input": {"from": "run_input"}});
                    d["nodes"][key][k] = v.clone();
                });
                assert!(
                    err.contains(&format!(
                        "node '{key}': a node of the loop 'verify' must not declare when or \
                         skip_if_read_skipped"
                    )),
                    "{key}.{k}: {err}"
                );
            }
        }
        // Outside the loop, a node may gate on the loop node's last pass.
        let mut v = loop_json();
        v["nodes"]["report"]["when"] = json!({"field": "verify.verdict", "equals": "pass"});
        assert_eq!(check_loop(v), Ok(()));
    }

    // -----------------------------------------------------------------------
    // The flat request: lowering, defaults, the shape pass
    // -----------------------------------------------------------------------

    fn parse(request: Value) -> StartRequest {
        serde_json::from_value::<StartRequest>(request.clone())
            .unwrap_or_else(|e| panic!("{request}: {e}"))
    }

    #[test]
    fn lower_matches_the_shared_fixture() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/flat_start_cases.json"))
                .expect("fixture parses");
        for case in fixture["cases"].as_array().expect("cases") {
            let name = &case["name"];
            let req = parse(case["request"].clone());
            assert_eq!(
                serde_json::to_value(&req.definition).unwrap(),
                case["stored"],
                "{name}"
            );
            assert_eq!(
                req.input,
                case["request"].get("input").cloned().unwrap_or(Value::Null),
                "{name}"
            );
            assert_eq!(
                validate_def(&req.definition).map_err(|e| e.to_string()),
                Ok(()),
                "{name}"
            );
        }
    }

    #[test]
    fn fanout_walks_a_field_named_result() {
        let req = parse(json!({"nodes": {
            "plan": {"task": "t",
                     "schema": {"type": "object", "properties": {"result": {"type": "array"}}}},
            "each": {"task": "t", "fanout": "plan.result"}
        }}));
        let over = req.definition.nodes["each"]
            .fanout
            .as_ref()
            .map(|f| f.over.as_str());
        assert_eq!(over, Some("node:plan.result"));
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
    }

    #[test]
    fn reads_path_needs_a_json_node_that_declares_it() {
        let check = |reads: Value, plan: Value| {
            let req = parse(json!({"nodes": {
                "plan": plan,
                "crit": {"task": "t", "fanout": ["a", "b"]},
                "use": {"task": "t", "reads": reads}
            }}));
            validate_def(&req.definition).map_err(|e| e.to_string())
        };
        let json_plan = json!({"task": "t",
            "schema": {"type": "object", "properties": {"summary": {"type": "string"}}}});
        assert_eq!(check(json!("plan.summary"), json_plan.clone()), Ok(()));
        assert_eq!(
            check(json!(["plan", "plan.summary"]), json_plan.clone()),
            Ok(())
        );
        let open = json!({"task": "t",
            "schema": {"type": "object", "additionalProperties": true}});
        assert_eq!(
            check(json!("plan.extra"), open),
            Ok(()),
            "a dynamic schema defers to the run"
        );

        let err = check(json!("plan.sumary"), json_plan).unwrap_err();
        assert!(
            err.contains(
                "node 'use': reads \"plan.sumary\" is not declared in node 'plan's schema \
                 (missing segment 'sumary')"
            ),
            "{err}"
        );
        let err = check(json!("plan.summary"), json!({"task": "t"})).unwrap_err();
        assert!(
            err.contains("but 'plan' has no `schema`, so its result is text"),
            "{err}"
        );
        let err = check(json!(["plan", "crit.score"]), json!({"task": "t"})).unwrap_err();
        assert!(
            err.contains("node 'use': reads \"crit.score\" picks a field, but 'crit' is a fanout"),
            "{err}"
        );
    }

    #[test]
    fn default_output_is_every_unread_node() {
        let one = parse(json!({"nodes": {"a": {"task": "t"}, "b": {"task": "t", "reads": "a"}}}));
        assert_eq!(one.definition.output.from, OutputFrom::One("node:b".into()));

        let several = parse(json!({"nodes": {"a": {"task": "t"}, "b": {"task": "t"}}}));
        assert_eq!(
            several.definition.output.from,
            OutputFrom::Many(vec!["node:a".into(), "node:b".into()])
        );

        let explicit =
            parse(json!({"nodes": {"a": {"task": "t"}, "b": {"task": "t"}}, "output": "a"}));
        assert_eq!(
            explicit.definition.output.from,
            OutputFrom::One("node:a".into())
        );
    }

    #[test]
    fn read_cycle_without_unread_nodes_reaches_the_cycle_or_loop_rule() {
        let cycle = parse(json!({"nodes": {
            "a": {"task": "t", "reads": "b"},
            "b": {"task": "t", "reads": "a"}
        }}));
        let err = validate_def(&cycle.definition).unwrap_err().to_string();
        assert!(err.contains("cycle through node"), "{err}");
        assert!(!err.contains("output"), "{err}");

        let looped = parse(json!({"nodes": {
            "work": {"task": "t", "reads": "check"},
            "check": {"task": "t", "reads": "work",
                      "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                                 "required": ["verdict"]},
                      "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "fail"},
                               "max_repeats": 2}}
        }}));
        assert_eq!(
            looped.definition.output.from,
            OutputFrom::One("node:check".into()),
            "a loop body node is never the default output"
        );
        let err = validate_def(&looped.definition).unwrap_err().to_string();
        assert!(
            err.contains("node 'work' reads 'check', the node that carries its loop"),
            "{err}"
        );
        assert!(!err.contains("output"), "{err}");
    }

    #[test]
    fn fanout_forms_lower_to_the_stored_pair() {
        let req = parse(json!({
            "nodes": {
                "plan": {"task": "t", "schema": {"type": "object",
                         "properties": {"docs": {"type": "array"}}}},
                "spec": {"task": "t"},
                "copy": {"task": "t", "fanout": "plan.docs"},
                "review": {"task": "t", "fanout": "plan.docs", "reads": ["spec", "plan"]},
                "angle": {"task": "t", "fanout": ["security", "cost"], "reads": "spec"},
                "solo": {"task": "t", "fanout": [1, {"k": 2}]}
            },
            "output": ["copy", "review", "angle", "solo"]
        }));
        let n = &req.definition.nodes;
        assert!(n["copy"].input.from.is_literal("fanout_item"));
        assert_eq!(n["copy"].depends_on, vec!["plan".to_string()]);

        assert_eq!(
            n["review"].input.from,
            InputFrom::Many(vec!["node:spec".into(), "node:plan".into()])
        );
        assert_eq!(
            n["review"].depends_on,
            vec!["spec".to_string(), "plan".to_string()]
        );

        let angle = n["angle"].fanout.as_ref().unwrap();
        assert!(angle.over.is_empty());
        assert_eq!(angle.items, Some(vec![json!("security"), json!("cost")]));
        assert_eq!(n["angle"].input.from, InputFrom::One("node:spec".into()));
        assert_eq!(n["angle"].depends_on, vec!["spec".to_string()]);

        assert!(n["solo"].input.from.is_literal("fanout_item"));
        assert!(
            n["solo"].depends_on.is_empty(),
            "a written array adds no dependency"
        );
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
    }

    #[test]
    fn fanout_copy_may_read_a_loop_node_but_not_its_body() {
        let request = |reads: &str| {
            json!({"nodes": {
                "work": {"task": "t"},
                "check": {"task": "t", "reads": "work",
                          "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                                     "required": ["verdict"]},
                          "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "fail"},
                                   "max_repeats": 2}},
                "critics": {"task": "t", "fanout": ["a", "b"], "reads": reads}
            }, "output": "critics"})
        };
        assert_eq!(
            validate_def(&parse(request("check")).definition).map_err(|e| e.to_string()),
            Ok(())
        );
        let err = validate_def(&parse(request("work")).definition)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("node 'critics' reads 'work', a loop.body node of 'check'"),
            "{err}"
        );
    }

    #[test]
    fn accepts_a_fanout_that_follows_a_fanout() {
        let request = |read: &Value, verify: &Value| {
            json!({"nodes": {
                "read": read,
                "verify": verify,
                "plan": {"task": "t", "schema": {"type": "array"}},
                "each": {"task": "t", "fanout": "plan"},
                "solo": {"task": "t", "fanout": ["x"]}
            }})
        };
        let read = json!({"task": "t", "fanout": ["a.rs", "b.rs"]});
        let verify = json!({"task": "t", "fanout": "read"});
        // The source needs no `schema`, and may declare a non-array one.
        let mut object = read.clone();
        object["schema"] = json!({"type": "object"});
        for source in [&read, &object] {
            assert_eq!(
                validate_def(&parse(request(source, &verify)).definition)
                    .map_err(|e| e.to_string()),
                Ok(())
            );
        }

        use OnError::{Continue, Fail};
        let on_error = |read: &Value, verify: &Value| {
            let n = parse(request(read, verify)).definition.nodes;
            ["read", "verify", "each", "solo"].map(|id| n[id].on_error)
        };
        assert_eq!(
            on_error(&read, &verify),
            [Continue, Continue, Fail, Fail],
            "a stage drops its item; a fanout outside any chain keeps the default"
        );
        let mut strict_read = read.clone();
        strict_read["on_error"] = json!("fail");
        assert_eq!(
            on_error(&strict_read, &verify),
            [Fail, Continue, Fail, Fail]
        );
        let mut strict_verify = verify.clone();
        strict_verify["on_error"] = json!("fail");
        assert_eq!(
            on_error(&read, &strict_verify),
            [Continue, Fail, Fail, Fail]
        );
    }

    #[test]
    fn rejects_a_follower_that_reads_a_fanout_of_its_chain() {
        let check = |verify: Value, fix: Value| {
            let req = parse(json!({"nodes": {
                "plan": {"task": "t"},
                "read": {"task": "t", "fanout": ["a.rs", "b.rs"]},
                "verify": verify,
                "fix": fix,
                "report": {"task": "t", "reads": "read"}
            }}));
            validate_def(&req.definition).map_err(|e| e.to_string())
        };
        let follower =
            |src: &str, reads: Value| json!({"task": "t", "fanout": src, "reads": reads});
        let fix = json!({"task": "t", "fanout": "verify"});
        let refused = |id: &str, dep: &str, pass_on: &str| {
            Err(format!(
                "invalid workflow: node '{id}': reads \"{dep}\", a fanout node of the chain it \
                 follows, so every copy of '{id}' would wait for all of '{dep}'. A copy already \
                 receives its own item's previous result as `fanout_item`; drop \"{dep}\" from \
                 `reads`{pass_on}. A plain node that reads \"{dep}\" gets all its results as one \
                 array"
            ))
        };
        // A follower may read a node outside its chain, and a plain node may read a stage.
        assert_eq!(check(follower("read", json!("plan")), fix.clone()), Ok(()));
        for reads in [json!("read"), json!(["plan", "read"])] {
            assert_eq!(
                check(follower("read", reads), fix.clone()),
                refused("verify", "read", "")
            );
        }
        assert_eq!(
            check(
                json!({"task": "t", "fanout": "read"}),
                follower("verify", json!("read"))
            ),
            refused(
                "fix",
                "read",
                "; only the previous stage's result arrives, so have 'verify' pass on in its \
                 own result what 'fix' needs from 'read'"
            ),
            "an earlier stage than the source"
        );
    }

    #[test]
    fn a_follower_keeps_the_refusals_that_cover_it() {
        let refused = |nodes: Value| {
            validate_def(&parse(json!({"nodes": nodes})).definition)
                .unwrap_err()
                .to_string()
        };
        let err = refused(json!({"x": {"task": "t", "fanout": "x"}}));
        assert!(err.contains("cycle through node"), "{err}");

        let err = refused(json!({
            "work": {"task": "t", "fanout": ["a", "b"]},
            "check": {"task": "t", "reads": "work",
                      "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                                 "required": ["verdict"]},
                      "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "fail"},
                               "max_repeats": 2}},
            "after": {"task": "t", "fanout": "work"}
        }));
        assert!(
            err.contains("node 'after' reads 'work', a loop.body node of 'check'"),
            "{err}"
        );

        let err = refused(json!({
            "read": {"task": "t", "fanout": ["a", "b"]},
            "verify": {"task": "t", "fanout": "read",
                       "schema": {"type": "object", "properties": {"ok": {"type": "boolean"}},
                                  "required": ["ok"]}},
            "report": {"task": "t", "when": {"field": "verify.ok", "is": true}}
        }));
        assert!(
            err.contains(
                "node 'report': when.field \"verify.ok\" picks a field, but 'verify' is a fanout \
                 node"
            ),
            "{err}"
        );
    }

    #[test]
    fn old_shape_request_names_each_recipe_once() {
        let err = refusal(json!({"definition": {
            "version": 1,
            "nodes": {
                "a": {"agent": {"model": "m"}, "input": {"from": "run_input", "template": "x"}},
                "b": {"agent": {"model": "m", "output": {"type": "json"}},
                      "input": {"from": "node:a"}, "depends_on": ["a"]},
                "c": {"agent": {"model": "m"}, "input": {"from": "node:b"}, "depends_on": ["b"]}
            },
            "output": {"from": "node:c"}
        }}));
        assert!(err.starts_with("workflow::start: 6 problems:"), "{err}");
        for (recipe, nodes) in [
            ("`definition` was removed", ""),
            ("`version` was removed: drop it", ""),
            ("not {\"from\":…}", ""),
            ("`agent` was removed: put `model`", "(node `a` and 2 more)"),
            ("a node has no `input`", "(node `a` and 2 more)"),
            ("`depends_on` is not a node field", "(node `b` and 1 more)"),
        ] {
            assert_eq!(err.matches(recipe).count(), 1, "{recipe}: {err}");
            let line = err.lines().find(|l| l.contains(recipe)).unwrap();
            assert!(line.ends_with(nodes), "{line}");
        }
        assert!(!err.contains("missing `task`"), "{err}");
    }

    #[test]
    fn shape_pass_rows() {
        let node = |extra: Value| {
            let mut a = json!({"task": "t"});
            a.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({"nodes": {"a": a, "b": {"task": "t"}}})
        };
        let top = |key: &str, value: Value| {
            let mut v = json!({"nodes": {"a": {"task": "t"}, "b": {"task": "t"}}});
            v[key] = value;
            v
        };
        let cases: Vec<(Value, &str)> = vec![
            (top("reply_to", json!({})), "`reply_to` was removed"),
            (
                json!({"definition": {"nodes": {"a": {"task": "t"}}}}),
                "`definition` was removed",
            ),
            (
                json!({"workflow": {"nodes": {"a": {"task": "t"}}}}),
                "`definition` was removed",
            ),
            (top("version", json!(1)), "`version` was removed: drop it"),
            (
                top("c", json!({"task": "t"})),
                "`c` looks like a node written beside `nodes`: move it inside `nodes`",
            ),
            (
                top("model", json!("m")),
                "`model` is a node field: put it inside a node under `nodes`",
            ),
            (top("name", json!("x")), "unknown top-level field `name`"),
            (json!({}), "missing `nodes`"),
            (json!({"nodes": {}}), "`nodes` is empty"),
            (
                json!({"nodes": [1]}),
                "`nodes` must be an object keyed by node id, not an array",
            ),
            (
                json!({"nodes": {"a.b": {"task": "t"}}}),
                "node id `a.b` must not contain `#`, `.` or `/`",
            ),
            (
                json!({"nodes": {"a": {"task": "t"}, "output": "a"}}),
                "`output` is a top-level field written inside `nodes`: close `nodes` first",
            ),
            (top("output", json!({"from": "node:a"})), "not {\"from\":…}"),
            (
                top("output", json!([])),
                "`output` must name a node; omit it to return every node",
            ),
            (
                top("output", json!("node:a")),
                "`output`: write the bare id `a`, not `node:a`",
            ),
            (
                top("output", json!("x")),
                "`output` names `x`, which is not a node (nodes: a, b)",
            ),
            (
                top("max_concurrency", json!("2")),
                "`max_concurrency` must be a non-negative integer, not a string",
            ),
            (
                top("max_concurrency", json!(-1)),
                "`max_concurrency` must be a non-negative integer, not -1",
            ),
            (
                node(json!({"timeout_ms": 1.5})),
                "node `a`: `timeout_ms` must be a non-negative integer, not 1.5",
            ),
            (
                node(json!({"read_only": "yes"})),
                "node `a`: `read_only` must be true or false, not a string",
            ),
            (
                node(json!({"when": "b.risk == high"})),
                "node `a`: `when` must be an object, not a string",
            ),
            (
                node(json!({"skip_if_read_skipped": 1})),
                "node `a`: `skip_if_read_skipped` must be true or false, not a number",
            ),
            (
                node(json!({"reads": []})),
                "node `a`: `reads` is an empty array",
            ),
            (
                node(json!({"agent": {"model": "m"}})),
                "`agent` was removed: put `model`",
            ),
            (
                node(json!({"agent": "p"})),
                "`agent` was removed: a profile id goes in \"profile\":\"x\" (node `a`)",
            ),
            (
                node(json!({"input": {"from": "run_input"}})),
                "a node has no `input`",
            ),
            (
                node(json!({"depends_on": ["b"]})),
                "`depends_on` is not a node field",
            ),
            (
                node(json!({"output": {"type": "json"}})),
                "`output` is not a node field",
            ),
            (
                node(json!({"notify": {"function_id": "f"}})),
                "node `a`: `notify` is a top-level field: put it beside `nodes`",
            ),
            (
                node(json!({"default_functions": []})),
                "node `a`: on a node the field is `functions`",
            ),
            (
                node(json!({"c": {"task": "t"}})),
                "node `a`: `c` looks like a node written inside `a`; close `a` first",
            ),
            (node(json!({"x": 1})), "node `a`: unknown field `x`"),
            (
                json!({"nodes": {"a": {}}}),
                "node `a`: missing `task`, the text that tells this node",
            ),
            (
                json!({"nodes": {"a": {"task": " "}}}),
                "node `a`: missing `task`",
            ),
            (
                json!({"nodes": {"a": {"task": 1}}}),
                "node `a`: missing `task`",
            ),
            (
                node(json!({"reads": {"from": "b"}})),
                "node `a`: `reads` must be a node id or an array of ids, not an object",
            ),
            (
                node(json!({"reads": ["b", 1]})),
                "node `a`: `reads` must be a node id or an array of ids, not an array holding a number",
            ),
            (
                node(json!({"reads": "node:b"})),
                "node `a`: write the bare id `b`, not `node:b`",
            ),
            (
                node(json!({"fanout": "node:b.x"})),
                "node `a`: write the bare id `b.x`, not `node:b.x`",
            ),
            (
                node(json!({"reads": ["b", "b..x"]})),
                "node `a`: `reads` \"b..x\" has an empty path segment: write \"b\" or \"b.<field>\"",
            ),
            (
                node(json!({"reads": "x"})),
                "node `a`: `reads` names `x`, which is not a node (nodes: a, b). Omit `reads`",
            ),
            (
                node(json!({"reads": "x.y"})),
                "node `a`: `reads` names `x`, which is not a node (nodes: a, b). Omit `reads`",
            ),
            (
                node(json!({"reads": "run_input"})),
                "node `a`: the run `input` is not a node",
            ),
            (
                node(json!({"fanout": "input.items"})),
                "node `a`: the run `input` is not a node",
            ),
            (
                node(json!({"fanout": {"over": "node:b.x"}})),
                "node `a`: `fanout` is a string, \"<id>.<path to an array>\" or a fanout node id, \
                 or an array of values, not {\"over\":…}",
            ),
            (
                node(json!({"fanout": []})),
                "node `a`: `fanout` is an empty array",
            ),
            (
                node(json!({"fanout": "[\"x\"]"})),
                "node `a`: `fanout` holds an array written as a string",
            ),
            (
                node(json!({"fanout": "x.items"})),
                "node `a`: `fanout` names `x`, which is not a node",
            ),
            (
                node(json!({"schema": {"type": "json", "schema": {"type": "object"}}})),
                "node `a`: `schema` is the JSON Schema itself",
            ),
            (
                node(json!({"schema": {"type": "text"}})),
                "node `a`: omit `schema` for a text node",
            ),
            (
                node(json!({"provider": "groq"})),
                "node `a`: `provider` needs `model`",
            ),
            (
                node(json!({"model": " ", "provider": "groq"})),
                "node `a`: `provider` needs `model`",
            ),
        ];
        for (request, expected) in cases {
            let err = refusal(request.clone());
            assert!(err.contains(expected), "{request}\n{expected}\n{err}");
            assert!(err.ends_with(SHAPE_HINT), "{err}");
        }
    }

    #[test]
    fn listed_node_ids_are_capped() {
        let mut nodes = serde_json::Map::new();
        for i in 0..25 {
            nodes.insert(format!("n{i:02}"), json!({"task": "t"}));
        }
        nodes.insert("r".into(), json!({"task": "t", "reads": "x"}));
        let err = refusal(json!({ "nodes": nodes }));
        assert!(err.contains("n19 and 6 more). Omit"), "{err}");
    }

    #[test]
    fn known_keys_pass_the_shape_pass() {
        // A run input may itself look like a node.
        parse(json!({"input": {"task": "Fix the login bug"}, "nodes": {"a": {"task": "t"}}}));
        // A profile node may set a provider; a node may read `input` when it is a node id.
        parse(json!({"nodes": {
            "input": {"task": "t"},
            "a": {"task": "t", "reads": "input", "profile": "p", "provider": "groq"}
        }}));
    }

    #[test]
    fn title_is_trimmed_cut_at_80_chars_and_dropped_when_blank() {
        let title = |t: Value| parse(json!({"nodes": {"a": {"task": "t"}}, "title": t})).title;
        assert_eq!(
            title(json!("  Writing tests \n")).as_deref(),
            Some("Writing tests")
        );
        let long = format!("{}  b", "é".repeat(79));
        assert_eq!(title(json!(long)), Some("é".repeat(79)));
        assert_eq!(title(json!("   ")), None);
        assert_eq!(title(Value::Null), None);
    }

    #[test]
    fn from_run_is_a_top_level_key() {
        let from = |v: Value| flat(|r| r["from_run"] = v).map(|req| req.from_run);
        assert_eq!(from(json!(" r_1 ")).unwrap().as_deref(), Some("r_1"));
        assert_eq!(from(json!("  ")).unwrap(), None);
        assert_eq!(from(Value::Null).unwrap(), None);
        let err = from(json!(7)).unwrap_err();
        assert!(
            err.contains("`from_run` must be a run id string, not a number"),
            "{err}"
        );
        assert!(SHAPE_HINT.contains("from_run"));
    }

    #[test]
    fn reuse_source_refuses_a_missing_a_running_and_an_unreadable_run() {
        let run = |status: &str| -> WorkflowRunRecord {
            serde_json::from_value(json!({
                "run_id": "r_1", "step": 0, "status": status, "def_ref": "r_1",
                "input": {}, "created_at": 0, "updated_at": 0
            }))
            .unwrap()
        };
        let def = || Ok(Some(well_formed_def()));
        let refusal = |r: Result<(WorkflowRunRecord, WorkflowDef), WorkflowError>| match r {
            Err(WorkflowError::InvalidDef(m)) => m,
            other => panic!("expected a refusal, got {other:?}"),
        };
        for status in ["completed", "failed", "cancelled"] {
            let (src, _) = reuse_source("r_1", Ok(Some(run(status))), def()).unwrap();
            assert_eq!(src.run_id, "r_1");
        }
        for status in ["running", "awaiting_nodes"] {
            let msg = refusal(reuse_source("r_1", Ok(Some(run(status))), def()));
            assert!(
                msg.contains(&format!("`r_1` is still running (status `{status}`)")),
                "{msg}"
            );
            // Stopped, not yet finalized by its tick.
            let mut stopping = run(status);
            stopping.abort = true;
            let msg = refusal(reuse_source("r_1", Ok(Some(stopping)), def()));
            assert!(
                msg.contains("`r_1` is being stopped: retry in a moment"),
                "{msg}"
            );
        }
        let missing = refusal(reuse_source("r_1", Ok(None), def()));
        assert!(missing.contains("`r_1`: no such run"), "{missing}");
        // Collected halfway: the definition goes first.
        let half = refusal(reuse_source("r_1", Ok(Some(run("failed"))), Ok(None)));
        assert!(half.contains("no such run"), "{half}");
        let bad = serde_json::from_value::<WorkflowRunRecord>(json!({"run_id": 1})).unwrap_err();
        let msg = refusal(reuse_source("r_1", Err(WorkflowError::Serde(bad)), def()));
        assert!(msg.contains("`r_1` cannot be read"), "{msg}");
        // A failed state read is not a refusal: the caller may retry.
        assert!(matches!(
            reuse_source("r_1", Err(WorkflowError::State("timed out".into())), def()),
            Err(WorkflowError::State(_))
        ));
    }

    #[test]
    fn null_means_omitted() {
        let req = parse(json!({
            "nodes": {"a": {
                "task": "t", "reads": null, "fanout": ["x", "y"], "schema": null, "model": null,
                "provider": null, "profile": null, "system_prompt": null, "functions": null,
                "filesystem_root": null, "loop": null, "label": null, "phase": null,
                "timeout_ms": null, "retries": null, "read_only": null, "on_error": null, "agent": null,
                "input": null, "depends_on": null
            }},
            "input": null, "output": null, "max_concurrency": null, "default_functions": null,
            "idempotency_key": null, "notify": null, "caller_session_id": null,
            "caller_fs_root": null, "title": null, "definition": null, "version": null,
            "max_total_tokens": null, "max_cost_usd": null
        }));
        let a = &req.definition.nodes["a"];
        assert!(
            a.input.from.is_literal("fanout_item"),
            "the copy receives its bare element"
        );
        assert_eq!(a.on_error, crate::types::OnError::Fail);
        assert!(!a.read_only);
        assert!(
            serde_json::to_value(a).unwrap().get("read_only").is_none(),
            "an omitted read_only is not stored"
        );
        assert_eq!(a.agent, AgentSpec::default());
        assert_eq!(req.definition.output.from, OutputFrom::One("node:a".into()));
        assert_eq!(req.input, Value::Null);
        assert_eq!(req.budget, None);
    }

    #[test]
    fn start_schema_is_flat_open_and_self_documenting() {
        let schema = schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<StartRequest>();
        let schema = serde_json::to_value(schema).unwrap();
        assert_eq!(schema["title"], "StartRequest");
        assert_eq!(schema["required"], json!(["nodes"]));
        assert!(schema.get("additionalProperties").is_none(), "{schema:#}");
        for gone in ["definition", "workflow", "version"] {
            assert!(schema["properties"].get(gone).is_none(), "{gone}");
        }
        let node = &schema["definitions"]["Node"];
        // `task` is required unless `call`; the shape pass says so.
        assert!(node.get("required").is_none(), "{node:#}");
        assert!(node.get("additionalProperties").is_none(), "{node:#}");
        for gone in ["agent", "input", "depends_on", "output"] {
            assert!(node["properties"].get(gone).is_none(), "{gone}");
        }
        assert!(
            node["properties"]["schema"]["type"]
                .to_string()
                .contains("object"),
            "{node:#}"
        );
        let fanout = serde_json::to_string(&schema["definitions"]["Fanout"]).unwrap();
        assert!(
            fanout.contains("\"string\"") && fanout.contains("\"array\""),
            "{fanout}"
        );
        let blob = schema.to_string().to_lowercase();
        for needle in [
            "your own model",
            "router::models::list",
            "no other node reads",
            "runs per element",
            "fanout_item",
            "loop_previous",
            "own_previous",
            "grants no permissions",
        ] {
            assert!(blob.contains(needle), "the start schema lost {needle:?}");
        }
    }

    // -----------------------------------------------------------------------
    // The model step
    // -----------------------------------------------------------------------

    fn model_def() -> WorkflowDef {
        parse(json!({"nodes": {
            "plain": {"task": "t"},
            "prof": {"task": "t", "profile": "p"},
            "prof_pin": {"task": "t", "profile": "p", "provider": "groq"},
            "explicit": {"task": "t", "model": "m1"}
        }}))
        .definition
    }

    #[test]
    fn inherit_caller_model_fills_omitted_models() {
        let mut def = model_def();
        let caller = CallerModel::Known {
            model: "caller-m".into(),
            provider: Some("anthropic".into()),
        };
        assert!(inherit_caller_model(&mut def, &caller).is_empty());
        let agent = |id: &str| def.nodes[id].agent.clone();
        assert_eq!(agent("plain").model, "caller-m");
        assert_eq!(agent("plain").provider.as_deref(), Some("anthropic"));
        assert_eq!(agent("prof").model, "caller-m");
        assert_eq!(
            agent("prof").provider,
            None,
            "a profile node keeps the routed provider"
        );
        assert_eq!(
            agent("prof_pin").model,
            "",
            "a written provider is left as written"
        );
        assert_eq!(agent("prof_pin").provider.as_deref(), Some("groq"));
        assert_eq!(agent("explicit").model, "m1");

        for caller in [CallerModel::NoSession, CallerModel::Unreadable] {
            let mut def = model_def();
            assert_eq!(
                inherit_caller_model(&mut def, &caller),
                vec!["plain".to_string()]
            );
            assert_eq!(
                def.nodes["prof"].agent.model, "",
                "the profile's pin applies"
            );
        }
    }

    #[test]
    fn blank_model_and_provider_inherit_the_callers_model() {
        let req = parse(json!({"nodes": {"a": {"task": "t", "model": " ", "provider": ""}}}));
        assert!(inherits_model(&req.definition.nodes["a"]));
    }

    #[test]
    fn model_step_checks_written_ids_not_inherited_ones() {
        let registered = BTreeSet::from([("anthropic".to_string(), "m1".to_string())]);
        let caller = CallerModel::Known {
            model: "caller-only".into(),
            provider: None,
        };
        let mut def = model_def();
        assert_eq!(model_step(&mut def, Some(&registered), &caller), Ok(()));
        assert_eq!(def.nodes["plain"].agent.model, "caller-only");

        let mut def = model_def();
        def.nodes.get_mut("explicit").unwrap().agent.model = "nope".into();
        let err = model_step(&mut def, Some(&registered), &caller).unwrap_err();
        assert!(err.contains("unknown model(s) [\"nope\"]"), "{err}");
        assert!(!err.contains("caller-only"), "{err}");
    }

    #[test]
    fn effort_parses_and_is_checked() {
        let node = |effort: Value| json!({"nodes": {"n": {"task": "t", "effort": effort}}});
        let agent = parse(node(json!(" High "))).definition.nodes["n"]
            .agent
            .clone();
        assert_eq!(agent.effort.as_deref(), Some("High"));
        assert_eq!(agent.thinking_level(), Some("high"));
        let agent = parse(node(json!("max"))).definition.nodes["n"]
            .agent
            .clone();
        assert_eq!(agent.thinking_level(), None, "a native effort is no level");
        let agent = parse(node(json!(" Default "))).definition.nodes["n"]
            .agent
            .clone();
        assert_eq!(agent.effort, None, "`default` means unset");

        let err = refusal(node(json!(3)));
        assert!(
            err.contains("`effort` must be a string, not a number"),
            "{err}"
        );
        for bad in [" ".to_string(), "x".repeat(81)] {
            let err = validate_def(&parse(node(json!(bad))).definition)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("node 'n': effort must be non-empty and at most 80 characters"),
                "{err}"
            );
        }
        assert!(validate_def(&parse(node(json!("x".repeat(80)))).definition).is_ok());
    }

    #[test]
    fn model_step_refuses_a_native_effort_without_a_provider() {
        let known = |provider: Option<&str>| CallerModel::Known {
            model: "caller-m".into(),
            provider: provider.map(str::to_string),
        };
        let with_effort = |id: &str, effort: &str| {
            let mut def = model_def();
            def.nodes.get_mut(id).unwrap().agent.effort = Some(effort.into());
            def
        };
        let run = |mut def: WorkflowDef, caller: &CallerModel| model_step(&mut def, None, caller);

        // A profile node never inherits the provider, so a native effort has none.
        let err = run(with_effort("prof", "max"), &known(Some("anthropic"))).unwrap_err();
        assert!(err.contains("node(s) `prof`"), "{err}");
        assert!(err.contains("set `provider`"), "{err}");
        assert_eq!(
            run(with_effort("prof_pin", "max"), &known(None)),
            Ok(()),
            "a written provider carries it"
        );
        let mut def = with_effort("plain", "max");
        assert_eq!(
            model_step(&mut def, None, &known(Some("anthropic"))),
            Ok(())
        );
        assert_eq!(
            def.nodes["plain"].agent.provider.as_deref(),
            Some("anthropic")
        );
        let err = run(with_effort("plain", "max"), &known(None)).unwrap_err();
        assert!(err.contains("node(s) `plain`"), "{err}");
        // `provider` alone would hit "`provider` needs `model`" on a plain node.
        assert!(
            err.contains("set `provider`, and `model` on a node without `profile`"),
            "{err}"
        );
        // A level needs no provider.
        assert_eq!(run(with_effort("prof", "high"), &known(None)), Ok(()));
    }

    #[test]
    fn caller_model_reads_the_status_context() {
        assert_eq!(
            caller_model_from_status(&json!({"context": {"model": "gpt", "provider": "openai"}})),
            CallerModel::Known {
                model: "gpt".into(),
                provider: Some("openai".into())
            }
        );
        assert_eq!(
            caller_model_from_status(&json!({"context": {"model": "gpt"}})),
            CallerModel::Known {
                model: "gpt".into(),
                provider: None
            }
        );
        for resp in [
            json!({}),
            json!({"context": null}),
            json!({"context": {"model": " "}}),
        ] {
            assert_eq!(
                caller_model_from_status(&resp),
                CallerModel::Unreadable,
                "{resp}"
            );
        }
    }

    #[test]
    fn model_problems_name_every_problem() {
        let registered = BTreeSet::from([("anthropic".to_string(), "m1".to_string())]);
        assert_eq!(
            model_problems(&[], &[], &CallerModel::NoSession, Some(&registered)),
            None
        );
        let msg = model_problems(
            &["gpt-4o-mini".to_string()],
            &["a".to_string(), "b".to_string()],
            &CallerModel::NoSession,
            Some(&registered),
        )
        .unwrap();
        assert!(
            msg.contains(
                "unknown model(s) [\"gpt-4o-mini\"]: not registered on this engine. Omit `model` \
                 to run on your own model, or use one of: m1"
            ),
            "{msg}"
        );
        assert!(
            msg.contains(
                "node(s) `a`, `b`: no `model`, and this call has no caller session to inherit one \
                 from; set `model` to one of: m1"
            ),
            "{msg}"
        );
        let msg = model_problems(&[], &["a".to_string()], &CallerModel::Unreadable, None).unwrap();
        assert_eq!(
            msg,
            "node(s) `a`: no `model`, and your session's model could not be read; set `model` to \
             an id from router::models::list"
        );
    }

    // -----------------------------------------------------------------------
    // Function nodes (`call`)
    // -----------------------------------------------------------------------

    fn call_request() -> Value {
        json!({"nodes": {
            "find": {"task": "Find.", "schema": {"type": "array"}},
            "dedupe": {"reads": "find", "call": {"function_id": "fp::uniqBy", "args": {"path": "/id"}}}
        }})
    }

    #[test]
    fn a_call_node_parses_without_task_and_lowers_to_a_json_node() {
        let req = parse(call_request());
        assert_eq!(
            serde_json::to_value(&req.definition.nodes["dedupe"]).unwrap(),
            json!({"agent": {"output": {"type": "json"}}, "input": {"from": "node:find"},
                   "depends_on": ["find"],
                   "call": {"function_id": "fp::uniqBy", "args": {"path": "/id"}}})
        );
        assert_eq!(
            validate_def(&req.definition).map_err(|e| e.to_string()),
            Ok(())
        );
        // A schema is kept as the node's contract; null args count as omitted.
        let req = parse(
            json!({"nodes": {"flat": {"call": {"function_id": "fp::flatten", "args": null},
                                                  "schema": {"type": "object"}}}}),
        );
        let flat = &req.definition.nodes["flat"];
        assert_eq!(
            flat.agent.output,
            Some(json!({"type": "json", "schema": {"type": "object"}}))
        );
        assert_eq!(flat.call.as_ref().unwrap().args, None);
        assert_eq!(flat.input.template, None);
        // A node named like a top-level key is a node when it has `call`.
        let req = parse(json!({"nodes": {"output": {"call": {"function_id": "fp::compact"}}}}));
        assert!(req.definition.nodes["output"].call.is_some());
        // `at` is one pointer or several.
        for at in [json!("/input"), json!(""), json!(["/input/a", ""])] {
            let req =
                parse(json!({"nodes": {"n": {"call": {"function_id": "fp::size", "at": at}}}}));
            assert_eq!(
                serde_json::to_value(&req.definition.nodes["n"].call).unwrap()["at"],
                at
            );
        }
    }

    #[test]
    fn the_shape_pass_refuses_a_malformed_call_node() {
        let cases = [
            (
                json!("fp::compact"),
                "`call` must be {\"function_id\":\"fp::…\",\"args\":{…}}, not a string",
            ),
            (
                json!({"args": {}}),
                "`call.function_id` must name the function to run, for example \"fp::compact\"",
            ),
            (
                json!({"function_id": " "}),
                "`call.function_id` must name the function",
            ),
            (
                json!({"function_id": "fp::take", "args": [3]}),
                "`call.args` must be an object, not an array",
            ),
            (
                json!({"function_id": "fp::take", "args": {"value": 1}}),
                "`call.args.value` is where the node's input goes: remove it and name the source in `reads`",
            ),
            (
                json!({"function_id": "fp::take", "fn": 1}),
                "unknown `call` field `fn` (fields: function_id, args, at)",
            ),
            (
                json!({"function_id": "fp::size", "at": "input"}),
                "`call.at` must be a JSON pointer into the node's input (\"\" or starting with \
                 \"/\", for example \"/input\"), or a non-empty array of them",
            ),
            (
                json!({"function_id": "fp::size", "at": []}),
                "`call.at` must be",
            ),
            (
                json!({"function_id": "fp::size", "at": ["/a", 1]}),
                "`call.at` must be",
            ),
            (
                json!({"function_id": "fp::size", "at": {"p": "/a"}}),
                "`call.at` must be",
            ),
        ];
        for (call, want) in cases {
            let err = refusal(json!({"nodes": {"x": {"call": call}}}));
            assert!(err.contains(&format!("node `x`: {want}")), "{want}\n{err}");
            assert!(!err.contains("missing `task`"), "{err}");
        }
        let err = refusal(
            json!({"nodes": {"x": {"call": {"function_id": "fp::compact"},
            "task": "t", "model": "m", "provider": "p", "retries": 1, "read_only": null}}}),
        );
        assert!(
            err.contains(
                "node `x`: a `call` node runs a function, not a model session: remove \
                          `task`, `model`, `provider`, `retries`"
            ),
            "{err}"
        );
        assert!(!err.contains("`provider` needs `model`"), "{err}");
        // A null key counts as omitted, so `task: null` on a call node is no task.
        let req = serde_json::from_value::<StartRequest>(json!({"nodes": {"x": {
            "call": {"function_id": "fp::compact"}, "task": null}}}))
        .expect("`task: null` on a call node is no task");
        assert!(req.definition.nodes["x"].call.is_some());
        // A call has no session to run at an effort; a native one must not ask for a provider.
        for effort in ["high", "max"] {
            let err = refusal(json!({"nodes": {"x": {
                "call": {"function_id": "fp::compact"}, "effort": effort}}}));
            assert!(
                err.contains(
                    "node `x`: a `call` node runs a function, not a model session: remove `effort`"
                ),
                "{err}"
            );
            assert!(!err.contains("set `provider`"), "{err}");
        }
        assert!(refusal(json!({"nodes": {"x": {}}})).contains("node `x`: missing `task`"));
        // The result is the `{"value": …}` envelope, so only an object schema can match it.
        let err = refusal(
            json!({"nodes": {"x": {"call": {"function_id": "fp::flatten"},
            "schema": {"type": "array"}}}}),
        );
        assert!(
            err.contains(
                "node `x`: a `call` node's result is {\"value\": …}, so its `schema` must \
                 describe an object, not type \"array\": put the value's schema under \
                 `properties.value`"
            ),
            "{err}"
        );
    }

    #[test]
    fn rule_7_lets_a_call_node_run_fp_transforms_only() {
        // Each listed id is a transform fp's own pipe runs, so it returns `{"value": …}`.
        for id in CALLABLE {
            assert!(::fp::util::apply(id, &json!({})).is_some(), "{id}");
        }
        for (id, tail) in [
            ("shell::exec", "would see another function"),
            (
                "fp::pipe",
                "fp::pipe returns receipts, not the value: chain function nodes instead",
            ),
            ("fp::batch", "would see another function"),
            ("fp::inject-guidance", "would see another function"),
            ("fp::when", "would see another function"),
            ("fp::", "would see another function"),
            ("fpx::compact", "would see another function"),
        ] {
            let mut req = call_request();
            req["nodes"]["dedupe"]["call"]["function_id"] = json!(id);
            let err = validate_def(&parse(req).definition)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(&format!(
                    "node 'dedupe': call.function_id \"{id}\" cannot run in a function node"
                )),
                "{err}"
            );
            assert!(err.ends_with(tail), "{err}");
        }
    }

    #[test]
    fn caller_allows_follows_the_harness_policy_fail_closed() {
        let id = "fp::uniqBy";
        assert!(caller_allows(&caller(&["*"], &[]), id));
        assert!(caller_allows(&caller(&["fp::*"], &["shell::*"]), id));
        assert!(
            !caller_allows(&caller(&["fp::uniq"], &[]), id),
            "an exact id covers itself only"
        );
        assert!(
            !caller_allows(&caller(&["*"], &["fp::*"]), id),
            "a deny wins"
        );
        assert!(
            !caller_allows(&caller(&[], &[]), id),
            "an empty allow denies"
        );
        assert!(
            !caller_allows(&caller(&["laptop/fp::*"], &[]), id),
            "a namespaced allow does not grant"
        );
        assert!(
            !caller_allows(&caller(&["*"], &["laptop/fp::*"]), id),
            "a namespaced deny denies"
        );
        assert!(
            !caller_allows(&caller(&["*", "fp::["], &[]), id),
            "a bad glob denies"
        );
        assert!(
            !caller_allows(&caller(&["*"], &["fp::["]), id),
            "a bad deny glob denies"
        );
    }

    #[test]
    fn call_blocked_names_the_node_and_ignores_session_nodes() {
        let def = parse(call_request()).definition;
        assert_eq!(call_blocked(&def, &caller(&["fp::*"], &[])), None);
        assert_eq!(
            call_blocked(&def, &caller(&["web::*"], &[])).as_deref(),
            Some("node 'dedupe': call.function_id \"fp::uniqBy\" is not permitted")
        );
    }

    #[test]
    fn narrow_to_caller_refuses_a_call_its_caller_could_not_make() {
        let turn = |allow: Value| json!({"options": {"functions": {"allow": allow}}});
        let mut def = parse(call_request()).definition;
        narrow_to_caller(&mut def, &turn(json!(["*"])), "s_1").expect("fp is allowed");
        let mut def = parse(call_request()).definition;
        let err = narrow_to_caller(&mut def, &turn(json!(["web::*"])), "s_1")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "node 'dedupe': call.function_id \"fp::uniqBy\" is not permitted by the \
                 dispatch policy of session `s_1`: a function node can only call what its \
                 caller can"
            ),
            "{err}"
        );
        let err = narrow_to_caller(&mut def, &json!({}), "s_1")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("the dispatch policy of session `s_1` could not be read"),
            "{err}"
        );
    }

    #[test]
    fn a_call_node_needs_no_model_and_no_submit() {
        let mut def = parse(call_request()).definition;
        assert_eq!(model_step(&mut def, None, &CallerModel::NoSession), Err(
            "node(s) `find`: no `model`, and this call has no caller session to inherit one from; \
             set `model` to an id from router::models::list".to_string()));
        assert_eq!(def.nodes["dedupe"].agent.model, "");
        // A deny on submit blocks only the session JSON node.
        let mut def = parse(call_request()).definition;
        def.default_functions = Some(json!({"allow": ["*"], "deny": ["workflow-result::*"]}));
        assert!(submit_blocked(&def).is_some_and(|why| why.contains("node 'find'")));
        def.nodes.remove("find");
        assert_eq!(submit_blocked(&def), None);
    }

    #[test]
    fn only_an_unregistered_answer_refuses_a_call() {
        let remote = |code: &str, message: &str| iii_sdk::Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        let id = "fp::uniqBy";
        assert!(not_registered(
            id,
            &remote("NOT_FOUND", "Function 'fp::uniqBy' is not registered.")
        ));
        assert!(!not_registered(
            id,
            &remote("NOT_FOUND", "Function 'fp::uniqBy' is ambiguous")
        ));
        assert!(!not_registered(
            id,
            &remote("FORBIDDEN", "Function 'fp::uniqBy' is not registered.")
        ));
        assert!(!not_registered(id, &iii_sdk::Error::Timeout));
    }
}
