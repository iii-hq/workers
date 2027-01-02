//! The fail-closed dispatch policy and the invocation-schema surface
//! (harness.md § Functions). The allow/deny globs are structural and final —
//! hooks run only after they pass.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use globset::{Glob, GlobSet, GlobSetBuilder};
use iii_renamed_functions::{all_that_go_by_another, goes_by, other_name};
use serde_json::{Value, json};

use crate::types::content::ContentBlock;
use crate::types::message::AssistantMessage;
use crate::types::model::AgentFunction;
use crate::types::turn::{ExposeMode, FunctionPolicy, ResponseLanguage};

/// The single generic invocation surface name (default exposure).
pub const AGENT_CALL_NAME: &str = "agent_call";
/// The name transcripts written before 0.26 give the same wrapper. Readers of
/// stored assistant messages accept it.
const STORED_AGENT_CALL_NAME: &str = "agent_trigger";

/// Whether `name` is the generic invocation wrapper, under its current name or
/// the one stored transcripts carry.
pub fn is_agent_call_name(name: &str) -> bool {
    name == AGENT_CALL_NAME || name == STORED_AGENT_CALL_NAME
}

/// The synthetic output-contract surface name (harness-consumed, never
/// dispatched).
pub const SUBMIT_RESULT_NAME: &str = "submit_result";

/// The orchestration surface a spawned child loses by default (the leaf
/// capability wall). `subagent::child_functions` appends these deny globs
/// unless the spawn passed `options.orchestrator: true`; denies union through
/// [`subset_policy`], so a leaf's own children stay leaves
/// whatever they request. Enforcement is the ordinary dispatch gates — the
/// same fail-closed globs every call already passes through.
///
/// `harness::observe` is deliberately NOT here. Walling it off left a leaf
/// with no way to wait at all: it could not park on its own background job or
/// its own compose operation, so an obedient child polled, and a resourceful
/// one ran `shell::exec sleep` (MOT-4766 — 9 denied observe calls and 176s
/// of sleeping in one measured run). Observing for your own session is the
/// leaf's own work, not the control plane. The control-plane half of that
/// function — an observer that mechanically calls some OTHER function — stays
/// refused for leaves, by shape, in
/// `functions::observe::reject_leaf_control_plane`. Removal stays walled off
/// because it can reach another session's observers, and so does the
/// engine's observer surface; a leaf's observer is required to be
/// self-limiting instead.
pub const CONTROL_PLANE_DENY: [&str; 4] = [
    "harness::spawn",
    "harness::send",
    "harness::unobserve",
    "engine::observers::*",
];

/// Whether a session is a leaf — spawned to perform an assignment, rather than
/// running the control plane.
///
/// BOTH halves are load-bearing. Lineage alone would catch an
/// `options.orchestrator: true` child, which keeps the control plane on
/// purpose. The spawn wall alone was worse: an earlier version of this read
/// only the policy, so ANY session whose allow-list simply never mentions
/// `harness::spawn` — a root under a narrow policy, which is every harness
/// integration scenario — was treated as a leaf and had its bindings refused.
/// INT-016 caught it.
pub fn is_leaf(policy: &CompiledPolicy, has_parent: bool) -> bool {
    has_parent && !policy.offers(crate::functions::SPAWN_ID)
}

/// The contract-discovery pair every spawned child keeps callable. The
/// sub-agent contract mandates a `functions::list`/`::info` round before the
/// first call, so a narrowed allow-list that omits the pair starves the child
/// into `FAILED: ... denied by policy` — a live courier died exactly that way
/// while its siblings, which skipped mandatory discovery, succeeded.
/// `subagent::child_functions` unions these into any NON-EMPTY child
/// allow-list; an empty allow (dispatch disabled) stays empty and an explicit
/// deny still wins.
pub const CHILD_DISCOVERY_ALLOW: [&str; 2] = ["engine::functions::list", "engine::functions::info"];

/// The skill-fetch function every spawned child keeps callable. `skills::
/// effective_view` removes the whole `<available_skills>` index from a turn
/// whose policy cannot call `directory::skills::get`, so a child narrowed to
/// its work functions silently ran with zero skill tokens while its parent had
/// the full catalog (Linkly e2e, MOT-4718: both Ch. 1 children guessed the
/// wrong `registerFunction` overload the parent's skill spelled out). Unioned
/// into any NON-EMPTY child allow-list like [`CHILD_DISCOVERY_ALLOW`], and
/// like it a dispatch-level grant only: the child calls it by id, it never
/// joins the child's native toolset.
pub const CHILD_SKILLS_ALLOW: [&str; 1] = ["directory::skills::get"];

/// The adapter a Compose-managed engine binds when `engine.sandbox.adapter`
/// names no other.
const DEFAULT_SANDBOX_ADAPTER: &str = "sandbox-libkrun";

/// Every adapter the engine's sandbox router has reported, the only source no
/// worker can write to. Never forgotten: a harness outlives an engine restart
/// that rebinds the router, and the old adapter may still be connected.
// shortcut: a custom adapter's ids pass a router deny until a read of the router
// succeeds (rbac or a stalled engine can fail it), read at dispatch if that window
// ever matters.
static LEARNED_SANDBOX_ADAPTERS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn learn_sandbox_adapter(adapter: Option<String>) {
    LEARNED_SANDBOX_ADAPTERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(adapter);
}

/// The other ids of the operation `function_id` names: a sandbox operation
/// answers as the router's `sandbox::<op>` and as the adapter's `<adapter>::<op>`.
/// Which adapter the router forwards to is not known here, so a router id
/// aliases every known adapter. Empty for any other function.
pub(crate) fn sandbox_op_aliases(function_id: &str) -> Vec<String> {
    let Some((prefix, op)) = function_id.split_once("::") else {
        return Vec::new();
    };
    let learned = LEARNED_SANDBOX_ADAPTERS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if prefix == "sandbox" {
        std::iter::once(DEFAULT_SANDBOX_ADAPTER)
            .chain(learned.iter().map(String::as_str))
            .map(|adapter| format!("{adapter}::{op}"))
            .collect()
    } else if prefix == DEFAULT_SANDBOX_ADAPTER || learned.contains(prefix) {
        vec![format!("sandbox::{op}")]
    } else {
        Vec::new()
    }
}

/// The other ids a function answers under: those of a sandbox operation, and
/// the one of a renamed function.
pub(crate) fn other_ids(function_id: &str) -> Vec<String> {
    let mut ids = sandbox_op_aliases(function_id);
    ids.extend(other_name(function_id));
    ids
}

/// How a call to `function_id` in `namespace` was spelled before machines were
/// namespaces: `<namespace>::<id>`, and `peer::<namespace>::<id>` unless the
/// namespace is `hub`. A renamed function was spelled so under either name.
/// Empty in the id's implicit namespace.
// Before machines were namespaces a call to another machine carried the machine in its id:
// `laptop::shell::exec` on the hub, `hub::…` and `peer::laptop::…` on a machine. A deny or a
// hook filter written for that id must not stop matching in silence.
// shortcut: reads any other namespace as a possible old prefix, so a deny such as `shell::*` also
// denies every call in a namespace called `shell`; delete with the prefix strips, one release
// after the mesh release (follow-up ticket).
pub(crate) fn old_mesh_spellings(namespace: &str, function_id: &str) -> Vec<String> {
    if namespace == crate::clients::engine::resolve_namespace(function_id, None) {
        return Vec::new();
    }
    let other = other_name(function_id);
    let mut spellings = Vec::new();
    for id in [Some(function_id), other.as_deref()].into_iter().flatten() {
        spellings.push(format!("{namespace}::{id}"));
        // On a machine the hub was `hub::<id>`, never `peer::hub::<id>`.
        if namespace != "hub" {
            spellings.push(format!("peer::{namespace}::{id}"));
        }
    }
    spellings
}

/// What a list that takes away may call `function_id` instead.
fn aliases(namespace: &str, function_id: &str) -> impl Iterator<Item = String> {
    let others = other_ids(function_id).into_iter();
    others.chain(old_mesh_spellings(namespace, function_id))
}

/// Splits a policy pattern into its engine namespace and id parts:
/// `laptop/shell::*` → `(Some("laptop"), "shell::*")`. Only a non-empty prefix
/// without `:` counts, so an id that holds a `/` (`api::get/x`) stays whole.
/// Same rule as approval-gate's.
pub fn split_namespace_pattern(pattern: &str) -> (Option<&str>, &str) {
    match pattern.split_once('/') {
        Some((namespace, id)) if !namespace.is_empty() && !namespace.contains(':') => {
            (Some(namespace), id)
        }
        _ => (None, pattern),
    }
}

/// What a policy says of one call ([`FunctionPolicy`]'s order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Run,
    /// The person says yes first. `each`: at every call, whatever they
    /// always allowed.
    Ask {
        each: bool,
    },
    Refuse,
}

impl Verdict {
    /// How much it lets a call do.
    fn freedom(self) -> u8 {
        match self {
            Self::Refuse => 0,
            Self::Ask { each: true } => 1,
            Self::Ask { each: false } => 2,
            Self::Run => 3,
        }
    }
}

/// One list of a policy, compiled, with the namespace qualifier of each glob
/// by its index in the set.
#[derive(Clone, Default)]
struct Globs {
    set: GlobSet,
    qualifiers: Vec<Option<String>>,
}

impl Globs {
    fn build(patterns: &[String]) -> Option<Self> {
        let (set, qualifiers) = build_set(patterns)?;
        Some(Self { set, qualifiers })
    }

    fn is_empty(&self) -> bool {
        self.qualifiers.is_empty()
    }

    /// Whether a glob matches `id`, its namespace qualifier (if any) naming
    /// `namespace`.
    fn hit(&self, namespace: &str, id: &str) -> bool {
        self.matching(namespace, id).next().is_some()
    }

    /// The globs of [`Self::hit`].
    fn matching(&self, namespace: &str, id: &str) -> impl Iterator<Item = usize> {
        self.set.matches(id).into_iter().filter(move |i| {
            self.qualifiers[*i]
                .as_deref()
                .is_none_or(|ns| ns == namespace)
        })
    }

    /// Whether a glob here matches `id`, under any spelling, and not `other`.
    fn singles_out(&self, namespace: &str, id: &str, other: &str) -> bool {
        let all = |id: &str| -> BTreeSet<usize> {
            let spellings = std::iter::once(id.to_string()).chain(aliases(namespace, id));
            let globs = spellings.map(|id| self.matching(namespace, &id).collect::<Vec<_>>());
            globs.flatten().collect()
        };
        !all(id).is_subset(&all(other))
    }

    /// [`Self::hit`], under any alias spelling of `id` too: for the lists that
    /// take away.
    fn names(&self, namespace: &str, id: &str) -> bool {
        // Only these cross over: an allow on `sandbox::*` grants no adapter id.
        self.hit(namespace, id) || aliases(namespace, id).any(|alias| self.hit(namespace, &alias))
    }

    /// These globs intersected with exact function ids, keeping namespace
    /// qualifiers.
    fn restrict(&self, function_ids: &[String]) -> Vec<String> {
        function_ids
            .iter()
            .flat_map(|id| {
                self.set.matches(id).into_iter().map(move |index| {
                    match self.qualifiers[index].as_deref() {
                        Some(namespace) => format!("{namespace}/{id}"),
                        None => id.clone(),
                    }
                })
            })
            .collect()
    }
}

/// A compiled policy. Fail-closed: a call runs only when it matches an
/// `allow` glob, no `deny` glob and no `ask_each` glob; a policy that reaches
/// nothing denies everything. A `<namespace>/<glob>` pattern holds only in
/// that namespace; a bare glob holds in every namespace.
#[derive(Clone, Default)]
pub struct CompiledPolicy {
    allow: Globs,
    ask: Globs,
    ask_each: Globs,
    deny: Globs,
    asks: bool,
}

impl CompiledPolicy {
    pub fn from(policy: Option<&FunctionPolicy>) -> Self {
        policy.and_then(Self::build).unwrap_or_default()
    }

