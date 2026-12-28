//! What a policy that asks says of one call, and of every call its payload
//! names plainly: the steps of `fp::pipe` and `fp::batch`, what a schedule
//! or a queued message calls, what a bridge calls on another engine, what a command of iii's shell
//! does with the `iii` command line. They run with the authority of the worker
//! that makes them, so nobody else asks about them. The strictest wins.
//!
//! What a program, a workflow's agents or a saved schedule call is not in the
//! payload: such a function belongs in the policy's `ask_each`.

use serde_json::Value;

use super::shell::{self, Reading};
use super::{allowed_here, never, own_records};
use crate::call_card::function_name;
use crate::functions::observe::{agents_never_call, is_harness_control};
use crate::policy::{CompiledPolicy, Verdict};

/// Calls inside calls. The workers refuse a pipe in a pipe.
const DEEPEST: usize = 4;

const IN_A_SHELL: &str = "A shell command must not call a function with the iii command line: call \
the function itself.";
pub(super) const OTHER_WAY: &str =
    "It may use the iii command line for something other than one plain call.";
pub(super) const UNNAMED: &str =
    "The name of a command in it is known only when it runs: it may be the iii command line.";

/// A call as it will run.
#[derive(Debug, Clone, Copy)]
pub(super) struct Called<'a> {
    pub function_id: &'a str,
    pub namespace: &'a str,
    pub payload: &'a Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Judged {
    Runs,
    Asks(Asks),
    /// Why, for the agent.
    Refused(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Asks {
    /// Every time, whatever the person said before.
    pub each: bool,
    /// The call itself is asked about, not only what it makes.
    pub itself: bool,
    /// What it makes that is asked about, as the person reads it.
    pub inside: Vec<String>,
}

/// Judge `call` as the agent's own, or, `from_outside`, as one that reaches
/// its function through another program: a shell, a worker.
pub(super) fn judged(
    policy: &CompiledPolicy,
    call: Called,
    always: &[String],
    from_outside: bool,
) -> Judged {
    at_depth(policy, call, always, from_outside, 0)
}

/// What the policy says of the function alone, whatever it is given; `Err`: it
/// is refused.
pub(super) fn itself(
    policy: &CompiledPolicy,
    id: &str,
    namespace: &str,
    always: &[String],
    from_outside: bool,
) -> Result<Asks, String> {
    let asks = |itself, each| Asks {
        each,
        itself,
        inside: Vec::new(),
    };
    if agents_never_call(id) {
        return Err(never(id));
    }
    match policy.verdict(namespace, id) {
        Verdict::Refuse => Err(format!(
            "{id} is not allowed in this conversation. Tell the person if you need it; do not \
             look for another way."
        )),
        // They reach the harness as the person's own: a sub-agent or a message
        // without this conversation's limits.
        _ if from_outside && is_harness_control(id) => Ok(asks(true, true)),
        Verdict::Run => Ok(asks(false, false)),
        Verdict::Ask { each } if allowed_here(each, always, id, namespace) => {
            Ok(asks(false, false))
        }
        Verdict::Ask { each } => Ok(asks(true, each)),
    }
}

fn at_depth(
    policy: &CompiledPolicy,
    call: Called,
    always: &[String],
    from_outside: bool,
    depth: usize,
) -> Judged {
    let Called {
        function_id: id,
        namespace,
        payload,
    } = call;
    if let Some(reason) = own_records(id, payload) {
        return Judged::Refused(reason.into());
    }
    let mut asks = match itself(policy, id, namespace, always, from_outside) {
        Ok(asks) => asks,
        Err(reason) => return Judged::Refused(reason),
    };
    for inner in inside(call) {
        let (named, judged) = match inner {
            Inside::Unread(what) => (what.to_string(), Judged::Asks(Asks::default())),
            Inside::Refused(reason) => return Judged::Refused(reason.into()),
            Inside::Call(_) if depth == DEEPEST => {
                return Judged::Refused("Too many calls inside one another.".into());
            }
            Inside::Call(inner) => {
                let named = function_name(&inner.function_id, &inner.namespace);
                let call = Called {
                    function_id: &inner.function_id,
                    namespace: &inner.namespace,
                    payload: &inner.payload,
                };
                let judged = match (inner.landing.as_deref(), inner.elsewhere) {
                    (Some(landing), _) if hides(&inner.function_id, landing) => {
                        match is_state(&inner.function_id) {
                            true => Judged::Refused(format!(
                                "The scope {named} writes must be written in its own payload."
                            )),
                            false => Judged::Asks(Asks::default()),
                        }
                    }
                    (_, false) => at_depth(policy, call, always, true, depth + 1),
                    // This policy speaks of this engine's functions.
                    (_, true) => match at_depth(policy, call, always, true, depth + 1) {
                        Judged::Refused(reason) => Judged::Refused(reason),
                        _ => Judged::Asks(Asks::default()),
                    },
                };
                (named, judged)
            }
        };
        match judged {
            Judged::Runs => {}
            Judged::Refused(reason) => return Judged::Refused(reason),
            Judged::Asks(inner) => {
                asks.each = true;
                let itself = inner.itself || inner.inside.is_empty();
                for name in itself.then_some(named).into_iter().chain(inner.inside) {
                    if !asks.inside.contains(&name) {
                        asks.inside.push(name);
                    }
                }
            }
        }
    }
    match asks.itself || asks.each {
        true => Judged::Asks(asks),
        false => Judged::Runs,
    }
}

/// Calls inside one another, deeper than anybody looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooDeep;

/// The first thing `look` finds in what `call` runs on this engine, as far as
/// its payload says: the call itself, then each one it makes, with where another
/// step's result lands in its payload. What can't be read is left out.
pub(super) fn find<T>(
    call: Called,
    look: &mut dyn FnMut(Called, Option<&str>) -> Option<T>,
) -> Result<Option<T>, TooDeep> {
    find_at_depth(call, None, 0, look)
}

fn find_at_depth<T>(
    call: Called,
    landing: Option<&str>,
    depth: usize,
    look: &mut dyn FnMut(Called, Option<&str>) -> Option<T>,
) -> Result<Option<T>, TooDeep> {
    if let Some(found) = look(call, landing) {
        return Ok(Some(found));
    }
    // On the machine an old mesh writes before it, its calls run there.
    let machine = call.function_id.strip_suffix(bare(call.function_id));
    if !matches!(machine, Some("" | "engine::")) {
        return Ok(None);
    }
    for inner in inside(call) {
        let Inside::Call(inner) = inner else { continue };
        if inner.elsewhere {
            continue;
        }
        if depth == DEEPEST {
            return Err(TooDeep);
        }
        let call = Called {
            function_id: &inner.function_id,
            namespace: &inner.namespace,
            payload: &inner.payload,
        };
        let found = find_at_depth(call, inner.landing.as_deref(), depth + 1, look)?;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

enum Inside {
    Call(Inner),
    /// It makes one, and which can't be read: what the card says of it.
    Unread(&'static str),
    Refused(&'static str),
}

struct Inner {
    function_id: String,
    namespace: String,
    payload: Value,
    /// Where another step's result lands in its payload: a JSON pointer.
    landing: Option<String>,
    /// It runs on another engine.
    elsewhere: bool,
}

const A_STEP: &str = "a step that can't be read";
const A_COMMAND: &str = "the iii command line";
const AN_AGENT: &str = "an agent";

fn inside(call: Called) -> Vec<Inside> {
    let Called {
        function_id,
        namespace,
        payload,
    } = call;
    let named = |value: &Value, id: &str, input: &str| {
        let function_id = value[id].as_str().filter(|id| !id.trim().is_empty())?;
        let named = value["namespace"].as_str();
        Some(Inner {
            function_id: function_id.to_string(),
            namespace: named
                .filter(|ns| !ns.trim().is_empty())
                .unwrap_or(namespace)
                .to_string(),
            payload: value[input].clone(),
            landing: None,
            elsewhere: false,
        })
    };
    let one = |inner: Option<Inner>| vec![inner.map_or(Inside::Unread(A_STEP), Inside::Call)];
    let steps = |list: &Value| -> Vec<Inner> {
        let steps = list.as_array().into_iter().flatten();
        let steps: Vec<_> = steps
            .map(|step| named(step, "function", "payload"))
            .collect();
        steps.into_iter().flatten().collect()
    };
    let all = |list: &Value, steps: Vec<Inner>| -> Vec<Inside> {
        let read = list
            .as_array()
            .is_some_and(|list| list.len() == steps.len());
        let unread = (!read).then_some(Inside::Unread(A_STEP));
        steps.into_iter().map(Inside::Call).chain(unread).collect()
    };
    match bare(function_id) {
        "fp::pipe" => {
            let list = &payload["through"];
            let steps = list.as_array().into_iter().flatten().enumerate();
            let steps = steps.filter_map(|(at, step)| {
                let mut inner = named(step, "function", "payload")?;
                // The first step gets no other's result.
                let into = step["into"].as_str().unwrap_or("/value");
                inner.landing = (at > 0).then(|| into.to_string());
                Some(inner)
            });
            all(list, steps.collect())
        }
        "fp::batch" => all(&payload["calls"], steps(&payload["calls"])),
        "cron::schedules::create" | "cron::schedules::update" => match &payload["target"] {
            Value::Null => Vec::new(),
            target if target["agent"].is_null() => one(named(target, "function_id", "input")),
            _ => vec![Inside::Unread(AN_AGENT)],
        },
        "queue::enqueue" => one(named(payload, "function_id", "data")),
        "bridge.invoke" | "bridge.invoke_async" => {
            let mut inner = named(payload, "function_id", "data");
            if let Some(inner) = &mut inner {
                inner.elsewhere = true;
            }
            one(inner)
        }
        "shell::exec" | "shell::exec_bg" => {
            match shell::written(payload).map(|line| shell::read(&line)) {
                None | Some(Reading::Elsewhere | Reading::Help) => Vec::new(),
                Some(Reading::Unnamed) => {
                    vec![Inside::Unread("a command whose name can't be read")]
                }
                Some(Reading::Tangled) => vec![Inside::Refused(IN_A_SHELL)],
                Some(Reading::Other) => {
                    let line = shell::written(payload).unwrap_or_default();
                    let mut never = shell::named(&line).into_iter();
                    match never.any(|id| agents_never_call(&id)) {
                        true => vec![Inside::Refused(IN_A_SHELL)],
                        false => vec![Inside::Unread(A_COMMAND)],
                    }
                }
                Some(Reading::Call(call)) => vec![Inside::Call(Inner {
                    payload: call.payload(),
                    namespace: call.namespace().to_string(),
                    function_id: call.function_id,
                    landing: None,
                    elsewhere: false,
                })],
            }
        }
        _ => Vec::new(),
    }
}

/// The function's own id, without the machine an old mesh writes before it
/// (or the `engine::` of the engine's own `queue::enqueue`).
fn bare(function_id: &str) -> &str {
    const THESE: [&str; 9] = [
        "bridge.invoke",
        "bridge.invoke_async",
        "queue::enqueue",
        "fp::pipe",
        "fp::batch",
        "cron::schedules::create",
        "cron::schedules::update",
        "shell::exec",
        "shell::exec_bg",
    ];
    let known = THESE.into_iter().find(|id| {
        let machine = function_id.strip_suffix(id);
        machine.is_some_and(|machine| machine.ends_with("::"))
    });
    known.unwrap_or(function_id)
}

fn is_state(function_id: &str) -> bool {
    super::state_function(function_id).is_some()
}

/// Whether what lands at `landing` changes what these limits read in the
/// payload of `function_id`.
fn hides(function_id: &str, landing: &str) -> bool {
    let read: &[&str] = match bare(function_id) {
        "shell::exec" | "shell::exec_bg" => &["command", "args", "env", "stdin"],
        "cron::schedules::create" | "cron::schedules::update" => &["target"],
        "bridge.invoke" | "bridge.invoke_async" | "queue::enqueue" => &["function_id", "data"],
        id if is_state(id) => &["scope"],
        _ => return false,
    };
    let field = landing.split('/').nth(1).unwrap_or_default();
    let field = field.replace("~1", "/").replace("~0", "~");
    field.is_empty() || read.contains(&field.as_str())
}
