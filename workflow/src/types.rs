use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    AwaitingNodes,
    Completed,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// What a node's failure does to the rest of the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// A failed or cancelled node fails the run when the output needs it.
    #[default]
    Fail,
    /// A failed or cancelled node counts as finished with a `null` result: its
    /// consumers still fire, and a fan-in keeps the `null` at its position. A
    /// copy of a fanout that follows it is skipped instead. Start writes it on a
    /// fanout that follows another or is followed by one when the request names
    /// no `on_error`.
    Continue,
}

impl OnError {
    pub fn is_fail(&self) -> bool {
        *self == Self::Fail
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    #[default]
    Pending,
    Running,
    Done,
    Failed,
    Cancelled,
    /// The node's `when` did not hold, or it passed on a skip: it never ran and
    /// its readers receive `null`. Ended, and not a failure.
    Skipped,
}

impl NodeState {
    /// Done, Failed, Cancelled or Skipped.
    pub fn has_ended(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Cancelled | Self::Skipped
        )
    }
}

/// Token and cost totals over node attempts' session trees, as `harness::metrics`
/// counts them. A counter is `null` while no summed read reported it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    /// No attempt is missing from the totals, and no ended attempt's read was
    /// partial or had a generation without usage.
    #[serde(default)]
    pub complete: bool,
}

impl Usage {
    /// A node `usage` (`harness::metrics` totals plus `complete`), complete when
    /// the read was and every generation reported usage. Pure.
    pub fn from_metrics(usage: &Value) -> Self {
        let n = |key: &str| usage[key].as_u64();
        Self {
            input_tokens: n("input_tokens"),
            output_tokens: n("output_tokens"),
            cache_read_tokens: n("cache_read_tokens"),
            cache_write_tokens: n("cache_write_tokens"),
            reasoning_tokens: n("reasoning_tokens"),
            cost_usd: usage["cost_usd"].as_f64(),
            complete: usage["complete"] == true && n("unreported_generations").unwrap_or(0) == 0,
        }
    }

    /// Adds `other`'s counters; incomplete once either is. Pure.
    pub fn add(&mut self, other: &Self) {
        fn sum<T: Copy + std::ops::Add<Output = T>>(total: &mut Option<T>, more: Option<T>) {
            if let Some(more) = more {
                *total = Some(total.map_or(more, |total| total + more));
            }
        }
        sum(&mut self.input_tokens, other.input_tokens);
        sum(&mut self.output_tokens, other.output_tokens);
        sum(&mut self.cache_read_tokens, other.cache_read_tokens);
        sum(&mut self.cache_write_tokens, other.cache_write_tokens);
        sum(&mut self.reasoning_tokens, other.reasoning_tokens);
        sum(&mut self.cost_usd, other.cost_usd);
        self.complete &= other.complete;
    }
}

// ---------------------------------------------------------------------------
// Workflow definition types
// ---------------------------------------------------------------------------

/// Declarative multi-agent DAG, durable and crash-resumable: nodes are sub-agent
/// sessions, `depends_on` the edges, `output` the returned node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDef {
    /// Schema version; only `1` is supported.
    #[serde(default = "default_def_version")]
    pub version: u32,
    /// Nodes keyed by node id; an id must not contain `#`, `.`, or `/`, and the
    /// `depends_on` graph must be acyclic.
    // `#` / `.` / `/` are reserved for fanout-item / over-path parsing and result-key composition.
    pub nodes: BTreeMap<String, NodeDef>,
    /// Which node's result (or nodes' results) the whole run returns.
    pub output: OutputRef,
    /// Dispatch policy inherited by every node that omits `agent.functions` (same
    /// shape); when unset those nodes get everything except `workflow::*`,
    /// `configuration::*`, `approval::*`, `harness::hook::*` and `harness::send`.
    /// A run started from an agent turn stores it, and every node's own policy,
    /// already narrowed to the caller session's policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_functions: Option<Value>,
    /// At most this many node sessions live at once (running, or reserved for a
    /// send); further ready nodes wait for a slot. At least 1. `workflow::start`
    /// fills the worker's `default_max_concurrency` when the request omits it, so
    /// unset (no cap) only remains in a definition stored before that default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    /// What the run's final results must meet, apart from `status`; finalize
    /// writes the verdict as the record's `acceptance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept: Option<AcceptSpec>,
}