    fn build(policy: &FunctionPolicy) -> Option<Self> {
        Some(Self {
            allow: Globs::build(&policy.allow)?,
            ask: Globs::build(policy.asked())?,
            ask_each: Globs::build(&policy.ask_each)?,
            deny: Globs::build(&policy.deny)?,
            asks: policy.asks(),
        })
    }

    /// [`FunctionPolicy::asks`].
    pub fn asks(&self) -> bool {
        self.asks
    }

    /// Keep of the `allow` and `ask` globs only these exact function ids. The
    /// caller retains the lists that take away unchanged.
    pub(crate) fn restrict(&self, policy: &mut FunctionPolicy, function_ids: &[String]) {
        policy.allow = self.allow.restrict(function_ids);
        if let Some(ask) = &mut policy.ask {
            *ask = self.ask.restrict(function_ids);
        }
    }

    /// The namespaces that its globs name.
    fn namespaces(&self) -> impl Iterator<Item = &str> {
        let lists = [&self.allow, &self.ask, &self.ask_each, &self.deny];
        let named = lists.into_iter().flat_map(|list| &list.qualifiers);
        named.filter_map(Option::as_deref)
    }

    /// Whether the policy reaches no function at all.
    fn reaches_nothing(&self) -> bool {
        self.allow.is_empty() && self.ask.is_empty()
    }

    /// The function whose verdict a call to `function_id` goes by
    /// ([`iii_renamed_functions::goes_by`]), unless a glob of these lists is
    /// about `function_id` alone.
    fn goes_by(&self, namespace: &str, function_id: &str) -> Option<&'static str> {
        let other = goes_by(function_id)?;
        let lists = [&self.allow, &self.ask, &self.ask_each, &self.deny];
        let mut lists = lists.into_iter();
        let alone = lists.any(|list| list.singles_out(namespace, function_id, other));
        (!alone).then_some(other)
    }

    /// Whether a call to `function_id` in `namespace` runs, asks or is refused.
    pub fn verdict(&self, namespace: &str, function_id: &str) -> Verdict {
        // A deny wins here over every other list, and two policies put together
        // have the lists of both: who names a call doesn't free it of a deny of
        // the function that it goes by.
        if self.denies_in(namespace, function_id) {
            return Verdict::Refuse;
        }
        match self.goes_by(namespace, function_id) {
            None => self.says(namespace, function_id),
            Some(other) if self.says(namespace, other) == Verdict::Refuse => Verdict::Refuse,
            // What the other did is there because it ran: nobody is asked again.
            Some(_) => Verdict::Run,
        }
    }

    /// What the lists say of `function_id` by its own name.
    fn says(&self, namespace: &str, function_id: &str) -> Verdict {
        let runs = self.allow.hit(namespace, function_id);
        if self.deny.names(namespace, function_id)
            || !(runs || self.ask.hit(namespace, function_id))
        {
            Verdict::Refuse
        } else if self.ask_each.names(namespace, function_id) {
            Verdict::Ask { each: true }
        } else if runs {
            Verdict::Run
        } else {
            Verdict::Ask { each: false }
        }
    }

    /// Whether a call to `function_id` in its implicit namespace runs with
    /// nobody asked (fail-closed).
    pub fn allows(&self, function_id: &str) -> bool {
        self.allows_in(
            &crate::clients::engine::resolve_namespace(function_id, None),
            function_id,
        )
    }

    /// Whether a call to `function_id` in `namespace` runs with nobody asked
    /// (fail-closed).
    pub fn allows_in(&self, namespace: &str, function_id: &str) -> bool {
        self.verdict(namespace, function_id) == Verdict::Run
    }

    /// Whether the agent may call `function_id` in its implicit namespace,
    /// even if the person has to say yes to the call: what it is shown and
    /// what passes the structural gate. The dispatch asks
    /// ([`crate::limits`]).
    pub fn offers(&self, function_id: &str) -> bool {
        self.offers_in(
            &crate::clients::engine::resolve_namespace(function_id, None),
            function_id,
        )
    }

    /// [`Self::offers`], in `namespace`.
    pub fn offers_in(&self, namespace: &str, function_id: &str) -> bool {
        self.verdict(namespace, function_id) != Verdict::Refuse
    }

    /// Whether a deny glob names `function_id` in `namespace`, whatever the
    /// other lists say.
    pub(crate) fn denies_in(&self, namespace: &str, function_id: &str) -> bool {
        let other = goes_by(function_id);
        self.deny.names(namespace, function_id)
            || other.is_some_and(|other| self.deny.names(namespace, other))
    }

    /// Whether a harness-owned tool is offered and answered: the turn may call
    /// something and no deny glob names the tool. The other lists are not
    /// consulted.
    pub fn permits_own(&self, function_id: &str) -> bool {
        !self.reaches_nothing()
            && !self.deny.names(
                &crate::clients::engine::resolve_namespace(function_id, None),
                function_id,
            )
    }
}

/// Subset a child's requested policy against the parent's (harness.md §
/// Sub-agents: narrow, never escalate). The child's allow is the requested
/// globs kept only where the parent's allow covers them (or the parent's allow
/// inherited when the child requests none); deny is the union; a `None` parent
/// policy yields `None` (deny all) so an un-empowered parent can't empower a
/// child. Under a parent that asks, the child runs nothing the parent asks
/// for: the two are met as [`clamp_to`] meets them.
pub fn subset_policy(
    parent: Option<&FunctionPolicy>,
    requested: Option<&FunctionPolicy>,
) -> Option<FunctionPolicy> {
    let parent = parent?;
    if parent.asks() || requested.is_some_and(FunctionPolicy::asks) {
        let mut child = requested.cloned().unwrap_or_else(|| parent.clone());
        if child.reach().is_empty() {
            child.allow = parent.allow.clone();
            child.ask = parent.ask.clone().or(child.ask);
        }
        // The person said it of this conversation's harness, not of the one that
        // an agent picks.
        child.unheld = false;
        let mut child = Some(child);
        keep_within(&mut child, Some(parent));
        return child;
    }
    let allow = match requested {
        Some(r) if !r.allow.is_empty() => r
            .allow
            .iter()
            .filter(|g| glob_covered(g, &parent.allow))
            .cloned()
            .collect(),
        _ => parent.allow.clone(),
    };
    let mut deny = parent.deny.clone();
    if let Some(r) = requested {
        deny.extend(r.deny.iter().cloned());
    }
    let expose = requested.map(|r| r.expose).unwrap_or(parent.expose);
    Some(FunctionPolicy {
        allow,
        deny,
        expose,
        ..Default::default()
    })
}

/// Narrow `functions` to an agent profile's enforced policy (`functions_policy`):
/// the allow-list keeps each glob one side covers on the other (by
/// [`glob_covered`], so a pair where neither covers the other contributes
/// nothing), and the deny and `ask_each` lists union — they win at dispatch. A
/// glob that one side runs and the other asks for is asked for. Never grants:
/// `None` (deny all) stays `None`, an empty allow stays empty, and `expose`
/// stays the send's, and a send policy whose globs do not compile is left as
/// is, so it still denies every call. Idempotent, so re-applying it on a later
/// send is safe. Unlike [`subset_policy`], a wide send (`allow: ["*"]`) against
/// a narrow ceiling yields the ceiling's globs instead of an empty allow.
pub fn clamp_to(functions: &mut Option<FunctionPolicy>, ceiling: &FunctionPolicy) {
    let Some(p) = functions.as_mut().filter(|p| compiles(p)) else {
        return;
    };
    let sides = [&*p, ceiling].map(|side| CompiledPolicy::from(Some(side)));
    let allow = meet(&p.allow, &ceiling.allow);
    if p.asks() || ceiling.asks() {
        let mut ask = meet(p.asked(), &ceiling.reach());
        add_missing(&mut ask, &meet(&p.allow, ceiling.asked()));
        // What runs is asked by nobody: the lists say it once.
        ask.retain(|g| !glob_covered(g, &allow));
        p.ask = Some(ask);
    }
    p.allow = allow;
    add_missing(&mut p.ask_each, &ceiling.ask_each);
    add_missing(&mut p.deny, &ceiling.deny);
    hold_by_name(p, &sides);
}

/// As two policies are put together, a glob that is about a function alone which goes by
/// another ([`goes_by`]) may be left out: the other side doesn't have it, or `allow`
/// covers it. The function would then go by the other again. So it is named where
/// `joined` lets it do more than one of `sides` does, or refuses it and each of them
/// asks at least.
fn hold_by_name(joined: &mut FunctionPolicy, sides: &[CompiledPolicy]) {
    let named = sides.iter().flat_map(CompiledPolicy::namespaces);
    // First where no glob names the namespace: what is said there holds in all.
    let namespaces: BTreeSet<&str> = std::iter::once("").chain(named).collect();
    for id in all_that_go_by_another() {
        for namespace in &namespaces {
            let said = sides.iter().map(|side| side.verdict(namespace, id));
            let most = said.min_by_key(|said| said.freedom());
            let most = most.unwrap_or(Verdict::Refuse);
            let is = CompiledPolicy::from(Some(joined)).verdict(namespace, id);
            let more = is.freedom() > most.freedom();
            // Its name is left in `ask_each`, which grants nothing by itself.
            let lost = is == Verdict::Refuse && matches!(most, Verdict::Ask { .. });
            if !more && !lost {
                continue;
            }
            let own = match *namespace {
                "" => id.to_string(),
                namespace => format!("{namespace}/{id}"),
            };
            // `ask_each` has the globs of all of `sides`: one that fits it holds again.
            let list = match most {
                Verdict::Refuse => &mut joined.deny,
                _ => joined.ask.get_or_insert_default(),
            };
            add_missing(list, &[own]);
        }
    }
}

/// The globs of each side that the other covers.
fn meet(a: &[String], b: &[String]) -> Vec<String> {
    let mut both: Vec<String> = a.iter().filter(|g| glob_covered(g, b)).cloned().collect();
    let theirs: Vec<String> = b.iter().filter(|g| glob_covered(g, a)).cloned().collect();
    add_missing(&mut both, &theirs);
    both
}

fn add_missing(globs: &mut Vec<String>, more: &[String]) {
    for g in more {
        if !globs.contains(g) {
            globs.push(g.clone());
        }
    }
}

/// Keep `functions` within what the session's `prior` turn could call: each
/// side's globs that the other covers, and both deny lists. A prior turn that
/// could call nothing (no policy, or one that does not compile) leaves nothing.
pub fn keep_within(functions: &mut Option<FunctionPolicy>, prior: Option<&FunctionPolicy>) {
    match prior.filter(|p| compiles(p)) {
        Some(prior) => clamp_to(functions, prior),
        None => *functions = None,
    }
}

/// Whether every glob of `p` compiles — [`CompiledPolicy::from`] otherwise
/// falls back to deny-all without saying so.
pub(crate) fn compiles(p: &FunctionPolicy) -> bool {
    CompiledPolicy::build(p).is_some()
}

/// Is a child allow glob covered by the parent's allow set? Conservative: a
/// parent without a namespace covers the child in any namespace, a qualified
/// parent only in the same one; then an exact match, a parent `*`, or a parent
/// `<prefix>::*` covering the child's id.
/// Also used by `subagent::child_functions` to skip redundant (or dead — an
/// exotic deny glob it cannot see stays authoritative at dispatch) discovery
/// entries before unioning [`CHILD_DISCOVERY_ALLOW`].
pub(crate) fn glob_covered(child: &str, parent_globs: &[String]) -> bool {
    let (child_ns, child) = split_namespace_pattern(child);
    parent_globs.iter().any(|p| {
        let (ns, p) = split_namespace_pattern(p);
        (ns.is_none() || ns == child_ns)
            && (p == child
                || p == "*"
                || (p.ends_with("::*") && child.starts_with(&p[..p.len() - 1])))
    })
}

