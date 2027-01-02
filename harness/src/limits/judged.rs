//! What a policy that asks says of one call, and of every call its payload
//! names plainly: the steps of `fp::pipe` and `fp::batch`, what a schedule
//! or a queued message calls, what a bridge calls on another engine, what a command of iii's shell
//! does with the `iii` command line. They run with the authority of the worker
//! that makes them, so nobody else asks about them. The strictest wins.
//!
//! What a program, a workflow's agents or a saved schedule call is not in the
//! payload: such a function belongs in the policy's `ask_each`.

use serde_json::{Map, Value};

use super::shell::{self, Reading};
use super::{
    allowed_here, function_of, never, never_called, persons_own, writes_files, writes_state,
};
use crate::call_card::function_name;
use crate::clients::engine::{SCAFFOLD_WORKER, resolve_namespace};
use crate::functions::observe::{COMPOSE_ADD_ID, agents_never_call, is_harness_control};
use crate::policy::{CompiledPolicy, Verdict};

/// Calls inside calls. The workers refuse a pipe in a pipe.
const DEEPEST: usize = 4;
const TOO_DEEP: &str = "Too many calls inside one another.";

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
    if never_called(id) {
        return Err(never(id));
    }
    if from_outside && let Some(reason) = links_a_card(id) {
        return Err(reason);
    }
    match policy.verdict(namespace, id) {
        Verdict::Refuse => Err(not_allowed(id)),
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

/// Why a shell command is refused that calls `id`, which the policy denies.
pub(super) fn denied_in_a_command(id: &str) -> String {
    format!(
        "The command was not run: {id} is denied in this conversation, also when the iii command \
         line calls it. A project's own engine is named with `--engine`. Tell the person if you \
         need it; do not look for another way."
    )
}

pub(super) fn not_allowed(id: &str) -> String {
    format!(
        "{id} is not allowed in this conversation. Tell the person if you need it; do not look \
         for another way."
    )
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
    if let Some(reason) = persons_own(id, payload) {
        return Judged::Refused(reason);
    }
    let mut asks = match itself(policy, id, namespace, always, from_outside) {
        Ok(asks) => asks,
        Err(reason) => return Judged::Refused(reason),
    };
    for inner in inside(call) {
        let scaffold = match &inner {
            Inside::Call(inner) => inner.started_by.clone(),
            _ => None,
        };
        let (named, judged) = match inner {
            Inside::Unread(what) => (what.to_string(), Judged::Asks(Asks::default())),
            Inside::Refused(reason) => return Judged::Refused(reason.into()),
            Inside::Call(_) if depth == DEEPEST => {
                return Judged::Refused(TOO_DEEP.into());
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
                            true => Judged::Refused(unwritten_scope(&named)),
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
            Judged::Refused(reason) => {
                return Judged::Refused(match &scaffold {
                    Some(scaffold) => starts_a_worker(scaffold),
                    None => reason,
                });
            }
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

/// [`persons_own`], of `call` and of what [`inside`] and [`among`] read of it,
/// and among that what no agent calls and what has to say whose it is. What can't
/// be read is for the policy ([`judged`]), or for approval-gate. `in_folder`: the
/// call carries the conversation's folder, without which none writes files.
pub(super) fn persons_only(call: Called, in_folder: bool, depth: usize) -> Option<String> {
    let function_id = call.function_id;
    if let Some(reason) = persons_own(function_id, call.payload) {
        return Some(reason);
    }
    if !in_folder && writes_files(function_id) {
        return Some(format!(
            "{function_id} was not called: only a call of your own, or a step of your own \
             fp::pipe or fp::batch, writes files in this conversation's folder. Call it yourself."
        ));
    }
    let in_folder = in_folder && matches!(bare(function_id), "fp::pipe" | "fp::batch");
    makes(call).into_iter().find_map(|inner| {
        if depth == DEEPEST {
            return Some(TOO_DEEP.into());
        }
        let id = &inner.function_id;
        if agents_never_call(id) {
            return Some(never(id));
        }
        // It would be anybody's: fp and code-runner refuse them too.
        let of_one = |function: &str| function == "open" || function.starts_with("widgets::");
        if function_of("cockpit::", id).is_some_and(of_one) {
            return Some(format!(
                "{id} was not called: a call inside another doesn't say which conversation \
                 makes it. Call it yourself."
            ));
        }
        if let Some(reason) = links_a_card(id).or_else(|| links_items(id)) {
            return Some(reason);
        }
        let landing = inner.landing.as_deref();
        if writes_state(id) && landing.is_some_and(|landing| hides(id, landing)) {
            return Some(unwritten_scope(&function_name(id, &inner.namespace)));
        }
        let call = Called {
            function_id: id,
            namespace: &inner.namespace,
            payload: &inner.payload,
        };
        persons_only(call, in_folder, depth + 1)
    })
}

/// The first function that `call` has another call make and `is` says yes to, at
/// every depth that [`judged`] doesn't refuse, as far as they can be read.
pub(super) fn carried(call: Called, is: fn(&str) -> bool) -> Option<String> {
    fn at(call: Called, is: fn(&str) -> bool, depth: usize) -> Option<String> {
        let made = (depth < DEEPEST).then(|| makes(call));
        made.into_iter().flatten().find_map(|inner| {
            let call = Called {
                function_id: &inner.function_id,
                namespace: &inner.namespace,
                payload: &inner.payload,
            };
            match is(&inner.function_id) {
                true => Some(inner.function_id.clone()),
                false => at(call, is, depth + 1),
            }
        })
    }
    at(call, is, 0)
}

/// A call that another one makes on this engine.
pub(super) struct Made {
    pub inner: Inner,
    pub by: By,
}

/// What makes it, and so how it is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    /// A pipe or a batch, as a step: by the whole policy.
    Step,
    /// A command that is plainly one `iii call`: by what the policy denies.
    Command,
    /// A queue, later, where nobody judges it: by the whole policy, and by
    /// approval-gate.
    Queue,
}

/// The calls that `call` makes as a pipe, a batch or a shell command, and at
/// every depth what it, or a call its payload names, puts in a queue, with those
/// that they make there. `Err`: why `call` is refused, when something queued
/// calls a function that can't be read, or a step starts a worker in another
/// stack.
pub(super) fn made(call: Called) -> Result<Vec<Made>, String> {
    // `by`: what makes `call`; the agent's own is judged as a step is.
    fn gather(
        call: Called,
        landing: Option<&str>,
        by: Option<By>,
        depth: usize,
        found: &mut Vec<Made>,
    ) -> Result<(), String> {
        let by = match (bare(call.function_id), by) {
            (QUEUE, _) | (_, Some(By::Queue)) => Some(By::Queue),
            ("fp::pipe" | "fp::batch", by) => by,
            ("shell::exec" | "shell::exec_bg", Some(_)) if is_plain(call) => Some(By::Command),
            _ => None,
        };
        // Of the deepest call too: only what it makes is not read any more.
        if by == Some(By::Queue) && calls_unread(call, landing) {
            return Err(format!(
                "which function `{}` would call can't be read, and a queue calls only what can: \
                 write its name in the message, or make the call from a turn",
                call.function_id
            ));
        }
        if depth == DEEPEST {
            return Ok(());
        }
        for inner in makes(call) {
            let call = Called {
                function_id: &inner.function_id,
                namespace: &inner.namespace,
                payload: &inner.payload,
            };
            let landing = inner.landing.as_deref();
            gather(call, landing, by, depth + 1, found)?;
            if let Some(by) = by.filter(|_| !inner.elsewhere) {
                let (id, namespace) = (&inner.function_id, &inner.namespace);
                let starts = also_calls(id, &inner.payload, landing).is_some();
                if starts && in_another_stack(id, namespace) {
                    return Err(format!("{}. {FILES_ONLY}", starts_elsewhere(id)));
                }
                found.push(Made { inner, by });
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    gather(call, None, Some(By::Step), 0, &mut found)
        .map_err(|reason| format!("{} was not called: {reason}.", call.function_id))?;
    Ok(found)
}

/// Whether the payload of `call` leaves out which function it calls: an agent
/// says it, or another step's result, which lands at `landing`.
fn calls_unread(call: Called, landing: Option<&str>) -> bool {
    let agent = |inner: &Inside| matches!(inner, Inside::Unread(AN_AGENT));
    inside(call).iter().any(agent)
        || landing.is_some_and(|landing| names_a_call(call.function_id, call.payload, landing))
}

/// Whether what lands at `landing` in `payload` says which function
/// `function_id` calls.
fn names_a_call(function_id: &str, payload: &Value, landing: &str) -> bool {
    let mut parts = landing.splitn(3, '/').skip(1);
    let field = parts.next().unwrap_or_default();
    let named: &[&str] = match bare(function_id) {
        "fp::pipe" => &["through"],
        "fp::batch" => &["calls"],
        "cron::schedules::create" | "cron::schedules::update" => &["target"],
        QUEUE if field == "data" => {
            let landing = format!("/{}", parts.next().unwrap_or_default());
            let inner = payload["function_id"].as_str();
            return inner.is_some_and(|id| names_a_call(id, &payload["data"], &landing));
        }
        QUEUE => &["function_id", "namespace"],
        _ => return false,
    };
    field.is_empty() || named.contains(&field)
}

/// Whether all that `call` makes is read from its payload.
fn is_plain(call: Called) -> bool {
    let inside = inside(call);
    inside.iter().all(|inner| matches!(inner, Inside::Call(_)))
}

/// The calls that `call` makes, as far as they can be read.
fn makes(call: Called) -> Vec<Inner> {
    let made = inside(call).into_iter().flat_map(|inner| match inner {
        Inside::Call(inner) => vec![inner],
        Inside::Unread(_) | Inside::Refused(_) => among(call),
    });
    made.collect()
}

/// Why `id` is refused to a call that reaches it through another program, when
/// it links a card: the harness writes the agent's own chat only into the
/// agent's own call.
pub(super) fn links_a_card(id: &str) -> Option<String> {
    (function_of("harness::", id) == Some("link-card")).then(|| {
        format!(
            "{id} was not called: only a direct call of your own links a card, to your own chat, \
             not a shell command or a call inside another."
        )
    })
}

/// [`links_a_card`], for what links pull requests, issues and tickets. Only of an
/// iii agent's own calls: another harness's agent names its chat in a shell.
fn links_items(id: &str) -> Option<String> {
    matches!(function_of("harness::", id), Some("link" | "unlink")).then(|| {
        format!(
            "{id} was not called: only a direct call of your own links or unlinks items, and in \
             your own chat, not a shell command or a call inside another."
        )
    })
}

fn unwritten_scope(named: &str) -> String {
    format!("The scope {named} writes must be written in its own payload.")
}

enum Inside {
    Call(Inner),
    /// It makes one, and which can't be read: what the card says of it.
    Unread(&'static str),
    Refused(&'static str),
}

pub(super) struct Inner {
    pub function_id: String,
    pub namespace: String,
    pub payload: Value,
    /// Where another step's result lands in its payload: a JSON pointer.
    landing: Option<String>,
    /// It runs on another engine.
    elsewhere: bool,
    /// The scaffold that makes this call by itself ([`also_calls`]).
    pub started_by: Option<String>,
}

/// How a scaffold is called that starts no worker.
pub(crate) const FILES_ONLY: &str =
    "Write `start: false` in its payload to have it write the files only";

/// The function that a call of `function_id` has its worker call besides, with
/// that worker's authority, unless its payload says not to: `coder::scaffold-worker`
/// adds what it writes to the stack. The one reading of it, for a call of the
/// agent's own and for one inside another. `landing`: where another step's
/// result lands in the payload, whatever is written there.
pub(crate) fn also_calls(
    function_id: &str,
    payload: &Value,
    landing: Option<&str>,
) -> Option<&'static str> {
    let scaffolds = function_of("coder::", function_id) == Some("scaffold-worker");
    let files_only = payload["start"] == Value::Bool(false)
        && !landing.is_some_and(|landing| lands_on(landing, &["start"]));
    (scaffolds && !files_only).then_some(COMPOSE_ADD_ID)
}

/// Whether a scaffold called in `namespace` adds its worker to another stack
/// than this harness's: the one its own ide runs in, for which this
/// conversation's policy and grants of `compose::add` were not judged.
pub(crate) fn in_another_stack(scaffold: &str, namespace: &str) -> bool {
    scaffold != SCAFFOLD_WORKER || namespace != resolve_namespace(scaffold, None)
}

/// Why no call that an agent set up is a scaffold that starts there.
pub(crate) fn starts_elsewhere(scaffold: &str) -> String {
    format!("{scaffold} in another namespace can't start its worker from this conversation")
}

/// Why a call inside another is refused that is a scaffold, for the call it
/// makes itself.
pub(super) fn starts_a_worker(scaffold: &str) -> String {
    format!(
        "{scaffold} was not called: it starts the worker it writes with {COMPOSE_ADD_ID}, which is \
         not allowed in this conversation. {FILES_ONLY}."
    )
}

const A_STEP: &str = "a step that can't be read";
const A_COMMAND: &str = "the iii command line";
const AN_AGENT: &str = "an agent";

/// The calls that the payload of `call` says it makes, and those that they make
/// by themselves ([`also_calls`]).
fn inside(call: Called) -> Vec<Inside> {
    let mut inside = named_in(call);
    let started = inside.iter().filter_map(|inner| {
        let Inside::Call(scaffold) = inner else {
            return None;
        };
        let (id, landing) = (&scaffold.function_id, scaffold.landing.as_deref());
        let started = also_calls(id, &scaffold.payload, landing)?;
        Some(Inside::Call(Inner {
            function_id: started.to_string(),
            namespace: match in_another_stack(id, &scaffold.namespace) {
                true => scaffold.namespace.clone(),
                false => resolve_namespace(started, None),
            },
            payload: Value::Object(Map::new()),
            landing: None,
            elsewhere: scaffold.elsewhere,
            started_by: Some(id.clone()),
        }))
    });
    let started: Vec<_> = started.collect();
    inside.extend(started);
    inside
}

fn named_in(call: Called) -> Vec<Inside> {
    let Called {
        function_id,
        namespace,
        payload,
    } = call;
    // The queue calls there what names no namespace, wherever it is itself.
    let namespace = match bare(function_id) {
        QUEUE => "default",
        _ => namespace,
    };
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
            started_by: None,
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
            let mut inner = steps(list);
            let into = list
                .as_array()
                .into_iter()
                .flatten()
                .map(|step| &step["into"]);
            // The first step gets no other's result.
            for (step, into) in inner.iter_mut().zip(into).skip(1) {
                step.landing = Some(into.as_str().unwrap_or("/value").to_string());
            }
            all(list, inner)
        }
        "fp::batch" => all(&payload["calls"], steps(&payload["calls"])),
        "cron::schedules::create" | "cron::schedules::update" => match &payload["target"] {
            Value::Null => Vec::new(),
            target if target["agent"].is_null() => one(named(target, "function_id", "input")),
            _ => vec![Inside::Unread(AN_AGENT)],
        },
        QUEUE => one(named(payload, "function_id", "data")),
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
                    let refused = |id: String| {
                        never_called(&id)
                            || links_a_card(&id).is_some()
                            || links_items(&id).is_some()
                    };
                    match never.any(refused) {
                        true => vec![Inside::Refused(IN_A_SHELL)],
                        false => vec![Inside::Unread(A_COMMAND)],
                    }
                }
                Some(Reading::Call(call)) => vec![Inside::Call(typed(call))],
            }
        }
        _ => Vec::new(),
    }
}

/// The calls of a shell command that is not plainly one, as far as they can be
/// read.
fn among(call: Called) -> Vec<Inner> {
    if !matches!(bare(call.function_id), "shell::exec" | "shell::exec_bg") {
        return Vec::new();
    }
    let calls = shell::written(call.payload).map(|line| shell::calls(&line));
    calls.into_iter().flatten().map(typed).collect()
}

fn typed(call: shell::Call) -> Inner {
    Inner {
        payload: call.payload(),
        namespace: call.namespace().to_string(),
        function_id: call.function_id,
        landing: None,
        elsewhere: false,
        started_by: None,
    }
}

const QUEUE: &str = "queue::enqueue";

/// The functions that make other calls, which [`inside`] reads.
pub(super) const CARRIERS: [&str; 9] = [
    "bridge.invoke",
    "bridge.invoke_async",
    QUEUE,
    "fp::pipe",
    "fp::batch",
    "cron::schedules::create",
    "cron::schedules::update",
    "shell::exec",
    "shell::exec_bg",
];

/// The function's own id, without the machine an old mesh writes before it
/// (or the `engine::` of the engine's own `queue::enqueue`).
fn bare(function_id: &str) -> &str {
    let known = CARRIERS.into_iter().find(|id| {
        let machine = function_id.strip_suffix(id);
        machine.is_some_and(|machine| machine.ends_with("::"))
    });
    known.unwrap_or(function_id)
}

fn is_state(function_id: &str) -> bool {
    function_of("state::", function_id).is_some()
}

/// Whether what these limits read, or the harness adds, by the name of its
/// field is given in a list instead. No agent needs that form.
pub(super) fn by_place(function_id: &str, payload: &Value) -> bool {
    let id = bare(function_id);
    let families = ["configuration::", "state::", "coder::", "shell::"];
    let named = CARRIERS.contains(&id)
        || families
            .iter()
            .any(|family| function_of(family, id).is_some());
    let holds_a_list = |calls: &Value| {
        let mut calls = calls.as_array().into_iter().flatten();
        calls.any(Value::is_array)
    };
    let inside = match id {
        "fp::pipe" => holds_a_list(&payload["through"]),
        "fp::batch" => holds_a_list(&payload["calls"]),
        "cron::schedules::create" | "cron::schedules::update" => {
            payload["target"].is_array() || payload["target"]["agent"].is_array()
        }
        _ => false,
    };
    inside || (named && !payload.is_object() && !payload.is_null())
}

/// Whether what lands at `landing` changes what these limits read in the
/// payload of `function_id`.
fn hides(function_id: &str, landing: &str) -> bool {
    let read: &[&str] = match bare(function_id) {
        "shell::exec" | "shell::exec_bg" => &["command", "args", "env", "stdin"],
        "cron::schedules::create" | "cron::schedules::update" => &["target"],
        "bridge.invoke" | "bridge.invoke_async" | QUEUE => &["function_id", "data"],
        id if is_state(id) => &["scope"],
        _ => return false,
    };
    lands_on(landing, read)
}

/// Whether what lands at `landing`, a JSON pointer, changes one of `fields`: it
/// lands there, in it, or takes the place of the whole payload.
fn lands_on(landing: &str, fields: &[&str]) -> bool {
    let field = landing.split('/').nth(1).unwrap_or_default();
    let field = field.replace("~1", "/").replace("~0", "~");
    field.is_empty() || fields.contains(&field.as_str())
}