/// The request's `accept`: conditions on final results and, optionally, the node
/// whose result another node reviews.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptSpec {
    /// 1 to 16 conditions in `when`'s shape, `{"field": "<node id>.<path>", <one
    /// operator>}`, each read on the last pass of its node; a missing result or
    /// field does not hold. The node must not be a fanout, and `output` reads it.
    pub when: Vec<LoopCondition>,
    /// The session node whose result `reviewer` checks; named with `reviewer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The session node that reads `subject` whole and that a `when` condition
    /// reads; never the subject itself. Only with a reviewer can the run be
    /// `accepted`, and an `unsure` answer is refused only by a condition that
    /// names the passing answer (`equals`, not `not_equals`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
}

fn default_def_version() -> u32 {
    1
}

/// Selects the node(s) whose result becomes the run's `result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputRef {
    pub from: OutputFrom,
}

/// The run's result: one node's result, or several joined into one object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum OutputFrom {
    /// `"node:<id>"` of an existing node; the run returns its result as is. For a
    /// fanout group the result is the array of its children's results, in order.
    // A bare `<id>` is also accepted.
    One(String),
    /// Several `"node:<id>"` refs; the run returns an object keyed by node id, so
    /// independent nodes (text ones too) can all be required.
    Many(Vec<String>),
}

impl OutputFrom {
    /// The referenced node ids, `node:` stripped (a bare id is kept as is).
    pub fn node_ids(&self) -> Vec<&str> {
        let refs: &[String] = match self {
            OutputFrom::One(s) => std::slice::from_ref(s),
            OutputFrom::Many(v) => v,
        };
        refs.iter()
            .map(|s| s.strip_prefix("node:").unwrap_or(s))
            .collect()
    }
}

impl From<&str> for OutputFrom {
    fn from(s: &str) -> Self {
        OutputFrom::One(s.to_string())
    }
}

/// One agent in the DAG, plus its wiring (inputs, dependency edges, optional
/// fan-out).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeDef {
    pub agent: AgentSpec,
    pub input: InputSpec,
    /// Prerequisite node ids; the node fires only once all of them are Done (the
    /// barrier / join). A fanout that follows another (`dag::follows`) waits for
    /// that one copy by copy instead.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Fan out: one child agent runs per item of the referenced array; in a loop
    /// body, again in each pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fanout: Option<FanoutSpec>,
    /// Milliseconds an attempt may run, wall clock from its send (harness queue wait
    /// and parked time included; checked once a minute). At least 1000; defaults to
    /// the worker's `default_pending_timeout_ms`. Fanout items use the node's value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Refires after a timeout, each in a new session; a failed turn is not
    /// refired (see `read_only`). At most 10; the default refires once, and a
    /// refire repeats the node's side effects. `0` fails the node at its first
    /// timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// The node has no side effects, so a turn that fails on a transient provider
    /// failure is continued once, in the same session, a minute later. The author
    /// states it; the worker neither checks nor enforces it (`functions` still
    /// decides what the node may call).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// `"fail"` (default): a failed or cancelled node fails the run when the output
    /// needs it. `"continue"`: it counts as finished with a `null` result, so
    /// consumers still fire and the run can complete; the error stays in
    /// `node_errors`. Retries run first; a run abort still cancels everything.
    #[serde(default, skip_serializing_if = "OnError::is_fail")]
    pub on_error: OnError,
    /// Display name, at most 80 characters: the node session's title (a fanout item
    /// gets ` #<i>`) and the node's entry in `workflow::status` details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Group name, at most 80 characters; `workflow::status` counts the nodes of
    /// each phase (total, done, failed, running).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Bounded do-while loop carried by this node (the loop node): this node and
    /// its `body` run again, as new sessions, while `while` holds on this node's
    /// result. Outside the loop only this node can be read, and readers get its
    /// last pass.
    #[serde(rename = "loop", default, skip_serializing_if = "Option::is_none")]
    pub loop_spec: Option<LoopSpec>,
    /// Runs the node only when this condition holds on another node's result:
    /// `field` is `"<node id>.<path>"`, and that node is in `depends_on`. When it
    /// does not hold (also when that node has no result), the node settles
    /// `Skipped`. Not on a node of a loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<LoopCondition>,
    /// The node is skipped too when a node it depends on was skipped; otherwise
    /// it runs and reads `null` there. Implied on a `call` node outside a loop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_if_read_skipped: bool,
    /// A function node: the tick calls this function with the node's input
    /// instead of starting a session (`agent` is then only the JSON contract).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallSpec>,
}