/// The globs of `patterns`' id parts, with each one's namespace qualifier at
/// its index in the set.
fn build_set(patterns: &[String]) -> Option<(GlobSet, Vec<Option<String>>)> {
    let mut builder = GlobSetBuilder::new();
    let mut qualifiers = Vec::with_capacity(patterns.len());
    for p in patterns {
        let (namespace, id) = split_namespace_pattern(p);
        // An empty qualifier (`/shell::exec`) stays in the id and matches no call.
        let bad_qualifier = match namespace {
            None if p.starts_with('/') => Some(""),
            ns => ns.filter(|ns| ns.contains(['*', '?', '[', '{'])),
        };
        if let Some(ns) = bad_qualifier {
            tracing::warn!(
                pattern = %p,
                "rejecting policy: namespace qualifier must be a plain namespace, got {ns:?}; a bare pattern already matches every namespace"
            );
            return None;
        }
        // A doubled `/` (`laptop//shell::exec`) leaves a leading `/` in the id, which matches no call.
        if namespace.is_some() && (id.is_empty() || id.starts_with('/')) {
            tracing::warn!(
                pattern = %p,
                "rejecting policy: pattern {p} must name a function id right after the namespace qualifier"
            );
            return None;
        }
        // A deny in the old form would silently match nothing.
        if id.starts_with("hub::") || id.starts_with("peer::") {
            tracing::warn!(
                pattern = %p,
                "rejecting policy: `{id}` uses a mesh id prefix that no longer exists. A mesh function keeps its id and lives in the namespace of its machine: write `<namespace>/<function id>`. `peer::laptop::shell::exec` becomes `laptop/shell::exec`, `hub::shell::exec` becomes `hub/shell::exec`, and `peer::*` becomes one rule per machine, such as `laptop/*`"
            );
            return None;
        }
        qualifiers.push(namespace.map(str::to_string));
        let glob = match Glob::new(id) {
            Ok(glob) => glob,
            Err(error) => {
                tracing::warn!(pattern = %p, error = %error, "rejecting policy with invalid function glob");
                return None;
            }
        };
        builder.add(glob);
    }
    match builder.build() {
        Ok(set) => Some((set, qualifiers)),
        Err(error) => {
            tracing::warn!(error = %error, "rejecting policy whose function globs did not compile");
            None
        }
    }
}

/// The single `agent_call` schema attached by default — the model calls
/// any allowed function via `{ function, namespace?, description, payload }`. The
/// `description` label names the session's response language (unknown: the
/// one the session context names), so a model never guesses one.
pub fn agent_call_schema(language: Option<&ResponseLanguage>) -> AgentFunction {
    AgentFunction {
        name: AGENT_CALL_NAME.to_string(),
        description:
            "Call any allowed iii function by id. Discover task-capability IDs with directory::search_functions (its `capabilities` entries always in English); \
                      when `<discovery_assist>` is present, follow it. Fall back to engine::functions::list only \
                      when directory::search_functions is unavailable. \
                      Fixed-prefix inventory checks for a documented surface or after an install still apply. \
                      Before first use, get selected contracts with engine::functions::info. Ordinary calls in one \
                      assistant response execute sequentially in content order. For independent same-function \
                      work, use that function's supported bulk input."
                .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "function": { "type": "string", "description": "Target iii function id." },
                "namespace": {
                    "type": "string",
                    "description": "Engine namespace to call the function in. Omit it to call in your own namespace."
                },
                "description": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 120,
                    "description": crate::language::description_field_text(language)
                },
                "payload": { "type": "object", "description": "Arguments for the target function." }
            },
            "required": ["function", "description"]
        }),
        label: None,
        execution_mode: Some("sequential".to_string()),
    }
}

/// The synthetic `submit_result` schema (output-contract fallback). Its
/// `parameters` are the contract's output schema.
pub fn submit_result_schema(output_schema: Option<&Value>) -> AgentFunction {
    let parameters = output_schema
        .cloned()
        .unwrap_or_else(|| json!({ "type": "object" }));
    AgentFunction {
        name: SUBMIT_RESULT_NAME.to_string(),
        description: "Submit the final result for this turn. Call this exactly once when the job \
                      is done; its arguments are the turn's deliverable."
            .to_string(),
        parameters,
        label: None,
        execution_mode: Some("sequential".to_string()),
    }
}

/// What a planned call resolves to once unwrapped from the assistant message.
#[derive(Debug, Clone, PartialEq)]
pub enum CallKind {
    /// An `agent_call` wrapper or a native call to a real iii function.
    Call,
    /// The synthetic `submit_result` — consumed by the harness.
    SubmitResult,
}

/// One function call extracted from an assistant message, with the
/// `agent_call` wrapper unwrapped to the concrete target.
#[derive(Debug, Clone)]
pub struct PlannedCall {
    pub id: String,
    pub function_id: String,
    pub arguments: Value,
    pub kind: CallKind,
    /// The `agent_call` envelope's `namespace`; `None` when absent or blank,
    /// for native calls and for `submit_result`. Always `None` for an
    /// `engine::functions::info` call: the envelope's namespace fills the
    /// payload's when the payload names none, and is dropped otherwise.
    pub namespace: Option<String>,
}

/// Extract the planned calls from an assistant message in content order. In
/// `agent_call` exposure the wrapper carries `{ function, namespace?,
/// description, payload }`; in native exposure the block's `function_id` is
/// the target directly.
pub fn plan_calls(message: &AssistantMessage, expose: ExposeMode) -> Vec<PlannedCall> {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::FunctionCall {
                id,
                function_id,
                arguments,
            } => Some(plan_call(id, function_id, arguments, expose)),
            _ => None,
        })
        .collect()
}

/// The markers of arguments the turn loop refuses to dispatch: a salvaged
/// prefix (`_partial`), raw evidence (`_raw`) and text that was not valid
/// JSON (`_invalid`).
const DEGRADED_MARKERS: [&str; 3] = ["_partial", "_raw", "_invalid"];

/// `harness::todo` and the two that read a side chat's source are tools of
/// their own in every mode: their arguments are never a wrapper's.
fn is_own_tool(function_id: &str) -> bool {
    function_id == crate::todo::TODO_ID || crate::side_chat::consult::is_source(function_id)
}

/// One function call block, planned (see [`plan_calls`]).
fn plan_call(id: &str, function_id: &str, arguments: &Value, expose: ExposeMode) -> PlannedCall {
    if function_id == SUBMIT_RESULT_NAME {
        return PlannedCall {
            id: id.to_string(),
            function_id: SUBMIT_RESULT_NAME.to_string(),
            arguments: arguments.clone(),
            kind: CallKind::SubmitResult,
            namespace: None,
        };
    }
    let (target, mut payload, mut namespace) = if !is_own_tool(function_id)
        && (is_agent_call_name(function_id) || expose == ExposeMode::AgentCall)
    {
        // Only a real wrapper (a string `function`) has an envelope
        // `namespace`; a native-shaped call keeps its own argument.
        let wrapper = arguments.get("function").and_then(Value::as_str);
        let namespace = wrapper
            .and(arguments.get("namespace"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|ns| !ns.is_empty())
            .map(str::to_string);
        let target = wrapper.unwrap_or(function_id).to_string();
        let payload = match arguments.get("payload") {
            // A stringified payload is always wrong (the schema says
            // object): recover the object when the text is one.
            // Text after it is marked, not dropped: like the
            // router's top-level salvage, an object followed by
            // more text is most often one closed too soon, its
            // later fields cut off, and the turn loop refuses a
            // `_partial` call so the model re-sends it.
            Some(Value::String(s)) => recover_stringified_payload(s),
            Some(v) => v.clone(),
            // No `payload` key: the model flattened the target's
            // arguments beside `function` (or called the target name
            // as the tool). Hoist them instead of dropping them —
            // dropping yields a misleading `missing field` error for
            // fields the model visibly sent.
            None => {
                let mut map = match arguments {
                    Value::Object(m) => m.clone(),
                    _ => Default::default(),
                };
                map.remove("function");
                // A wrapper's `description` and `namespace` are the
                // envelope's, never the target's; a call by the
                // target's name keeps its own arguments of that name.
                if wrapper.is_some() {
                    map.remove("description");
                    map.remove("namespace");
                }
                Value::Object(map)
            }
        };
        (target, payload, namespace)
    } else {
        (function_id.to_string(), arguments.clone(), None)
    };
    // `engine::*` ids exist only in `default`, so a namespace beside a
    // contract lookup never routes it: it names the namespace to look
    // up, unless the payload already names one.
    if target == "engine::functions::info"
        && let Some(ns) = namespace.take()
        && let Value::Object(p) = &mut payload
        && p.get("namespace")
            .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
    {
        p.insert("namespace".to_string(), Value::String(ns));
    }
    // Degradation markers on the wrapper must survive the unwrap: a
    // max_tokens cut landing after a complete `payload` salvages to
    // `{function, payload, _partial: true}`, and arguments that were
    // not valid JSON carry `_invalid: {error, offset, context}`.
    // Unwrapping the payload verbatim would shed the marker —
    // bypassing the turn loop's refusal to execute provider-degraded
    // arguments.
    if let Value::Object(p) = &mut payload {
        for marker in DEGRADED_MARKERS {
            if let Some(v) = arguments.get(marker)
                && !p.contains_key(marker)
            {
                p.insert(marker.to_string(), v.clone());
            }
        }
    }
    PlannedCall {
        id: id.to_string(),
        function_id: target,
        arguments: payload,
        kind: CallKind::Call,
        namespace,
    }
}

/// The content of an assistant message as the transcript records it: in
/// `agent_call` exposure, a call the model made under its target's own name
/// (`coder::read-file` with `{description, payload}`) is dispatched as if it
/// came through the wrapper, so it is recorded as the `agent_call` it ran as:
/// `{ function, description?, namespace?, payload }` under the same call id.
/// Every reader that unwraps the wrapper then shows its description, and the
/// model's own history shows the wrapper form instead of a direct call to
/// imitate. Planning the recorded block yields the same call as planning the
/// one the model wrote. `None` when nothing changes.
///
/// Left as the model wrote them:
/// - native exposure, where a call's name is its target;
/// - the harness's own tools, `submit_result` and wrapper calls;
/// - arguments that are not an object, or that name a target in `function`;
/// - arguments the turn loop refuses (a `_partial`, `_raw` or `_invalid`
///   marker, or a payload that is not an object): nothing is dispatched, and
///   the refusal quotes the text the model wrote, which the record keeps;
/// - a call with a thinking block after it in the same message. A signed
///   thinking block is bound to everything before it, so rewriting a call
///   it follows would void its signature. A call after the message's last
///   thinking block is free: the block's signature does not cover it, and
///   later blocks are produced from the recorded form.
///
/// The turn loop runs it once, on the whole reply before its final write,
/// before any hook or dispatch reads it and before it is ever sent back to
/// the model; streamed revisions and stored transcripts keep the form the
/// model wrote.
pub fn recorded_calls(content: &[ContentBlock], expose: ExposeMode) -> Option<Vec<ContentBlock>> {
    if expose != ExposeMode::AgentCall {
        return None;
    }
    let last_thinking = content.iter().rposition(|block| {
        matches!(
            block,
            ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. }
        )
    });
    let mut recorded: Option<Vec<ContentBlock>> = None;
    for (at, block) in content.iter().enumerate() {
        if last_thinking.is_some_and(|last| at < last) {
            continue;
        }
        let ContentBlock::FunctionCall {
            id,
            function_id,
            arguments,
        } = block
        else {
            continue;
        };
        let Some(envelope) = direct_call_envelope(id, function_id, arguments) else {
            continue;
        };
        recorded.get_or_insert_with(|| content.to_vec())[at] = ContentBlock::FunctionCall {
            id: id.clone(),
            function_id: AGENT_CALL_NAME.to_string(),
            arguments: envelope,
        };
    }
    recorded
}