/// The function a function node calls, settled inline by the tick: no session,
/// no tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallSpec {
    /// An fp value transform, for example `fp::compact`.
    pub function_id: String,
    /// Arguments beside `value`, which carries the node's input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<serde_json::Map<String, Value>>,
    /// A JSON pointer into the node's input, for example `"/input"` in a loop or a
    /// fanout with `reads`, or an array of pointers. `value` then carries the value
    /// there (for an array, the array of their values, in order) in place of the
    /// whole input; a pointer that finds nothing gives `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<CallAt>,
}

/// One JSON pointer, or several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CallAt {
    One(String),
    Many(Vec<String>),
}

/// A bounded do-while loop on the loop node. Pass `k` of a node runs as uid
/// `<id>#it<k>` (the first pass keeps `<id>`); every node of the loop gets
/// `{"input": <its input>, "loop_previous": <the loop node's previous result>}`, and
/// a body node also `"own_previous": <its own previous result>`, both null on the
/// first pass: the same form as a fanout copy's `{"input": …, "fanout_item": …}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoopSpec {
    /// Other node ids that repeat with the loop node; the loop node must read each
    /// of them, directly or through other body nodes. No loop node may declare
    /// `fanout`.
    #[serde(default)]
    pub body: Vec<String>,
    /// The loop repeats while this condition holds on the loop node's JSON result.
    #[serde(rename = "while")]
    pub cond: LoopCondition,
    /// Passes after the first, 1 to 100: `2` means at most 3 passes. The loop also
    /// ends quietly at the run's materialized-node cap.
    pub max_repeats: u32,
    /// The condition must be false in this many passes in a row before the loop
    /// ends on it, 1 (the default) to `max_repeats + 1`; a pass where it holds
    /// starts the count again. Set, a copy of a body fanout with `on_error:
    /// continue` that failed no longer ends the loop while another copy is done:
    /// it reads `null`, and the condition decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_passes: Option<u32>,
    /// Ends the loop early when a number in the loop node's result stops going down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall: Option<StallSpec>,
}

/// `field` of the loop node's result compared by exactly one operator. A missing
/// field, a value of another type or a null result does not hold. A node's `when`
/// uses the same shape, with `field` starting with the id of the node it reads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoopCondition {
    /// Dotted path into the loop node's JSON result, e.g. `"verdict"`. The loop
    /// node's `schema` must list each segment in `required`.
    pub field: String,
    /// Holds while the field is this string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
    /// Holds while the field is a string other than this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_equals: Option<String>,
    /// Holds while the field is one of these strings.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub one_of: Option<Vec<String>>,
    /// Holds while the field is a number below this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lt: Option<serde_json::Number>,
    /// Holds while the field is a number at most this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<serde_json::Number>,
    /// Holds while the field is a number above this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gt: Option<serde_json::Number>,
    /// Holds while the field is a number at least this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<serde_json::Number>,
    /// Holds while the field is this boolean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<bool>,
}

/// The loop ends when `field` did not go down from the previous pass in each of
/// the last `passes` passes; a missing or non-number value counts as not down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StallSpec {
    /// Dotted path to a number in the loop node's JSON result, e.g.
    /// `"open_findings"`. The loop node's `schema` must list each segment in
    /// `required`.
    pub field: String,
    /// Passes in a row without a decrease that end the loop: at least 1 and below
    /// `max_repeats`.
    pub passes: u32,
}

/// The sub-agent that runs a node (one harness session).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    /// Model id, resolved at start: as written (and checked against
    /// `router::models::list`), else the caller's model. Empty only on a profile node
    /// whose caller model was unreadable or that wrote a `provider`, so the profile's
    /// pinned model applies.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// Agent profile id (`directory::agents::*`: lowercase letters, digits, `-` and
    /// `_`, at most 64 characters), sent as the harness `options.agent`.
    /// The profile supplies the system prompt, so `system_prompt` must be omitted. A
    /// model the profile pins (also through `extends`) wins over `model`. The profile
    /// grants no permissions: `functions` still decides them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Provider override; defaults to the routed provider for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The harness that runs the node (`harness::harnesses::list`), sent as the
    /// `harness` of `harness::send`; unset for iii's own loop. Its agent has its own
    /// permissions, so `functions` and the other iii-only fields are never set with
    /// it, and `model` empty is that harness's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// System prompt appended to the child's built-in identity prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// Child dispatch policy: an allow-list array, a single string, or
    /// `{ "allow": [...], "deny": [...] }`; omit to inherit `default_functions`.
    // A bare array is wrapped into the harness `{ "allow": [...] }` FunctionPolicy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Value>,
    /// Output contract; a node another node fans out over must be
    /// `{"type":"json","schema":{...}}` declaring every field read downstream. A node
    /// read by `input.from` may be text: its consumer gets the whole text as a JSON
    /// string.
    // `schema` must be a real JSON Schema with a top-level `type`; an empty `{}` is
    // rejected at `workflow::start`. An undeclared field tends not to be emitted, so a
    // fanout over it fails at runtime. Omit (or `{ "type": "text" }`) for a text node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    /// Absolute folder the node's session runs in, in place of the caller's folder.
    /// It must lie inside the caller's folder (symlinks resolved), which is checked
    /// once, at start; a run without a caller folder cannot set it. Fanout items
    /// and loop passes share it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem_root: Option<String>,
    /// Reasoning effort, trimmed: a harness thinking level (`off`, `minimal`, `low`,
    /// `medium`, `high`, `xhigh`, any case), sent as `options.thinking_level`, or a
    /// provider-native string (`max`, `ultra`), sent as
    /// `options.provider_options.<provider>.reasoning_effort`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// The harness `ThinkingLevel` names (harness/src/types/model.rs).
const THINKING_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh"];

impl AgentSpec {
    /// `effort` as a harness thinking level (lowercase); `None` when it is unset or
    /// provider-native.
    pub fn thinking_level(&self) -> Option<&'static str> {
        let effort = self.effort.as_deref()?.trim();
        THINKING_LEVELS
            .iter()
            .copied()
            .find(|level| level.eq_ignore_ascii_case(effort))
    }

    /// The output contract when it is JSON (`{"type":"json","schema"?}`).
    pub fn json_output(&self) -> Option<&Value> {
        self.output
            .as_ref()
            .filter(|output| output.get("type").and_then(Value::as_str) == Some("json"))
    }
}

/// Where a node's input comes from: one source, or an array of `"node:<id>"` refs
/// gathered into one object keyed by each ref without `node:`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum InputFrom {
    /// `"run_input"` (the run's top-level input), `"node:<id>"` (that dependency's
    /// result; a text node's result arrives as a JSON string), `"node:<id>.<path>"`
    /// (one field of that JSON result, `null` when missing), or `"fanout_item"`
    /// (this fanout child's array element; a follower's child gets
    /// `{"fanout_item", "original_item", "index"}`).
    // `"workflow.input"` is accepted as an alias of `"run_input"`.
    One(String),
    /// Several `"node:<id>"` or `"node:<id>.<path>"` sources, each node also listed
    /// in `depends_on`, joined into one object keyed by each ref without `node:`.
    // A fanout dep resolves to its array of child results.
    Many(Vec<String>),
}

impl InputFrom {
    /// True iff this is the single literal source `lit` (e.g. `"fanout_item"`).
    pub fn is_literal(&self, lit: &str) -> bool {
        matches!(self, InputFrom::One(s) if s == lit)
    }

    /// All source strings, whether one or many — for uniform validation.
    pub fn sources(&self) -> &[String] {
        match self {
            InputFrom::One(s) => std::slice::from_ref(s),
            InputFrom::Many(v) => v.as_slice(),
        }
    }
}

impl From<&str> for InputFrom {
    fn from(s: &str) -> Self {
        InputFrom::One(s.to_string())
    }
}

/// What a node receives as its opening message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputSpec {
    /// Source of the input value: a single source or, for a join node, an array of
    /// `"node:<id>"` refs.
    pub from: InputFrom,
    /// Text prepended to the JSON-serialized input as the node's opening message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

impl Default for InputSpec {
    fn default() -> Self {
        Self {
            from: "run_input".into(),
            template: None,
        }
    }
}

/// Per-item parallelism: expand a node into one child per element of an array.
/// A child whose `input.from` is `"fanout_item"` receives its element; any other
/// source gives it `{"input": <the gathered input>, "fanout_item": <its element>}`.
/// A follower (`over` names a fanout node whole) gets one child per child of that
/// node; child i receives `{"fanout_item": <that node's child i result>,
/// "original_item": <the element of the chain's first fanout>, "index": i}`, plus
/// `input` from any other source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FanoutSpec {
    /// `"node:<dep>.<path>"` to an array the dependency's `agent.output` schema declares;
    /// one child runs per element. `"node:<fanout id>"` follows that fanout child by
    /// child. Empty when `items` is set.
    // An undeclared path fails at expansion time naming what the dep DID produce.
    // The group's result is the array of child results, in order.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub over: String,
    /// The array written in the request; when set, it is the array and `over` is
    /// not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Value>>,
}