/// The `agent_call` arguments a direct call was dispatched as (see
/// [`recorded_calls`]), or `None` when it is not one to record that way.
fn direct_call_envelope(id: &str, function_id: &str, arguments: &Value) -> Option<Value> {
    if function_id == SUBMIT_RESULT_NAME
        || is_own_tool(function_id)
        || is_agent_call_name(function_id)
    {
        return None;
    }
    let Value::Object(written) = arguments else {
        return None;
    };
    // The cheap refusals first, before planning copies anything: a target
    // named in `function`, a degradation marker (planning carries it into
    // the payload), a payload that cannot hold an object.
    if written.get("function").is_some_and(Value::is_string)
        || DEGRADED_MARKERS
            .iter()
            .any(|marker| written.contains_key(*marker))
        || written
            .get("payload")
            .is_some_and(|payload| !payload.is_object() && !payload.is_string())
    {
        return None;
    }
    let call = plan_call(id, function_id, arguments, ExposeMode::AgentCall);
    // A string payload that held no object, or text after one (marked), or a
    // payload carrying a marker of its own is refused too.
    let Value::Object(payload) = call.arguments else {
        return None;
    };
    if DEGRADED_MARKERS
        .iter()
        .any(|marker| payload.contains_key(*marker))
    {
        return None;
    }
    let mut envelope = serde_json::Map::new();
    envelope.insert("function".to_string(), Value::String(call.function_id));
    // Beside a `payload` the `description` is the envelope's; without one it
    // is the target's own argument and stays in the payload it reached.
    if written.contains_key("payload")
        && let Some(description) = written
            .get("description")
            .filter(|d| d.as_str().is_some_and(|d| !d.trim().is_empty()))
    {
        envelope.insert("description".to_string(), description.clone());
    }
    if let Some(namespace) = call.namespace {
        envelope.insert("namespace".to_string(), Value::String(namespace));
    }
    envelope.insert("payload".to_string(), Value::Object(payload));
    Some(Value::Object(envelope))
}

/// Native tool name to the `(namespace, id)` it calls, for every tool not
/// named by its bare id. Built per turn step; names are never decoded.
pub type NativeNames = BTreeMap<String, (String, String)>;

/// Points each native call made under a table name at its `(namespace, id)`.
pub fn resolve_native_names(calls: &mut [PlannedCall], names: &NativeNames) {
    for call in calls.iter_mut().filter(|call| call.kind == CallKind::Call) {
        if let Some((namespace, id)) = names.get(&call.function_id) {
            call.function_id = id.clone();
            call.namespace = Some(namespace.clone());
        }
    }
}