/// Completion callback: `function_id` is called once on terminal state with
/// `{run_id, status, result, result_error, failed_nodes}`; at-least-once, dedup on `run_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotifySpec {
    /// Function id to call on terminal state, e.g. `"myworker::wf-done"`.
    pub function_id: String,
    /// Queue for durable delivery; defaults to the worker's `"workflow-notify"` queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<String>,
}

// ---------------------------------------------------------------------------
// Run record types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowRunRecord {
    pub run_id: String,
    /// Monotonic dequeue guard
    pub step: u64,
    pub status: RunStatus,
    /// Observed by tick → finalize Cancelled
    #[serde(default)]
    pub abort: bool,
    /// Set by `workflow::pause`: the tick starts no new node until `workflow::resume`.
    #[serde(default)]
    pub paused: bool,
    /// Key into workflow_def/<run_id>
    pub def_ref: String,
    pub input: Value,
    /// Keyed by node_uid
    #[serde(default)]
    pub nodes: BTreeMap<String, NodeCheckpoint>,
    /// Fanout group uid (the node id, or `<id>#it<k>` for loop pass k) → FROZEN
    /// `over` snapshot; N = len. A follower's entry holds one `null` per child:
    /// the elements stay in the first fanout of its chain.
    #[serde(default)]
    pub fanout_src: BTreeMap<String, Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    /// Caller-supplied completion callback (push instead of poll). See `NotifySpec`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifySpec>,
    /// Token and cost ceiling of the run (MOT-6023); `None` runs without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<crate::budget::RunBudget>,
    /// Session that started this run (the chat that called `workflow::start`).
    /// Stamped onto every node session's metadata as `parent_session_id` so the
    /// console nests workflow nodes under their orchestrator. `None` for a
    /// non-agent caller (no session to nest under).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_session_id: Option<String>,
    /// Caller's folder, stamped by the pre-call hook from the caller turn's
    /// `metadata.fs_scope.root`. Every node send carries it as
    /// `options.metadata.fs_scope.root`; `None` leaves node sessions in the
    /// harness default folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_fs_root: Option<String>,
    /// Display title of the run: the request's `title`, else the description
    /// the caller agent gave its `workflow::start` call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The earlier run this one reused finished nodes from (`workflow::start`'s `from_run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_run: Option<String>,
    /// Scoped idempotency key that points at this run; the GC deletes it with the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idem_key: Option<String>,
    /// Usage of every node attempt that ended, added when the worker writes the
    /// attempt's end (settle or refire). A run started before this field existed
    /// reads incomplete.
    #[serde(default)]
    pub usage: Usage,
    /// Why each loop of the definition ended, written by finalize.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loop_ends: Vec<LoopEnd>,
    /// Whether the final results meet the definition's `accept`, written by
    /// finalize; only when the definition has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<Acceptance>,
    /// Profile id → digest of what `directory::agents::get` served it at start;
    /// a profile whose read failed has none. `from_run` compares them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profile_digests: BTreeMap<String, String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Why a loop ended, read on its last materialized pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LoopEnd {
    /// The loop node.
    pub node: String,
    /// Materialized passes, the last one included; 0 when the run ended before
    /// the loop started (`run_ended`).
    pub passes: u32,
    pub reason: LoopEndReason,
    /// Uid of the loop node's newest `done` pass; omitted when none is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_done: Option<String>,
}

/// The first that holds on the last pass: a node of the pass is not `done`
/// (`pass_failed` in a completed run, else `run_ended`); `while` no longer holds,
/// for `quiet_passes` passes in a row (`condition`, the only end that passed);
/// the repeats ran out (`max_repeats`);
/// `stall` fired; else the run-wide node cap (`node_cap`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoopEndReason {
    Condition,
    MaxRepeats,
    Stall,
    NodeCap,
    PassFailed,
    RunEnded,
}

/// The verdict on the definition's `accept`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Acceptance {
    pub state: AcceptanceState,
    /// With `not_accepted` only: each rule that failed, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmet: Vec<String>,
    /// With `subject` and `reviewer`, when both last passes are done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<Reviewed>,
}

/// `accepted`: the run completed, every condition holds, every loop ended on
/// its condition, and a declared reviewer and its subject both ended done.
/// `conditions_met`: the same with no reviewer declared. `not_accepted`: otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcceptanceState {
    Accepted,
    ConditionsMet,
    NotAccepted,
}

/// The passes the last verdict is about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Reviewed {
    /// Uid of the subject's last pass.
    pub subject: String,
    /// Uid of the reviewer's last pass.
    pub reviewer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_session: Option<String>,
    /// 16 hex digits of FNV-1a 64 over the JSON text of the subject's last result.
    pub subject_digest: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeCheckpoint {
    pub state: NodeState,
    /// Deterministic: wf_<run_id>_<node_uid>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The turn we fired; reconcile MUST match this
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// Key into workflow_node_result/<run_id>/<node_uid>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_ref: Option<String>,
    /// Set when a 'completed' turn carried result_error
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_at: Option<i64>,
    #[serde(default)]
    pub retries: u32,
    /// Corrections reconcile sent into this attempt's session after a JSON
    /// node's settled answer did not parse or match its schema.
    #[serde(default)]
    pub corrections: u32,
    /// The node delivered its result with `workflow-result::submit` in this
    /// attempt; the value is stored as the node's result.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submitted: bool,
    /// Settled Done at start with the result of the same node of `from_run`; it
    /// never ran in this run and adds no usage.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reused: bool,
    /// First failed `harness::send` of this attempt; the send is retried until
    /// the node's timeout has passed since then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_failed_at: Option<i64>,
    /// When this attempt's latest `harness::send` went out; a probe that adopts
    /// its session counts the node's timeout from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<i64>,
    /// When the node reached Done, Failed, Cancelled or Skipped (stamped on the next write).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    /// Transient-failure continues sent for this node uid, over all its attempts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transient_retries: u32,
    /// Epoch ms the continue of a read-only node's transient failure is due; the
    /// node stays Running and is not polled until it is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<i64>,
    /// Earliest `pending_at` of a call approval-gate holds on this attempt's
    /// session (or a direct sub-agent's), set by the sweep; the timeout does not
    /// run while it is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_since: Option<i64>,
    /// Ms of this attempt spent in holds that ended; added to its `timeout_ms`.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub held_ms: u64,
    /// When `held_ms` last took a hold's time: a hold seen again after a failed
    /// read counts from here, not from its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_credited_at: Option<i64>,
    /// Skipped by `workflow::skip`, not by its `when`: `from_run` (MOT-6013) reruns it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_skip: bool,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

impl NodeCheckpoint {
    /// Running, or Pending with a reserved session (a send may have reached the harness).
    pub fn is_live(&self) -> bool {
        self.state == NodeState::Running
            || (self.state == NodeState::Pending && self.session_id.is_some())
    }

    /// This attempt's send reached the harness, or went out and failed without a
    /// refusal (a timed-out send may still have been taken), so its session may
    /// hold usage. A node deferred before its send, or refused, made none.
    // shortcut: a send the harness took right before a crash (or a failed put_run)
    // leaves a bare reservation, read here as not sent; the next tick's probe
    // adopts it, but a stop before that probe drops its usage. Save send evidence
    // before dispatch if that window matters.
    pub fn was_sent(&self) -> bool {
        self.pending_at.is_some()
            || (self.sent_at.is_some()
                && !self
                    .result_error
                    .as_deref()
                    .is_some_and(crate::timeout::is_permanent_send_error))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn fanout_spec_reads_old_over_and_round_trips_items() {
        let old: FanoutSpec = serde_json::from_value(json!({"over": "node:a.items"})).unwrap();
        assert_eq!(old.over, "node:a.items");
        assert_eq!(old.items, None);
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            json!({"over": "node:a.items"})
        );

        let items: FanoutSpec = serde_json::from_value(json!({"items": [1, 2]})).unwrap();
        assert!(items.over.is_empty());
        assert_eq!(items.items, Some(vec![json!(1), json!(2)]));
        assert_eq!(
            serde_json::to_value(&items).unwrap(),
            json!({"items": [1, 2]})
        );
    }

    #[test]
    fn run_status_is_terminal() {
        assert!(RunStatus::Completed.is_terminal());
        assert!(RunStatus::Failed.is_terminal());
        assert!(RunStatus::Cancelled.is_terminal());
        assert!(!RunStatus::Running.is_terminal());
        assert!(!RunStatus::AwaitingNodes.is_terminal());
    }

    #[test]
    fn usage_sums_reported_counters_and_stays_complete_only_while_every_part_is() {
        let read = |v: Value| Usage::from_metrics(&v);
        let first = read(
            json!({"complete": true, "input_tokens": 10, "output_tokens": null,
                                "reasoning_tokens": 3, "cost_usd": 0.25, "turns": 2}),
        );
        assert!(first.complete);
        assert_eq!(first.output_tokens, None);
        let mut total = Usage {
            complete: true,
            ..Default::default()
        };
        total.add(&first);
        total.add(&read(json!({"complete": true, "input_tokens": 5,
                                "output_tokens": 7, "cost_usd": 0.5})));
        assert_eq!(
            total,
            Usage {
                input_tokens: Some(15),
                output_tokens: Some(7),
                cache_read_tokens: None,
                cache_write_tokens: None,
                reasoning_tokens: Some(3),
                cost_usd: Some(0.75),
                complete: true,
            }
        );
        // A partial read, a generation without usage, or no read at all.
        for part in [
            read(json!({"complete": false, "input_tokens": 1})),
            read(json!({"complete": true, "unreported_generations": 1})),
            Usage::default(),
        ] {
            let mut t = total.clone();
            t.add(&part);
            assert!(!t.complete, "{part:?}");
        }
    }

    #[test]
    fn record_round_trips_through_json() {
        let record = WorkflowRunRecord {
            run_id: "run_abc123".to_string(),
            step: 3,
            status: RunStatus::AwaitingNodes,
            abort: false,
            paused: false,
            def_ref: "run_abc123".to_string(),
            input: json!({"topic": "test"}),
            nodes: {
                let mut m = BTreeMap::new();
                m.insert(
                    "plan".to_string(),
                    NodeCheckpoint {
                        state: NodeState::Done,
                        session_id: Some("wf_run_abc123_plan".to_string()),
                        turn_id: Some("turn_xyz".to_string()),
                        result_ref: Some("run_abc123/plan".to_string()),
                        reused: true,
                        ..Default::default()
                    },
                );
                m
            },
            fanout_src: BTreeMap::new(),
            result: None,
            result_error: None,
            notify: None,
            budget: None,
            caller_session_id: None,
            caller_fs_root: Some("/home/u/proj".to_string()),
            title: None,
            from_run: Some("r_src".to_string()),
            idem_key: None,
            usage: Default::default(),
            loop_ends: vec![LoopEnd {
                node: "plan".into(),
                passes: 2,
                reason: LoopEndReason::MaxRepeats,
                last_done: Some("plan#it1".into()),
            }],
            acceptance: Some(Acceptance {
                state: AcceptanceState::NotAccepted,
                unmet: vec!["loop plan ended at max_repeats".into()],
                reviewed: None,
            }),
            profile_digests: BTreeMap::from([("worker".into(), "0123456789abcdef".into())]),
            created_at: 1_700_000_000,
            updated_at: 1_700_000_001,
        };

        let json_str = serde_json::to_string(&record).expect("serialize");
        let decoded: WorkflowRunRecord = serde_json::from_str(&json_str).expect("deserialize");
        assert_eq!(record, decoded);
    }

    #[test]
    fn defaults_fill_in_for_a_minimal_record() {
        let v: Value = json!({
            "run_id": "run_min",
            "step": 0,
            "status": "running",
            "def_ref": "run_min",
            "input": {},
            "created_at": 1_700_000_000_i64,
            "updated_at": 1_700_000_000_i64
        });

        let record: WorkflowRunRecord = serde_json::from_value(v).expect("deserialize minimal");

        assert!(!record.abort, "abort should default to false");
        assert!(
            !record.paused,
            "a run stored before pause existed is not paused"
        );
        assert!(record.nodes.is_empty(), "nodes should default to empty");
        assert!(
            record.fanout_src.is_empty(),
            "fanout_src should default to empty"
        );
        assert!(record.result.is_none(), "result should default to None");
        assert!(
            record.result_error.is_none(),
            "result_error should default to None"
        );
        assert!(
            record.caller_fs_root.is_none(),
            "caller_fs_root should default to None"
        );
        // A run stored before MOT-6023 has no ceiling, and is written back without one.
        assert_eq!(record.budget, None);
        assert!(
            serde_json::to_value(&record)
                .unwrap()
                .get("budget")
                .is_none()
        );
    }

    #[test]
    fn old_definition_json_still_deserializes() {
        let def: WorkflowDef = serde_json::from_value(json!({
            "nodes": {"a": {"agent": {"model": "m"}, "input": {"from": "run_input"}}},
            "output": {"from": "node:a"}
        }))
        .expect("deserialize old definition");
        assert_eq!(def.max_concurrency, None);
        assert_eq!(def.nodes["a"].timeout_ms, None);
        assert_eq!(def.nodes["a"].retries, None);
        assert_eq!(def.nodes["a"].loop_spec, None);
        assert!(!def.nodes["a"].read_only);
        let out = serde_json::to_value(&def).unwrap();
        assert!(out["nodes"]["a"].get("loop").is_none(), "{out}");
        assert!(out["nodes"]["a"].get("read_only").is_none(), "{out}");
    }

    #[test]
    fn loop_spec_round_trips_and_rejects_unknown_keys() {
        let node = json!({
            "agent": {"model": "m"},
            "input": {"from": "node:w"},
            "loop": {"body": ["w"], "while": {"field": "verdict", "equals": "reject"}, "max_repeats": 2}
        });
        let def: NodeDef = serde_json::from_value(node.clone()).expect("deserialize loop");
        let spec = def.loop_spec.as_ref().expect("loop parsed");
        assert_eq!(spec.body, vec!["w".to_string()]);
        assert_eq!(spec.cond.field, "verdict");
        assert_eq!(spec.cond.equals.as_deref(), Some("reject"));
        assert_eq!(spec.max_repeats, 2);
        assert_eq!(spec.stall, None);
        let out = serde_json::to_value(&def).unwrap();
        assert_eq!(
            out["loop"], node["loop"],
            "an existing loop stores as it was"
        );

        let operators = json!({"while": {"field": "errors", "gt": 0.5}, "max_repeats": 20,
            "stall": {"field": "errors", "passes": 2}});
        let spec: LoopSpec = serde_json::from_value(operators.clone()).unwrap();
        assert_eq!(spec.cond.gt, serde_json::Number::from_f64(0.5));
        assert_eq!(
            serde_json::to_value(&spec).unwrap()["while"],
            operators["while"]
        );
        assert_eq!(
            serde_json::to_value(&spec).unwrap()["stall"],
            operators["stall"]
        );

        let body_default: LoopSpec = serde_json::from_value(
            json!({"while": {"field": "v", "equals": "x"}, "max_repeats": 1}),
        )
        .unwrap();
        assert!(body_default.body.is_empty());

        for bad in [
            json!({"while": {"field": "v", "equals": "x"}, "max_repeats": 1, "until": 1}),
            json!({"while": {"field": "v", "equals": "x", "not": true}, "max_repeats": 1}),
            json!({"while": {"field": "v", "is": "yes"}, "max_repeats": 1}),
            json!({"while": {"field": "v", "is": true}, "max_repeats": 1,
                   "stall": {"field": "n", "passes": 1, "by": 1}}),
        ] {
            assert!(
                serde_json::from_value::<LoopSpec>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn old_checkpoint_with_pending_timeout_ms_deserializes() {
        let cp: NodeCheckpoint = serde_json::from_value(json!({
            "state": "running",
            "session_id": "wf_r_a",
            "pending_at": 5,
            "pending_timeout_ms": 60_000,
            "retries": 1
        }))
        .expect("deserialize old checkpoint");
        assert_eq!(cp.state, NodeState::Running);
        assert_eq!(cp.retries, 1);
        assert_eq!((cp.transient_retries, cp.retry_at), (0, None));
        let out = serde_json::to_value(&cp).unwrap();
        assert!(!cp.reused);
        for gone in [
            "pending_timeout_ms",
            "transient_retries",
            "retry_at",
            "reused",
            "manual_skip",
        ] {
            assert!(out.get(gone).is_none(), "{out}");
        }
    }

    #[test]
    fn definition_with_node_options_round_trips() {
        let v = json!({
            "version": 1,
            "nodes": {"a": {
                "agent": {"model": "m"},
                "input": {"from": "run_input"},
                "depends_on": [],
                "timeout_ms": 120_000,
                "retries": 0,
                "read_only": true
            }},
            "output": {"from": "node:a"},
            "max_concurrency": 3
        });
        let def: WorkflowDef = serde_json::from_value(v.clone()).expect("deserialize");
        assert_eq!(def.max_concurrency, Some(3));
        assert_eq!(def.nodes["a"].timeout_ms, Some(120_000));
        assert_eq!(def.nodes["a"].retries, Some(0));
        assert!(def.nodes["a"].read_only);
        assert_eq!(serde_json::to_value(&def).unwrap(), v);
    }

    #[test]
    fn run_status_serializes_snake_case() {
        let awaiting = serde_json::to_value(RunStatus::AwaitingNodes).expect("serialize");
        assert_eq!(awaiting, json!("awaiting_nodes"));

        let done = serde_json::to_value(NodeState::Done).expect("serialize");
        assert_eq!(done, json!("done"));
    }
}