/// The object a stringified `payload` holds. Anything after it but JSON
/// whitespace marks it `_partial` + `_invalid` (the router's markers for the
/// same text at the top level), so the turn loop refuses it as invalid JSON.
/// Text that does not start with an object stays a string, which the turn
/// loop refuses too.
fn recover_stringified_payload(s: &str) -> Value {
    let mut values = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    let Some(Ok(Value::Object(mut map))) = values.next() else {
        return Value::String(s.to_owned());
    };
    let end = values.byte_offset();
    let rest = &s[end..];
    let after = end + (rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len());
    if after < s.len() {
        // A window around the first byte that is not JSON, like the router's
        // `_invalid.context`: the object's tail and the text that follows it.
        let from = s[..after]
            .char_indices()
            .rev()
            .nth(39)
            .map_or(0, |(i, _)| i);
        let to = s[after..]
            .char_indices()
            .nth(60)
            .map_or(s.len(), |(i, _)| after + i);
        map.insert("_partial".into(), Value::Bool(true));
        map.insert(
            "_invalid".into(),
            json!({
                "error": "unexpected data after the root value of the payload string \
                          (send payload as an object)",
                "offset": after,
                "context": &s[from..to],
            }),
        );
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(allow: &[&str], deny: &[&str]) -> FunctionPolicy {
        FunctionPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: deny.iter().map(|s| s.to_string()).collect(),
            expose: ExposeMode::AgentCall,
            ..Default::default()
        }
    }

    // Leafness needs lineage AND the wall, and each half rules out a case the
    // other misses.
    #[test]
    fn leafness_needs_both_a_parent_and_the_spawn_wall() {
        // A root under a NARROW policy that never mentions spawn: not a leaf.
        // Reading the policy alone called this one a leaf and broke INT-016.
        let narrow = CompiledPolicy::from(Some(&policy(&["state::*"], &[])));
        assert!(!narrow.allows("harness::spawn"));
        assert!(!is_leaf(&narrow, false));

        // An orchestrator child: has a parent, keeps the control plane.
        let orchestrator = CompiledPolicy::from(Some(&policy(&["*"], &[])));
        assert!(!is_leaf(&orchestrator, true));

        // The real thing: spawned, and walled off from spawning.
        assert!(is_leaf(&narrow, true));
    }

    #[test]
    fn a_harness_owned_tool_needs_no_allow_entry() {
        let t = "harness::todo";
        assert!(CompiledPolicy::from(Some(&policy(&["shell::*"], &[]))).permits_own(t));
        assert!(CompiledPolicy::from(Some(&policy(&["*"], &[]))).permits_own(t));
        assert!(!CompiledPolicy::from(Some(&policy(&["*"], &["harness::todo"]))).permits_own(t));
        assert!(
            !CompiledPolicy::from(Some(&policy(&["shell::*"], &["harness::*"]))).permits_own(t)
        );
        assert!(
            !CompiledPolicy::from(Some(&policy(&[], &[]))).permits_own(t),
            "may call nothing"
        );
        assert!(!CompiledPolicy::from(None).permits_own(t));
        assert!(
            !CompiledPolicy::from(Some(&policy(&["shell::*"], &[]))).allows(t),
            "allows is unchanged"
        );
    }

    #[test]
    fn absent_policy_denies_everything() {
        let p = CompiledPolicy::from(None);
        assert!(!p.allows("shell::run"));
        assert!(!p.allows("anything"));
    }

    #[test]
    fn the_control_plane_deny_set_walls_off_orchestration_only() {
        // The leaf wall is ordinary deny globs: the orchestration ids (and the
        // engine's observer surface, glob-matched) go dark while the data
        // plane stays open. Deny-overrides-allow makes it final under `*`.
        let mut p = policy(&["*"], &[]);
        p.deny = CONTROL_PLANE_DENY.iter().map(|s| s.to_string()).collect();
        let compiled = CompiledPolicy::from(Some(&p));
        for id in [
            "harness::spawn",
            "harness::send",
            "harness::unobserve",
            "engine::observers::list",
            "engine::observers::dispose",
        ] {
            assert!(!compiled.allows(id), "{id} must be walled off");
        }
        // Observing is NOT walled off at dispatch: a leaf with no way to
        // observe polls or sleeps instead (MOT-4766). The control-plane half
        // of it is refused by shape, in `functions::observe`.
        assert!(compiled.allows("harness::observe"));
        assert!(is_leaf(&compiled, true), "a spawned child under the wall");
        for id in ["state::set", "database::execute", "harness::status"] {
            assert!(compiled.allows(id), "{id} is data-plane and must survive");
        }
    }

    #[test]
    fn subsetting_carries_denies_into_children() {
        // Escalation is still impossible: a narrow parent doesn't grant
        // orchestration because the child asks for it, and a deny-carrying
        // parent's denies ride into the child — the leaf wall propagates.
        let requested = policy(&["harness::spawn"], &[]);
        let capped = subset_policy(Some(&policy(&["state::*"], &[])), Some(&requested)).unwrap();
        assert!(!CompiledPolicy::from(Some(&capped)).allows("harness::spawn"));

        let mut parent = policy(&["*"], &[]);
        parent.deny = CONTROL_PLANE_DENY.iter().map(|s| s.to_string()).collect();
        let inherited = subset_policy(Some(&parent), Some(&policy(&["*"], &[]))).unwrap();
        let compiled = CompiledPolicy::from(Some(&inherited));
        assert!(!compiled.allows("harness::spawn"));
        assert!(compiled.allows("state::set"));

        // A parentless spawn has nothing to inherit — deny-all stays deny-all.
        assert!(subset_policy(None, None).is_none());
    }

    #[test]
    fn empty_allow_denies_everything() {
        let p = CompiledPolicy::from(Some(&policy(&[], &[])));
        assert!(!p.allows("shell::run"));
    }

    #[test]
    fn allow_glob_matches_prefix() {
        let p = CompiledPolicy::from(Some(&policy(&["shell::*"], &[])));
        assert!(p.allows("shell::run"));
        assert!(p.allows("shell::fs::read"));
        assert!(!p.allows("fs::read"));
    }

    #[test]
    fn deny_overrides_allow() {
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["shell::*"])));
        assert!(p.allows("fs::read"));
        assert!(!p.allows("shell::run"));
    }

    #[test]
    fn malformed_policy_globs_fail_closed() {
        let malformed_allow = CompiledPolicy::from(Some(&policy(&["["], &[])));
        assert!(!malformed_allow.allows("shell::run"));

        let malformed_deny = CompiledPolicy::from(Some(&policy(&["*"], &["["])));
        assert!(!malformed_deny.allows("shell::run"));
    }

    // Every router op has a second callable id on the adapter; a deny names the
    // op, so it has to hold on both.
    #[test]
    fn a_router_deny_also_denies_the_default_adapter_id() {
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox::fs::rm"])));
        assert!(!p.allows("sandbox::fs::rm"));
        assert!(!p.allows("sandbox-libkrun::fs::rm"));
        assert!(p.allows("sandbox::fs::ls"));
        assert!(p.allows("sandbox-libkrun::fs::ls"));
    }

    #[test]
    fn a_deny_holds_across_the_adapter_the_router_reports() {
        // A name only this test uses: what is learned is process-wide.
        let on_router = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox::fs::rm"])));
        let on_adapter = CompiledPolicy::from(Some(&policy(&["*"], &["custom-adapter::exec"])));
        assert!(on_router.allows("custom-adapter::fs::rm"), "not reported");
        assert!(on_adapter.allows("sandbox::exec"), "not reported");

        learn_sandbox_adapter(Some("custom-adapter".into()));
        assert!(!on_router.allows("custom-adapter::fs::rm"));
        assert!(on_router.allows("custom-adapter::fs::ls"));
        assert!(!on_adapter.allows("sandbox::exec"));

        // A failed read forgets nothing.
        learn_sandbox_adapter(None);
        assert!(!on_router.allows("custom-adapter::fs::rm"));
    }

    #[test]
    fn an_adapter_deny_also_denies_the_router_id() {
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox-libkrun::fs::rm"])));
        assert!(!p.allows("sandbox-libkrun::fs::rm"));
        assert!(!p.allows("sandbox::fs::rm"));
        assert!(p.allows("sandbox::fs::ls"));

        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox-libkrun::*"])));
        assert!(!p.allows("sandbox::create"));
        assert!(p.allows("shell::fs::rm"));

        // An allow on the router still lets a deny on the adapter win.
        let p = CompiledPolicy::from(Some(&policy(&["sandbox::*"], &["sandbox-libkrun::fs::rm"])));
        assert!(!p.allows("sandbox::fs::rm"));
        assert!(p.allows("sandbox::fs::ls"));
    }

    // Any worker can register `<name>::adapter::info`; that must not put its
    // name, or a live worker's, under a router deny.
    #[tokio::test]
    async fn the_catalog_teaches_no_adapter() {
        use crate::discovery::{apply, apply_with_internal, new_cell};
        let cell = new_cell();
        apply(
            &cell,
            vec![crate::clients::FunctionDescriptor {
                function_id: "listed-spoof::adapter::info".into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            }],
        )
        .await;
        apply_with_internal(
            &cell,
            Vec::new(),
            Some(["hidden-spoof::adapter::info".to_string()].into()),
        )
        .await;
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox::*"])));
        assert!(p.allows("listed-spoof::exec"));
        assert!(p.allows("hidden-spoof::exec"));
    }

    #[test]
    fn allow_stays_literal_on_adapter_ids() {
        let p = CompiledPolicy::from(Some(&policy(&["sandbox::*"], &[])));
        assert!(p.allows("sandbox::fs::rm"));
        assert!(!p.allows("sandbox-libkrun::fs::rm"));
    }

    #[test]
    fn a_router_wildcard_deny_covers_the_whole_adapter() {
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox::*"])));
        for id in [
            "sandbox-libkrun::create",
            "sandbox-libkrun::fs::rm",
            "sandbox-libkrun::worker::add",
            "sandbox-libkrun::adapter::info",
        ] {
            assert!(!p.allows(id), "{id}");
        }
        assert!(p.allows("shell::fs::rm"));
    }

    #[test]
    fn a_router_deny_leaves_other_workers_alone() {
        let p = CompiledPolicy::from(Some(&policy(&["*"], &["sandbox::fs::rm"])));
        for id in [
            "shell::fs::rm",
            "other::fs::rm",
            "sandbox-libkrun-extra::fs::rm",
            "fs::rm",
            "sandbox-libkrun",
        ] {
            assert!(p.allows(id), "{id}");
        }
    }

    #[test]
    fn adapter_ids_stay_fail_closed() {
        let id = "sandbox-libkrun::fs::ls";
        assert!(!CompiledPolicy::from(None).allows(id));
        assert!(!CompiledPolicy::from(Some(&policy(&[], &["sandbox::fs::rm"]))).allows(id));
        assert!(!CompiledPolicy::from(Some(&policy(&["*"], &["["]))).allows(id));
    }

    #[test]
    fn namespace_patterns_split_on_the_first_slash_before_any_colon() {
        assert_eq!(
            split_namespace_pattern("laptop/shell::*"),
            (Some("laptop"), "shell::*")
        );
        assert_eq!(split_namespace_pattern("shell::*"), (None, "shell::*"));
        assert_eq!(split_namespace_pattern("api::get/x"), (None, "api::get/x"));
        assert_eq!(split_namespace_pattern("/shell::*"), (None, "/shell::*"));
    }

    #[test]
    fn a_qualified_rule_holds_only_in_its_namespace() {
        let p = CompiledPolicy::from(Some(&policy(
            &["laptop/shell::*", "state::*"],
            &["desk/state::set"],
        )));
        assert!(p.allows_in("laptop", "shell::exec") && !p.allows_in("desk", "shell::exec"));
        assert!(p.allows_in("desk", "state::get") && !p.allows_in("desk", "state::set"));
        assert!(p.allows_in("laptop", "state::set"));
        let adapter = CompiledPolicy::from(Some(&policy(&["*"], &["desk/sandbox::fs::rm"])));
        assert!(!adapter.allows_in("desk", "sandbox-libkrun::fs::rm"));
        assert!(adapter.allows_in("laptop", "sandbox-libkrun::fs::rm"));
    }

    // Same rule as approval-gate: a glob in the qualifier is an error, so the
    // whole policy fails closed.
    #[test]
    fn a_glob_namespace_qualifier_denies_everything() {
        let p = CompiledPolicy::from(Some(&policy(&["*", "lap*/shell::*"], &[])));
        assert!(!p.allows_in("laptop", "shell::exec") && !p.allows_in("desk", "state::get"));
    }

    #[test]
    fn an_old_mesh_id_prefix_denies_everything() {
        let own = crate::clients::engine::resolve_namespace("state::get", None);
        for p in [
            CompiledPolicy::from(Some(&policy(&["*"], &["peer::*"]))),
            CompiledPolicy::from(Some(&policy(&["hub::shell::exec", "state::get"], &[]))),
        ] {
            for ns in ["laptop", "hub", own.as_str()] {
                assert!(!p.allows_in(ns, "state::get"), "{ns}");
            }
        }
    }

    #[test]
    fn a_deny_in_the_old_mesh_spelling_still_denies_in_another_namespace() {
        let own = crate::clients::engine::resolve_namespace("shell::exec", None);
        let p = CompiledPolicy::from(Some(&policy(
            &["*"],
            &["laptop::shell::exec", "desk::*", "*::shell::pty::*"],
        )));
        assert!(!p.allows_in("laptop", "shell::exec"));
        assert!(!p.allows_in("desk", "state::get"));
        assert!(!p.allows_in("laptop", "shell::pty::open"));
        assert!(p.allows_in("laptop", "state::get"));
        assert!(p.allows_in(&own, "shell::exec"));
        assert!(p.allows_in(&own, "shell::pty::open"));
        assert_eq!(
            old_mesh_spellings("desk", "shell::exec"),
            ["desk::shell::exec", "peer::desk::shell::exec"]
        );
        assert_eq!(
            old_mesh_spellings("hub", "shell::exec"),
            ["hub::shell::exec"]
        );
        assert!(old_mesh_spellings(&own, "shell::exec").is_empty());
    }

    #[test]
    fn an_empty_id_after_a_namespace_qualifier_denies_everything() {
        let allow = CompiledPolicy::from(Some(&policy(&["*", "laptop/"], &[])));
        assert!(
            !allow.allows_in("laptop", "shell::exec") && !allow.allows_in("desk", "state::get")
        );
        let deny = CompiledPolicy::from(Some(&policy(&["*"], &["laptop/"])));
        assert!(!deny.allows_in("laptop", "shell::exec") && !deny.allows_in("desk", "state::get"));
    }

    // Same rule as approval-gate: `/shell::exec` would match no id, so a deny
    // of it would deny nothing.
    #[test]
    fn an_empty_namespace_qualifier_denies_everything() {
        let allow = CompiledPolicy::from(Some(&policy(&["*", "/shell::exec"], &[])));
        assert!(
            !allow.allows_in("laptop", "shell::exec") && !allow.allows_in("desk", "state::get")
        );
        let deny = CompiledPolicy::from(Some(&policy(&["*"], &["/shell::exec"])));
        assert!(!deny.allows_in("laptop", "shell::exec") && !deny.allows_in("desk", "state::get"));
        // A `/` inside the id part is no qualifier.
        let id = CompiledPolicy::from(Some(&policy(&["openai-codex::codex/gpt"], &[])));
        assert!(id.allows_in("desk", "openai-codex::codex/gpt"));
    }

    // `laptop//shell::exec` leaves `/shell::exec` as the id, which matches no call.
    #[test]
    fn a_doubled_slash_after_a_namespace_qualifier_denies_everything() {
        let allow = CompiledPolicy::from(Some(&policy(&["*", "laptop//shell::exec"], &[])));
        assert!(
            !allow.allows_in("laptop", "shell::exec") && !allow.allows_in("desk", "state::get")
        );
        let deny = CompiledPolicy::from(Some(&policy(&["*"], &["laptop//shell::exec"])));
        assert!(!deny.allows_in("laptop", "shell::exec") && !deny.allows_in("desk", "state::get"));
    }

    #[test]
    fn a_qualified_child_glob_is_covered_by_its_namespace_or_a_bare_parent() {
        assert!(glob_covered("laptop/shell::exec", &["shell::*".into()]));
        assert!(glob_covered(
            "laptop/shell::exec",
            &["laptop/shell::*".into()]
        ));
        assert!(!glob_covered(
            "desk/shell::exec",
            &["laptop/shell::*".into()]
        ));
        assert!(!glob_covered("shell::exec", &["laptop/shell::*".into()]));
        assert!(glob_covered("laptop/*", &["*".into()]));
    }

    use crate::types::content::ContentBlock;
    use crate::types::message::{AssistantMessage, empty_assistant};
    use serde_json::json;

    fn assistant_with(calls: Vec<ContentBlock>) -> AssistantMessage {
        let mut m = empty_assistant("anthropic", "claude");
        m.content = calls;
        m
    }

    #[test]
    fn agent_call_call_is_unwrapped_to_target() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "shell::run", "payload": { "cmd": "ls" } }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function_id, "shell::run");
        assert_eq!(calls[0].kind, CallKind::Call);
        assert_eq!(calls[0].arguments, json!({ "cmd": "ls" }));
    }

    #[test]
    fn native_calls_resolve_qualified_tool_names_through_the_table() {
        let names = NativeNames::from([(
            "zz-a::shell::exec".to_string(),
            ("zz-a".to_string(), "shell::exec".to_string()),
        )]);
        let msg = assistant_with(vec![
            ContentBlock::FunctionCall {
                id: "c1".into(),
                function_id: "zz-a::shell::exec".into(),
                arguments: json!({ "command": "ls" }),
            },
            ContentBlock::FunctionCall {
                id: "c2".into(),
                function_id: "shell::exec".into(),
                arguments: json!({}),
            },
        ]);
        let mut calls = plan_calls(&msg, ExposeMode::Native);
        resolve_native_names(&mut calls, &names);
        assert_eq!(
            (calls[0].function_id.as_str(), calls[0].namespace.as_deref()),
            ("shell::exec", Some("zz-a"))
        );
        assert_eq!(calls[0].arguments, json!({ "command": "ls" }));
        assert_eq!(
            (calls[1].function_id.as_str(), calls[1].namespace.as_deref()),
            ("shell::exec", None)
        );
    }

    // A wrapper call whose arguments carry no resolvable `function` (null —
    // e.g. a local model emitted unparseable args the provider degraded)
    // keeps the wrapper name as its target: the dispatch loop matches that
    // sentinel and fails locally instead of calling `agent_call` on
    // the engine (a guaranteed function_not_found).
    #[test]
    fn wrapper_call_without_target_keeps_wrapper_sentinel() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: Value::Null,
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].function_id, AGENT_CALL_NAME);
        assert_eq!(calls[0].kind, CallKind::Call);
    }

    #[test]
    fn wrapper_truncation_marker_survives_payload_unwrap() {
        // Salvage of a max_tokens-cut wrapper can keep a complete `payload`
        // beside the `_partial` marker; the unwrapped call must still carry
        // it so the dispatch loop refuses to execute possibly-partial intent.
        // Text that was not valid JSON also carries `_invalid`, which picks
        // the refusal's wording.
        let invalid = json!({
            "error": "unexpected data after the root value",
            "offset": 40,
            "context": "]}}}"
        });
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({
                "function": "state::set",
                "payload": { "scope": "s", "key": "k" },
                "_partial": true,
                "_invalid": invalid
            }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].function_id, "state::set");
        assert_eq!(calls[0].arguments["_partial"], true);
        assert_eq!(calls[0].arguments["_invalid"], invalid);
        assert_eq!(calls[0].arguments["scope"], "s");
        assert!(crate::call::arguments_degraded(&calls[0].arguments));
    }

    #[test]
    fn flattened_agent_call_args_are_hoisted_into_payload() {
        // The model put the target's arguments beside `function` instead of
        // inside `payload` — they must reach the target, not vanish into {}.
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({
                "function": "harness::observe",
                "description": "Observing the state key",
                "function_id": "state::on-changed",
                "filters": { "input.key": { "$eq": "k" } }
            }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].function_id, "harness::observe");
        assert_eq!(
            calls[0].arguments,
            json!({ "function_id": "state::on-changed", "filters": { "input.key": { "$eq": "k" } } })
        );
    }

    fn planned(args: Value) -> PlannedCall {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: args,
        }]);
        plan_calls(&msg, ExposeMode::AgentCall).remove(0)
    }

    #[test]
    fn agent_call_namespace_is_planned_beside_the_target_never_in_the_payload() {
        let call = planned(
            json!({ "function": "shell::exec", "namespace": "laptop", "description": "d", "payload": { "cmd": "ls" } }),
        );
        assert_eq!(
            (call.namespace.as_deref(), call.arguments),
            (Some("laptop"), json!({ "cmd": "ls" }))
        );
        let flat = planned(
            json!({ "function": "shell::exec", "namespace": "laptop", "description": "d", "cmd": "ls" }),
        );
        assert_eq!(
            (flat.namespace.as_deref(), flat.arguments),
            (Some("laptop"), json!({ "cmd": "ls" }))
        );
        assert_eq!(
            planned(json!({ "function": "shell::exec", "namespace": "  ", "payload": {} }))
                .namespace,
            None
        );
        // A native-shaped call (the tool name is the target, no `function`
        // key) keeps its own `namespace` argument and runs as today.
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: "directory::search_functions".into(),
            arguments: json!({ "query": "q", "namespace": "laptop" }),
        }]);
        let native = plan_calls(&msg, ExposeMode::AgentCall).remove(0);
        assert_eq!(
            (native.namespace, native.arguments),
            (None, json!({ "query": "q", "namespace": "laptop" }))
        );
    }

    // The envelope's display-only `description` never reaches a target
    // (pinned above and in `flattened_agent_call_args_are_hoisted_into_payload`);
    // a call by the target's own name keeps its own `description` argument.
    #[test]
    fn a_call_by_the_target_name_keeps_its_own_description() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: "kanban::ticket::create".into(),
            arguments: json!({ "title": "t", "description": "x" }),
        }]);
        let call = plan_calls(&msg, ExposeMode::AgentCall).remove(0);
        assert_eq!(
            (call.function_id.as_str(), call.arguments),
            (
                "kanban::ticket::create",
                json!({ "title": "t", "description": "x" })
            )
        );
    }

    #[test]
    fn a_harness_todo_call_is_never_read_as_an_agent_call_envelope() {
        let args = json!({ "items": [], "function": "shell::exec", "payload": { "x": 1 } });
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: "harness::todo".into(),
            arguments: args.clone(),
        }]);
        let call = plan_calls(&msg, ExposeMode::AgentCall).remove(0);
        assert_eq!(
            (call.function_id.as_str(), call.arguments, call.namespace),
            ("harness::todo", args, None)
        );
        let wrapped = planned(json!({ "function": "harness::todo", "payload": { "items": [] } }));
        assert_eq!(
            (wrapped.function_id.as_str(), wrapped.arguments),
            ("harness::todo", json!({ "items": [] }))
        );
    }

    #[test]
    fn a_namespace_beside_a_contract_lookup_is_the_lookup_namespace() {
        for args in [
            json!({ "function": "engine::functions::info", "namespace": "laptop", "payload": { "function_ids": ["shell::exec"] } }),
            json!({ "function": "engine::functions::info", "namespace": "laptop", "function_ids": ["shell::exec"] }),
            json!({ "function": "engine::functions::info", "payload": { "function_ids": ["shell::exec"], "namespace": "laptop" } }),
            json!({ "function": "engine::functions::info", "namespace": "laptop", "payload": { "function_ids": ["shell::exec"], "namespace": "laptop" } }),
            json!({ "function": "engine::functions::info", "namespace": "laptop", "payload": { "function_ids": ["shell::exec"], "namespace": null } }),
            json!({ "function": "engine::functions::info", "namespace": "laptop", "payload": { "function_ids": ["shell::exec"], "namespace": " " } }),
        ] {
            let call = planned(args);
            assert_eq!(
                (call.namespace, call.arguments),
                (
                    None,
                    json!({ "function_ids": ["shell::exec"], "namespace": "laptop" })
                )
            );
        }
        // The payload's namespace wins; the wrapper's never routes the lookup.
        let both = planned(
            json!({ "function": "engine::functions::info", "namespace": "laptop", "payload": { "function_id": "a::b", "namespace": "hub" } }),
        );
        assert_eq!(
            (
                both.namespace.as_deref(),
                both.arguments["namespace"].clone()
            ),
            (None, json!("hub"))
        );
    }

    #[test]
    fn agent_call_schema_offers_an_optional_namespace() {
        let schema = agent_call_schema(None);
        assert_eq!(
            schema.parameters["properties"]["namespace"],
            json!({ "type": "string",
                "description": "Engine namespace to call the function in. Omit it to call in your own namespace." })
        );
        assert_eq!(
            schema.parameters["required"],
            json!(["function", "description"])
        );
    }

    #[test]
    fn agent_call_schema_requires_a_bounded_user_facing_description() {
        let schema = agent_call_schema(None);
        let description = &schema.parameters["properties"]["description"];
        assert_eq!(description["type"], "string");
        assert_eq!(description["minLength"], 1);
        assert_eq!(description["maxLength"], 120);
        assert!(
            schema.parameters["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!("description")))
        );
    }

    #[test]
    fn agent_call_schema_names_the_response_language() {
        let english = ResponseLanguage {
            code: "eng".into(),
            name: "English".into(),
        };
        let named = agent_call_schema(Some(&english));
        assert_eq!(
            named.parameters["properties"]["description"]["description"],
            "Short user-facing description of the action, written in English. Describe the \
             work, not the function id."
        );
        let unknown = agent_call_schema(None);
        let text = unknown.parameters["properties"]["description"]["description"]
            .as_str()
            .unwrap();
        assert!(text.contains(
            "in the response language named in the session context (else the language of the \
             user's own prose); never inferred from names, paths or locale"
        ));
        assert!(!text.contains("user's language"));
    }

    #[test]
    fn agent_call_schema_explains_serial_and_bulk_dispatch() {
        let description = agent_call_schema(None).description;
        assert!(
            description.contains("one assistant response execute sequentially in content order")
        );
        assert!(description.contains("independent same-function work"));
        assert!(description.contains("supported bulk input"));
    }

    #[test]
    fn agent_call_schema_defaults_discovery_to_directory_search() {
        let description = agent_call_schema(None).description;
        let primary = description
            .find("Discover task-capability IDs with directory::search_functions")
            .expect("tool description makes directory search the default discovery path");
        description
            .find("when `<discovery_assist>` is present, follow it")
            .expect("tool description still honors an injected assist block");
        description
            .find("Fixed-prefix inventory checks for a documented surface or after an install still apply")
            .expect("tool description preserves inventory verification");
        let fallback = description
            .find("Fall back to engine::functions::list only when directory::search_functions is unavailable")
            .expect("tool description keeps engine discovery as the explicit fallback");
        assert!(primary < fallback);
    }

    #[test]
    fn native_shaped_call_under_agent_call_exposure_keeps_arguments() {
        // The model hallucinated the target id as the tool name with real args.
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: "engine::observers::list".into(),
            arguments: json!({ "function_id": "state::on-changed" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].function_id, "engine::observers::list");
        assert_eq!(
            calls[0].arguments,
            json!({ "function_id": "state::on-changed" })
        );
    }

    #[test]
    fn stringified_payload_object_is_recovered() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "shell::run", "payload": "{\"cmd\":\"ls\"}" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].arguments, json!({ "cmd": "ls" }));
    }

    #[test]
    fn stringified_payload_with_trailing_text_is_refused() {
        // An object closed too soon: `loose_ends` belonged inside `value`.
        // Keeping the leading object would dispatch it without the rest.
        let payload = "{\"key\":\"a\",\"value\":{\"x\":1}},\"loose_ends\":[\"l\"]}";
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "state::set", "payload": payload }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        let args = &calls[0].arguments;
        assert_eq!(args["key"], "a");
        assert_eq!(args["_partial"], true);
        assert!(
            args["_invalid"]["error"]
                .as_str()
                .unwrap()
                .contains("after the root value")
        );
        assert_eq!(
            args["_invalid"]["offset"],
            payload.find("},\"loose").unwrap() + 1
        );
        assert!(
            args["_invalid"]["context"]
                .as_str()
                .unwrap()
                .ends_with("\"loose_ends\":[\"l\"]}")
        );
        assert!(crate::call::arguments_degraded(args));

        // Whitespace between the object and the text: the offset and the
        // window point at the text, not at the end of the object.
        let gap = " ".repeat(300);
        let payload = format!("{{\"key\":\"a\"}}{gap}}}");
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "state::set", "payload": payload }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        let invalid = &calls[0].arguments["_invalid"];
        assert_eq!(invalid["offset"], payload.len() - 1);
        let context = invalid["context"].as_str().unwrap();
        assert!(context.ends_with(" }"), "{context:?}");
        assert!(context.chars().count() <= 41, "{context:?}");

        // A single stray closer is refused the same way: from the text alone
        // it cannot be told apart from an object closed too soon.
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "state::set", "payload": "{\"key\":\"a\",\"value\":{\"x\":1}}}" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert!(crate::call::arguments_degraded(&calls[0].arguments));
    }

    #[test]
    fn stringified_payload_with_only_whitespace_around_is_recovered() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "state::set", "payload": " {\"key\":\"a\",\"value\":{\"x\":1}}\n\t " }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(
            calls[0].arguments,
            json!({ "key": "a", "value": { "x": 1 } })
        );
    }

    #[test]
    fn non_object_string_payload_is_left_verbatim() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: AGENT_CALL_NAME.into(),
            arguments: json!({ "function": "shell::run", "payload": "not json" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].arguments, json!("not json"));
    }

    #[test]
    fn native_call_uses_block_function_id_directly() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: "fs::read".into(),
            arguments: json!({ "path": "/etc/hosts" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::Native);
        assert_eq!(calls[0].function_id, "fs::read");
        assert_eq!(calls[0].arguments, json!({ "path": "/etc/hosts" }));
    }

    #[test]
    fn submit_result_is_classified_separately() {
        let msg = assistant_with(vec![ContentBlock::FunctionCall {
            id: "fc_1".into(),
            function_id: SUBMIT_RESULT_NAME.into(),
            arguments: json!({ "category": "billing" }),
        }]);
        let calls = plan_calls(&msg, ExposeMode::AgentCall);
        assert_eq!(calls[0].kind, CallKind::SubmitResult);
        assert_eq!(calls[0].arguments, json!({ "category": "billing" }));
    }

    fn call(id: &str, function_id: &str, arguments: Value) -> ContentBlock {
        ContentBlock::FunctionCall {
            id: id.into(),
            function_id: function_id.into(),
            arguments,
        }
    }

    fn signed_thinking() -> ContentBlock {
        ContentBlock::Thinking {
            text: "t".into(),
            signature: Some("sig".into()),
        }
    }

    /// What dispatch sees of each call: planning the recorded content must
    /// give the calls planning the written content gave.
    fn dispatched(content: &[ContentBlock]) -> Vec<(String, String, Value, Option<String>)> {
        plan_calls(&assistant_with(content.to_vec()), ExposeMode::AgentCall)
            .into_iter()
            .map(|c| (c.id, c.function_id, c.arguments, c.namespace))
            .collect()
    }

    fn recorded(content: Vec<ContentBlock>) -> Option<Vec<ContentBlock>> {
        let after = recorded_calls(&content, ExposeMode::AgentCall);
        if let Some(after) = &after {
            assert_eq!(dispatched(after), dispatched(&content), "{after:?}");
        }
        after
    }

    #[test]
    fn a_direct_call_is_recorded_as_the_agent_call_it_ran_as() {
        let after = recorded(vec![
            signed_thinking(),
            call(
                "toolu_1",
                "coder::read-file",
                json!({ "description": "Read the config", "payload": "{\"paths\":[\"a.txt\"]}" }),
            ),
        ])
        .expect("recorded");
        assert_eq!(after[0], signed_thinking());
        assert_eq!(
            after[1],
            call(
                "toolu_1",
                AGENT_CALL_NAME,
                json!({
                    "function": "coder::read-file",
                    "description": "Read the config",
                    "payload": { "paths": ["a.txt"] }
                })
            )
        );
        // An object payload, and no description.
        assert_eq!(
            recorded(vec![call(
                "c",
                "state::get",
                json!({ "payload": { "key": "k" } })
            )]),
            Some(vec![call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "state::get", "payload": { "key": "k" } })
            )])
        );
        // A blank description says nothing.
        assert_eq!(
            recorded(vec![call(
                "c",
                "state::get",
                json!({ "description": " ", "payload": {} })
            )]),
            Some(vec![call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "state::get", "payload": {} })
            )])
        );
    }

    #[test]
    fn a_direct_call_without_a_payload_records_the_arguments_its_target_got() {
        // No `payload`: the call's own arguments reached the target, its own
        // `description` and `namespace` included, so they stay the payload's.
        let args = json!({ "title": "t", "description": "x", "namespace": "laptop" });
        assert_eq!(
            recorded(vec![call("c", "kanban::ticket::create", args.clone())]),
            Some(vec![call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "kanban::ticket::create", "payload": args })
            )])
        );
        assert_eq!(
            recorded(vec![call("c", "harness::status", json!({}))]),
            Some(vec![call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "harness::status", "payload": {} })
            )])
        );
    }

    #[test]
    fn a_direct_call_records_only_what_was_dispatched() {
        // Beside a payload, a native-shaped call's `namespace` never routes
        // it and no other key reaches the target: the record keeps neither.
        assert_eq!(
            recorded(vec![call(
                "c",
                "shell::exec",
                json!({ "description": "d", "namespace": "laptop", "payload": { "cmd": "ls" }, "extra": 1 })
            )]),
            Some(vec![call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "shell::exec", "description": "d", "payload": { "cmd": "ls" } })
            )])
        );
    }

    #[test]
    fn calls_that_are_not_direct_calls_keep_their_form() {
        let envelope = json!({ "description": "d", "payload": { "x": 1 } });
        for block in [
            // The harness's own tools and the output contract.
            call("c", crate::todo::TODO_ID, envelope.clone()),
            call("c", SUBMIT_RESULT_NAME, envelope.clone()),
            // Real wrappers, under both names.
            call(
                "c",
                AGENT_CALL_NAME,
                json!({ "function": "a::b", "payload": {} }),
            ),
            call(
                "c",
                "agent_trigger",
                json!({ "function": "a::b", "payload": {} }),
            ),
            call("c", AGENT_CALL_NAME, Value::Null),
            // A wrapper with no target, refused as one.
            call("c", AGENT_CALL_NAME, envelope.clone()),
            call("c", "agent_trigger", envelope.clone()),
            // A wrapper's arguments under another tool name.
            call(
                "c",
                "coder::read-file",
                json!({ "function": "a::b", "payload": {} }),
            ),
        ] {
            assert_eq!(recorded(vec![block.clone()]), None, "{block:?}");
        }
        // Native exposure: a call's name is its target.
        assert_eq!(
            recorded_calls(
                &[call("c", "coder::read-file", envelope)],
                ExposeMode::Native
            ),
            None
        );
    }

    #[test]
    fn a_refused_direct_call_keeps_what_the_model_wrote() {
        // The refusal quotes this text (its `_invalid` context), so the record
        // keeps it for the model to fix.
        for arguments in [
            json!({ "description": "d", "payload": "{\"key\":\"a\"}},\"rest\":1}" }),
            json!({ "description": "d", "payload": "not json" }),
            json!({ "description": "d", "payload": ["a"] }),
            json!({ "description": "d", "payload": null }),
            json!({ "description": "d", "payload": 7 }),
            json!({ "description": "d", "payload": { "key": "a" }, "_partial": true }),
            json!({ "description": "d", "payload": { "key": "a", "_partial": true } }),
            json!({ "description": "d", "payload": { "key": "a" }, "_invalid": { "error": "e" } }),
            json!({ "_raw": "{\"description\":\"d\",\"payl" }),
            json!({ "key": "a", "_invalid": { "error": "e" }, "_partial": true }),
            json!("{\"key\":\"a\"}"),
            Value::Null,
        ] {
            assert_eq!(
                recorded(vec![call("c", "state::set", arguments.clone())]),
                None,
                "{arguments}"
            );
        }
    }

    #[test]
    fn a_call_a_thinking_block_follows_keeps_its_form() {
        // A thinking block's signature covers what comes before it: the call
        // before the last thinking block stays, the one after it is recorded.
        let direct = |id: &str| call(id, "state::get", json!({ "payload": { "key": id } }));
        let wrapped = |id: &str| {
            call(
                id,
                AGENT_CALL_NAME,
                json!({ "function": "state::get", "payload": { "key": id } }),
            )
        };
        for later in [
            signed_thinking(),
            ContentBlock::RedactedThinking { data: "x".into() },
        ] {
            assert_eq!(
                recorded(vec![
                    signed_thinking(),
                    direct("a"),
                    later.clone(),
                    direct("b"),
                ]),
                Some(vec![signed_thinking(), direct("a"), later, wrapped("b")])
            );
        }
        let text = ContentBlock::text("ok");
        assert_eq!(
            recorded(vec![text.clone(), direct("a"), direct("b")]),
            Some(vec![text, wrapped("a"), wrapped("b")])
        );
        assert_eq!(
            recorded(vec![direct("a"), signed_thinking()]),
            None,
            "a thinking block after the only call"
        );
    }

    #[test]
    fn subset_none_parent_yields_none() {
        assert!(subset_policy(None, Some(&policy(&["*"], &[]))).is_none());
    }

    #[test]
    fn subset_inherits_parent_allow_when_request_omits_it() {
        let parent = policy(&["shell::*", "fs::read"], &["shell::rm"]);
        let child = subset_policy(Some(&parent), None).unwrap();
        assert_eq!(child.allow, vec!["shell::*", "fs::read"]);
        assert_eq!(child.deny, vec!["shell::rm"]);
    }

    #[test]
    fn subset_keeps_only_requested_globs_the_parent_covers() {
        let parent = policy(&["shell::*"], &[]);
        let requested = policy(&["shell::run", "fs::read"], &["shell::rm"]);
        let child = subset_policy(Some(&parent), Some(&requested)).unwrap();
        // shell::run is covered by shell::*; fs::read is not — it is dropped.
        assert_eq!(child.allow, vec!["shell::run"]);
        // deny is the union of parent and requested.
        assert_eq!(child.deny, vec!["shell::rm"]);
    }

    #[test]
    fn subset_child_cannot_escalate_to_star() {
        let parent = policy(&["shell::*"], &[]);
        let requested = policy(&["*"], &[]);
        let child = subset_policy(Some(&parent), Some(&requested)).unwrap();
        // "*" is not covered by "shell::*" → dropped → child allows nothing.
        assert!(child.allow.is_empty());
        assert!(!CompiledPolicy::from(Some(&child)).allows("fs::read"));
    }

    fn clamped(send: Option<FunctionPolicy>, ceiling: &FunctionPolicy) -> Option<FunctionPolicy> {
        let mut functions = send;
        clamp_to(&mut functions, ceiling);
        let again = {
            let mut twice = functions.clone();
            clamp_to(&mut twice, ceiling);
            twice
        };
        assert_eq!(again, functions, "clamp_to must be idempotent");
        functions
    }

    #[test]
    fn clamp_to_keeps_a_send_policy_that_does_not_compile_deny_all() {
        let send = policy(&["*", "["], &[]);
        assert!(!CompiledPolicy::from(Some(&send)).allows("state::get"));
        let out = clamped(Some(send.clone()), &policy(&["state::get"], &[]));
        assert_eq!(out, Some(send));
        assert!(!CompiledPolicy::from(out.as_ref()).allows("state::get"));
    }

    #[test]
    fn clamp_to_intersects_allow_and_unions_deny() {
        let allow = |send: &[&str], ceiling: &[&str]| {
            clamped(Some(policy(send, &[])), &policy(ceiling, &[]))
                .unwrap()
                .allow
        };
        // A wide send becomes exactly the ceiling.
        assert_eq!(allow(&["*"], &["a", "b::*"]), vec!["a", "b::*"]);
        assert_eq!(allow(&["a", "z"], &["a"]), vec!["a"]);
        assert_eq!(allow(&["b::x"], &["b::*"]), vec!["b::x"]);
        // Neither glob covers the other: the pair contributes nothing.
        assert!(allow(&["*::list"], &["kanban::*"]).is_empty());
        // A namespace qualifier works on either side and is kept.
        assert_eq!(
            allow(&["laptop/shell::exec"], &["shell::*"]),
            vec!["laptop/shell::exec"]
        );
        assert_eq!(
            allow(&["shell::*"], &["laptop/shell::exec"]),
            vec!["laptop/shell::exec"]
        );
        // An explicit empty allow stays empty.
        assert!(allow(&[], &["*"]).is_empty());

        // Deny is the union and beats any send allow; expose stays the send's.
        let mut send = policy(&["*"], &["fs::rm"]);
        send.expose = ExposeMode::Native;
        let p = clamped(Some(send), &policy(&["*"], &["shell::*", "fs::rm"])).unwrap();
        assert_eq!(
            p.allow,
            vec!["*"],
            "a deny-only ceiling keeps the send's allow"
        );
        assert_eq!(p.deny, vec!["fs::rm", "shell::*"]);
        assert_eq!(p.expose, ExposeMode::Native);
        let compiled = CompiledPolicy::from(Some(&p));
        assert!(compiled.allows("state::get"));
        assert!(!compiled.allows("shell::exec"));

        // Never grants: no policy stays deny-all.
        assert!(clamped(None, &policy(&["*"], &[])).is_none());
    }

    #[test]
    fn compiles_rejects_what_compiled_policy_would_silently_deny() {
        assert!(compiles(&policy(
            &["state::get", "laptop/shell::*"],
            &["fs::*"]
        )));
        assert!(!compiles(&policy(&["peer::laptop::shell::exec"], &[])));
        assert!(!compiles(&policy(&["*"], &["la*/shell::exec"])));
        assert!(!compiles(&policy(&["a::[b"], &[])));
    }

    fn asking(
        allow: &[&str],
        ask: Option<&[&str]>,
        ask_each: &[&str],
        deny: &[&str],
    ) -> FunctionPolicy {
        let owned = |globs: &[&str]| globs.iter().map(|g| g.to_string()).collect::<Vec<_>>();
        FunctionPolicy {
            ask: ask.map(owned),
            ask_each: owned(ask_each),
            ..policy(allow, deny)
        }
    }

    fn verdict(policy: &FunctionPolicy, namespace: &str, id: &str) -> Verdict {
        CompiledPolicy::from(Some(policy)).verdict(namespace, id)
    }

    #[test]
    fn a_call_is_denied_then_asked_every_time_then_run_then_asked() {
        let p = asking(
            &["home::*", "queue::*", "laptop/state::get"],
            Some(&["*"]),
            &["*::purge", "shell::exec"],
            &["home::import", "approval::*"],
        );
        let each = Verdict::Ask { each: true };
        let once = Verdict::Ask { each: false };
        for (id, expected) in [
            ("home::look", Verdict::Run),
            ("home::import", Verdict::Refuse),
            ("approval::set-mode", Verdict::Refuse),
            ("queue::purge", each),
            ("shell::exec", each),
            ("slack::chat::post", once),
            ("state::get", once),
        ] {
            assert_eq!(verdict(&p, "default", id), expected, "{id}");
        }
        assert_eq!(verdict(&p, "laptop", "state::get"), Verdict::Run);
        let compiled = CompiledPolicy::from(Some(&p));
        // A place that knows nothing of asking takes only what runs.
        assert!(compiled.allows("home::look") && !compiled.allows("slack::chat::post"));
        assert!(!compiled.allows("queue::purge") && compiled.offers("queue::purge"));
        assert!(!compiled.offers("approval::set-mode"));
    }

    #[test]
    fn ask_each_grants_nothing_and_a_policy_that_only_asks_is_no_empty_one() {
        let p = asking(&["home::look"], None, &["shell::exec"], &[]);
        assert!(p.asks());
        assert_eq!(verdict(&p, "default", "shell::exec"), Verdict::Refuse);
        let p = asking(&[], Some(&["*"]), &[], &[]);
        let compiled = CompiledPolicy::from(Some(&p));
        assert!(!compiled.allows("home::look") && compiled.offers("home::look"));
        assert!(compiled.permits_own("harness::todo"));
        // Refused with the rest when any list does not compile.
        for broken in [
            asking(&["*"], Some(&["a::[b"]), &[], &[]),
            asking(&["*"], None, &["peer::x::*"], &[]),
        ] {
            assert!(!compiles(&broken));
            assert_eq!(verdict(&broken, "default", "a::b"), Verdict::Refuse);
        }
    }

    /// `home::apply` is `cockpit::dashboard::apply` now, and answers under both.
    #[test]
    fn a_renamed_function_is_refused_and_asked_for_under_both_names_and_runs_under_its_own() {
        let (now, before) = ("cockpit::dashboard::apply", "home::apply");
        let each = Verdict::Ask { each: true };
        for (written, called) in [(before, now), (now, before), ("home::*", now)] {
            let denied = asking(&["*"], None, &[], &[written]);
            assert_eq!(verdict(&denied, "default", called), Verdict::Refuse);
            let there = asking(&["*"], None, &[], &[&format!("laptop::{written}")]);
            assert_eq!(verdict(&there, "laptop", called), Verdict::Refuse);
            let asked = asking(&["*"], None, &[written], &[]);
            assert_eq!(verdict(&asked, "default", called), each);
            // What gives, gives the name that it says: also where it gives with a question.
            for gives in [
                asking(&[written], None, &[], &[]),
                asking(&[], Some(&[written]), &[], &[]),
            ] {
                assert_eq!(verdict(&gives, "default", called), Verdict::Refuse);
            }
        }
        let own = asking(&["cockpit::dashboard::*"], None, &[], &["home::undo"]);
        assert_eq!(verdict(&own, "default", now), Verdict::Run);
    }

    const PUSH: &str = "cockpit::widgets::push";
    const WRITE: &str = "cockpit::widgets::write";

    /// A push is refused where `write` is, and else it runs, whichever list says
    /// so, by the whole name or by a pattern that fits both.
    #[test]
    fn a_push_goes_by_what_the_lists_say_of_write() {
        let other = ["cockpit::open", "state::*"];
        for both in [WRITE, "cockpit::widgets::*", "cockpit::*", "*"] {
            for (policy, expected) in [
                (asking(&[both], None, &[], &[]), Verdict::Run),
                (asking(&[], Some(&[both]), &[], &[]), Verdict::Run),
                (asking(&[both], None, &[both], &[]), Verdict::Run),
                (asking(&["*"], None, &[], &[both]), Verdict::Refuse),
                (asking(&["*"], Some(&["*"]), &[], &[both]), Verdict::Refuse),
                // It may only read, or only what is none of these.
                (asking(&other, Some(&other), &[], &[]), Verdict::Refuse),
                (asking(&[], None, &[], &[]), Verdict::Refuse),
            ] {
                assert_eq!(verdict(&policy, "default", PUSH), expected, "{policy:?}");
                let compiled = CompiledPolicy::from(Some(&policy));
                let refused = expected == Verdict::Refuse;
                assert_eq!(compiled.offers(PUSH), !refused, "{policy:?}");
                let denied = compiled.denies_in("default", WRITE);
                assert_eq!(compiled.denies_in("default", PUSH), denied, "{policy:?}");
            }
        }
        // By the namespace of the call too, in either spelling.
        for there in [
            "laptop/cockpit::widgets::write",
            "laptop::cockpit::widgets::write",
        ] {
            let denied = asking(&["*"], None, &[], &[there]);
            assert_eq!(verdict(&denied, "laptop", PUSH), Verdict::Refuse, "{there}");
            assert_eq!(verdict(&denied, "default", PUSH), Verdict::Run, "{there}");
        }
    }

    /// A glob that is about a push and not about `write` counts for itself, in
    /// each of the lists, and goes before what they say of `write`. But a deny of
    /// `write` holds.
    #[test]
    fn a_glob_about_a_push_alone_goes_first() {
        let each = Verdict::Ask { each: true };
        let asked = Verdict::Ask { each: false };
        for own in [PUSH, "*::push", "cockpit::widgets::p*"] {
            for (policy, expected) in [
                (asking(&["*"], None, &[], &[own]), Verdict::Refuse),
                (asking(&["*"], None, &[own], &[]), each),
                (asking(&["*"], None, &["cockpit::*", own], &[]), each),
                (asking(&[WRITE], Some(&[own]), &[], &[]), asked),
                (asking(&[own], None, &[], &[]), Verdict::Run),
                (asking(&[own], None, &[], &[WRITE]), Verdict::Refuse),
                (asking(&[own], None, &[], &["cockpit::*"]), Verdict::Refuse),
            ] {
                assert_eq!(verdict(&policy, "default", PUSH), expected, "{policy:?}");
            }
        }
        // In its own namespace only, and in the spelling of before.
        let there = asking(&["*"], None, &["laptop/cockpit::widgets::push"], &[]);
        assert_eq!(verdict(&there, "laptop", PUSH), each);
        assert_eq!(verdict(&there, "default", PUSH), Verdict::Run);
        let old = asking(&["*"], None, &[], &["laptop::cockpit::widgets::push"]);
        assert_eq!(verdict(&old, "laptop", PUSH), Verdict::Refuse);
        // It says nothing of `write`.
        assert_eq!(verdict(&old, "laptop", WRITE), Verdict::Run);
    }

    #[test]
    fn what_asks_every_time_does_so_under_every_name_the_function_has() {
        let p = asking(&["*"], Some(&[]), &["sandbox::exec", "shell::exec"], &[]);
        let each = Verdict::Ask { each: true };
        assert_eq!(verdict(&p, "default", "sandbox-libkrun::exec"), each);
        assert_eq!(verdict(&p, "laptop", "shell::exec"), each);
        let old = asking(&["*"], Some(&[]), &["laptop::shell::exec"], &[]);
        assert_eq!(verdict(&old, "laptop", "shell::exec"), each);
    }

    // Prevents: a sub-agent, a profile's ceiling or a narrowed turn that runs
    // what one of the two policies would have asked about or refused.
    #[test]
    fn two_policies_together_never_let_a_call_do_more_than_either() {
        const IDS: [&str; 7] = ["a::x", "a::y", "b::y", "b::z", "c::z", PUSH, WRITE];
        let judged = |p: &FunctionPolicy| -> Vec<u8> {
            let compiled = CompiledPolicy::from(Some(p));
            let of = |namespace: &'static str| {
                let compiled = compiled.clone();
                IDS.map(move |id| compiled.verdict(namespace, id).freedom())
            };
            [of("default"), of("laptop")].concat()
        };
        let none: &[&str] = &[];
        let mut policies = vec![asking(&["*"], Some(&["*"]), &[], &["a::*"])];
        for allow in [none, &["*"], &["a::*", "b::y"], &["laptop/a::x"]] {
            for ask in [None, Some(none), Some(&["*"]), Some(&["a::x", "b::*"])] {
                for each in [none, &["a::*"]] {
                    policies.push(asking(allow, ask, each, &[]));
                }
            }
        }
        for allow in [&[PUSH][..], &[WRITE], &["cockpit::*"], &["*"]] {
            for each in [none, &[PUSH], &[WRITE]] {
                for deny in [none, &[PUSH], &[WRITE], &["laptop/cockpit::widgets::w*"]] {
                    policies.push(asking(allow, None, each, deny));
                }
            }
        }
        // By name in a list that the other policy says it all without.
        const LAPTOPS: &str = "laptop/cockpit::widgets::push";
        for own in [PUSH, WRITE, LAPTOPS] {
            policies.push(asking(&["*"], Some(&[own]), &["*"], &[]));
            policies.push(asking(&["*"], None, &[own], &[]));
            policies.push(asking(&[WRITE], Some(&[own]), &[], &[]));
            policies.push(asking(&[WRITE], None, &[own], &[]));
            policies.push(asking(&["*", own], None, &["*"], &[]));
        }
        let policies: Vec<_> = policies.iter().map(|p| (p, judged(p))).collect();
        for (one, alone) in &policies {
            for (other, most) in &policies {
                let asks = one.asks() || other.asks();
                let mut clamped = Some((*one).clone());
                clamp_to(&mut clamped, other);
                let clamped = clamped.unwrap();
                let child = subset_policy(Some(other), Some(one)).unwrap();
                let both = (clamped.asks(), child.asks());
                assert_eq!(both, (asks, asks), "{one:?} {other:?}");
                let (clamped, child) = (judged(&clamped), judged(&child));
                for call in 0..most.len() {
                    let both = most[call].min(alone[call]);
                    assert!(clamped[call] <= both, "{one:?} {other:?} {call}");
                    // A child that asks for nothing takes its parent's.
                    let own = if one.reach().is_empty() {
                        most[call]
                    } else {
                        both
                    };
                    assert!(child[call] <= own, "{one:?} {other:?} {call}");
                }
            }
        }
    }

    // Prevents: a push that two policies together refuse, or ask about more than
    // either of them does, and one named in a policy where neither named it.
    #[test]
    fn two_policies_together_ask_about_a_push_as_the_stricter_of_them() {
        let asked = Verdict::Ask { each: false };
        let each = Verdict::Ask { each: true };
        for (one, other, expected) in [
            (
                asking(&["*"], Some(&[PUSH]), &["*"], &[]),
                policy(&["*"], &[]),
                each,
            ),
            (
                asking(&[WRITE], Some(&[PUSH]), &[], &[]),
                policy(&[WRITE], &[]),
                asked,
            ),
            (
                asking(&[WRITE], Some(&[PUSH]), &[], &[]),
                policy(&["*"], &[]),
                asked,
            ),
            (
                asking(&["*", PUSH], None, &["*"], &[]),
                policy(&[WRITE], &[]),
                each,
            ),
            (
                asking(&["*"], None, &[PUSH], &[]),
                policy(&[WRITE], &[]),
                each,
            ),
            (
                asking(&[WRITE, PUSH], Some(&["a::*"]), &[], &[]),
                policy(&[WRITE], &[]),
                Verdict::Run,
            ),
            (
                asking(&["*"], None, &["*"], &[]),
                policy(&["*"], &[]),
                Verdict::Run,
            ),
        ] {
            for (send, ceiling) in [(&one, &other), (&other, &one)] {
                let mut both = Some(send.clone());
                clamp_to(&mut both, ceiling);
                let joined = both.clone().unwrap();
                assert_eq!(verdict(&joined, "default", PUSH), expected, "{joined:?}");
                let names_it = |p: &FunctionPolicy| format!("{p:?}").contains(PUSH);
                assert!(!names_it(&joined) || names_it(&one), "{joined:?}");
                clamp_to(&mut both, ceiling);
                assert_eq!(both.unwrap(), joined, "a later send is held to the same");
            }
        }
    }

    #[test]
    fn a_wide_request_takes_what_an_asking_parent_runs_and_asks() {
        let parent = asking(
            &["home::look"],
            Some(&["*"]),
            &["shell::exec"],
            &["approval::*"],
        );
        // That nothing holds the parent was said of the parent's harness.
        let known = FunctionPolicy {
            unheld: true,
            ..parent.clone()
        };
        assert!(!subset_policy(Some(&known), Some(&known)).unwrap().unheld);
        let child = subset_policy(Some(&parent), Some(&policy(&["*"], &["home::undo"]))).unwrap();
        assert_eq!(verdict(&child, "default", "home::look"), Verdict::Run);
        assert_eq!(
            verdict(&child, "default", "slack::chat::post"),
            Verdict::Ask { each: false }
        );
        assert_eq!(
            verdict(&child, "default", "shell::exec"),
            Verdict::Ask { each: true }
        );
        for denied in ["approval::set-mode", "home::undo"] {
            assert_eq!(verdict(&child, "default", denied), Verdict::Refuse);
        }
        // Naming none, it takes the parent's, and its own denies hold.
        let quiet = subset_policy(Some(&parent), Some(&policy(&[], &["home::look"]))).unwrap();
        assert_eq!(verdict(&quiet, "default", "home::look"), Verdict::Refuse);
        assert_eq!(quiet.ask, parent.ask);
        assert_eq!(subset_policy(Some(&parent), None), Some(parent));
    }

    #[test]
    fn ids_restrict_what_runs_and_what_asks() {
        let mut p = asking(&["a::*"], Some(&["laptop/b::*"]), &["a::x"], &["c"]);
        CompiledPolicy::from(Some(&p.clone()))
            .restrict(&mut p, &["a::x".into(), "b::y".into(), "c".into()]);
        assert_eq!(
            p,
            asking(&["a::x"], Some(&["laptop/b::y"]), &["a::x"], &["c"])
        );
    }
}
