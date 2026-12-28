//! Whether a call is a step of `fp::pipe` or `fp::batch`.
//!
//! fp makes the calls of a step as itself, past what the rules say of the agent
//! that wrote it. It refuses the functions it knows of, and one that is older
//! than a function doesn't: so a worker refuses its own.
//!
//! A worker's name says nothing: a step can register its worker under another
//! one. The engine stamps each call with the connection it came through, which
//! keeps its id, and one answer of the engine has a connection's id and its
//! functions together. So a name that changes while this looks is noticed, and
//! it looks again.
//!
//! A connection has its functions only for part of its life, and its call can come
//! at any moment of it. So a call isn't told by what there is when it comes: it
//! waits for what is missing. What is heard of a connection is its name
//! ([`Steps::came`]), its functions (the engine lists them) and that it left
//! ([`Steps::left`]); the call can come before, between or after these.
//!
//! | Heard of its connection            | The call                                                  |
//! |------------------------------------|-----------------------------------------------------------|
//! | no name, with functions or without | waits for the name up to [`NAMED_BY`], then refused       |
//! | a name and no functions            | waits for them up to [`SETTLE`], then answered: a phone   |
//! | both, whichever came first         | refused if they run steps, else answered after [`SETTLE`] |
//! | that it left                       | refused, unless a call before it was told                 |
//!
//! `a_call_gets_the_same_in_every_order` goes through all of them. [`SETTLE`]
//! counts from the name or from the connection's first call, whichever is later.
//!
//! The orders that happen, by the code of the SDKs and of the engine:
//!
//! - Name, functions, call: Node, the browser, and Rust from 0.28 on, each time
//!   they connect.
//! - Functions, call, name: Rust up to 0.27, Go and Python, with the calls that
//!   waited for the connection. The engine keeps the functions until the name, so
//!   the call finds neither. Whoever wrote the steps decides how much is sent
//!   before the name: no short wait is enough.
//! - Name, call, functions: Rust, when a connection breaks while it sends what
//!   waited. What is left of that goes ahead of the functions on the next one.
//!   Here the clock decides: when what is in between takes longer than [`SETTLE`]
//!   to send, from some 60 MB on between programs of one machine, the call is
//!   answered.
//! - A call and no name: a client without an SDK.
//! - Left, call: the engine tells who left apart from the calls. It takes the
//!   functions away first, and still counts them ([`Seen::Unclear`]).
//!
//! The worker passes on what the engine tells, from `on-workers-changed`. When many
//! come and go at once the engine drops what an observer can't hold. For a name
//! it didn't tell, this asks. Nothing can be asked about who left, so the worker
//! observes that apart from the rest.
//!
//! Nothing here is about queues: another worker can take this file as it is.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::Caller;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::{OnceCell, Semaphore};
use tokio::time::Instant;

/// What only the worker that runs steps has.
const RUN_STEPS: [&str; 2] = ["fp::batch", "fp::pipe"];
/// How its functions begin, and its name as long as nobody changes it.
const STEPS_WORKER: &str = "fp";
const WORKER_INFO_FN: &str = "engine::workers::info";
const LIST_WORKERS_FN: &str = "engine::workers::list";
const LIST_FUNCTIONS_FN: &str = "engine::functions::list";
/// How long the engine may take to give a connection that has a name its
/// functions, and to say that one has left. On fps that come back it took 2 ms,
/// and 15 ms on a machine that was busy. A person doesn't notice it.
const SETTLE: Duration = Duration::from_millis(60);
/// An engine that is slow to answer is as slow with that: it gets this many
/// times what the answer took when that is more, up to `LONGEST`.
const SLOWER: u32 = 20;
const LONGEST: Duration = Duration::from_secs(2);
/// A call that came before its connection's name waits no longer than this for it.
const NAMED_BY: Duration = Duration::from_secs(5);
/// A connection that isn't where it said is looked for again after this long,
/// then after twice as long, and so on.
const PAUSE: Duration = Duration::from_millis(20);
const LOOKS: u32 = 5;
/// Lookups at once. More of them only make the engine slow for each other, and
/// each would take that for a slow engine.
const AT_ONCE: usize = 16;
/// The engine has this long to answer a look. The wait for a turn isn't in it: a
/// late answer is better than none.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Past this many connections, those that are of no more use are forgotten.
const MANY: usize = 1_000;

/// Tells a step's call from the others.
#[derive(Clone)]
pub struct Steps {
    iii: Arc<IIIClient>,
    known: Arc<Known>,
}

struct Known {
    connections: Mutex<HashMap<String, Memory>>,
    turns: Semaphore,
}

impl Default for Known {
    fn default() -> Self {
        Self {
            connections: Mutex::default(),
            turns: Semaphore::new(AT_ONCE),
        }
    }
}

#[derive(Clone)]
struct Memory {
    /// When it said its name or first called, whichever was later.
    since: Instant,
    came: bool,
    called: bool,
    /// Whether it runs steps, once it has functions.
    told: Option<bool>,
    left: Option<Instant>,
    /// The lookup that is going on, for the calls it made under this name.
    asking: Option<(Option<String>, Arc<OnceCell<Told>>)>,
}

/// Whether a connection runs steps, and whether it has functions. `None` when
/// that can't be told.
type Told = Option<(bool, bool)>;

/// What the engine says of a connection at one moment.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    /// It runs steps.
    Runs,
    /// It has functions, and none that runs steps.
    Others,
    /// It has no functions: a phone, a browser, an `iii call`.
    Bare,
    /// It isn't where its name says.
    Missing,
    /// It called before it said its name and has no process, so the engine only
    /// tells that it doesn't run steps: a page that calls as it opens, or one
    /// that has left.
    Unnamed,
    /// It is going away, has another name by now, or the engine doesn't answer.
    Unclear,
}

impl Steps {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            known: Arc::default(),
        }
    }

    /// Takes note that `connection` has said its name and has its functions: the
    /// `worker_id` of a `worker_metadata_updated`, from the engine's
    /// `on-workers-changed`. A worker that doesn't pass it on refuses the calls
    /// that a page makes before it says its name.
    pub fn came(&self, connection: &str) {
        comes(&self.known, connection);
    }

    /// Takes note that `connection` left: the `worker_id` of a
    /// `worker_disconnected`, from the same, with an observer for that event
    /// alone. A worker that doesn't pass it on answers a step whose fp came back,
    /// without its process, and left again.
    pub fn left(&self, connection: &str) {
        leaves(&self.known, connection);
    }

    /// Whether the call that is being answered is a step. `None` when that
    /// can't be told: the caller is gone, or the engine doesn't answer.
    ///
    /// It asks nothing for a call made from another function, and for a
    /// connection it knows to have functions. Otherwise it asks the engine, for
    /// a connection's first call after [`SETTLE`]. When the engine is slow to
    /// answer it asks again later: after up to [`LONGEST`], and the time of two
    /// answers.
    pub async fn is_step(&self) -> Option<bool> {
        let caller = iii_sdk::current_invocation().and_then(|invocation| invocation.caller);
        let ask = |function_id: &'static str, payload: Value| {
            let iii = self.iii.clone();
            async move {
                let request = CallRequest {
                    function_id: function_id.to_string(),
                    payload,
                    action: None,
                    timeout_ms: Some(LOOKUP_TIMEOUT.as_millis() as u64),
                };
                iii.call(request).await.ok()
            }
        };
        tell(caller, &self.known, ask).await
    }

    /// An error when the call that is being answered, of this worker's function
    /// `id`, is a step. Also when that can't be told: a person can press again,
    /// and a step must not get through.
    pub async fn refuse(&self, id: &str) -> Result<(), Error> {
        let step = self.is_step().await;
        if step.is_none() {
            // Whoever left without waiting for the answer reads it nowhere else.
            tracing::warn!(function_id = id, "refused: the engine didn't say who calls");
        }
        verdict(id, step)
    }
}

fn verdict(id: &str, step: Option<bool>) -> Result<(), Error> {
    match step {
        Some(false) => Ok(()),
        Some(true) => Err(Error::Handler(format!(
            "{id} is not supported as a step: it would run as {STEPS_WORKER}, past the rule \
             that says who may call it. Call it directly"
        ))),
        None => Err(Error::Handler(format!(
            "{id} did nothing: the engine didn't say who calls it, and a step of fp::pipe or \
             fp::batch may not. Try again"
        ))),
    }
}

async fn tell<Answer: Future<Output = Option<Value>>>(
    caller: Option<Caller>,
    known: &Known,
    ask: impl Fn(&'static str, Value) -> Answer,
) -> Option<bool> {
    let caller = caller.unwrap_or_default();
    if caller.worker_name.as_deref() == Some(STEPS_WORKER) {
        return Some(true);
    }
    // The function a call was made from, as its SDK says it. An older SDK
    // doesn't, and `fp::batch` leaves it out.
    if let Some(from) = caller.function_id {
        return Some(from.split("::").next() == Some(STEPS_WORKER));
    }
    // The engine stamps every call a connection makes, and says of an observer's
    // call what function it is for. One that says neither can't be told.
    let connection = caller.worker_id?;
    // Calls made together, as a page does when it opens, share one lookup.
    let name = caller.worker_name;
    let mut lookup = Arc::default();
    let memory = note(known, &connection, |memory| {
        // It may have said its name long ago and still be sending its functions.
        if !memory.called {
            memory.since = Instant::now();
            memory.called = true;
        }
        match &memory.asking {
            _ if memory.told.is_some() => {}
            Some((under, going)) if *under == name => lookup = going.clone(),
            _ => memory.asking = Some((name.clone(), lookup.clone())),
        }
    });
    if memory.told.is_some() {
        return memory.told;
    }
    let name = name.as_deref();
    let look = || look_until_told(&connection, name, known, ask);
    let told = *lookup.get_or_init(look).await;
    note(known, &connection, |memory| {
        // The next call asks again: one without functions may still get them.
        let this = |(_, going): &mut (_, Arc<_>)| Arc::ptr_eq(going, &lookup);
        memory.asking.take_if(this);
        if let Some((step, true)) = told {
            memory.told = Some(step);
        }
    });
    told.map(|(step, _)| step)
}

fn comes(known: &Known, connection: &str) {
    note(known, connection, |memory| {
        // One that says another name later has its functions already.
        if !memory.came {
            memory.since = Instant::now();
            memory.came = true;
        }
    });
}

fn leaves(known: &Known, connection: &str) {
    note(known, connection, |memory| {
        memory.left = Some(Instant::now())
    });
}

/// Writes down what is new of `connection`, and gives what is known of it.
fn note(known: &Known, connection: &str, new: impl FnOnce(&mut Memory)) -> Memory {
    let known = known.connections.lock();
    let mut known = known.unwrap_or_else(PoisonError::into_inner);
    if known.len() >= MANY && !known.contains_key(connection) {
        // A call that is being looked up needs to know who left meanwhile, and one
        // of who has just left may still come. What was told is for as long as
        // the connection is there.
        let recent = |at: Instant| at.elapsed() < LOOKUP_TIMEOUT;
        known.retain(|_, memory| memory.asking.is_some() || memory.left.is_none_or(recent));
        if known.len() >= MANY {
            known.retain(|_, memory| {
                memory.asking.is_some() || memory.told.is_some() || recent(memory.since)
            });
        }
    }
    let memory = known.entry(connection.to_string()).or_insert(Memory {
        since: Instant::now(),
        came: false,
        called: false,
        told: None,
        left: None,
        asking: None,
    });
    new(memory);
    memory.clone()
}

/// `name` is what `connection` was called when it made the call.
async fn look_until_told<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    name: Option<&str>,
    known: &Known,
    ask: impl Fn(&'static str, Value) -> Answer,
) -> Told {
    let now = || note(known, connection, |_| {});
    let look = async || {
        let _turn = known.turns.acquire().await;
        // Nobody waits for the answer, and others wait for the turn.
        if now().left.is_some() {
            return None;
        }
        // What it takes is counted from its turn: the wait for that says nothing
        // of the engine, and the connection grows older in it.
        let asked = Instant::now();
        let look = look(connection, name, &ask);
        let seen = tokio::time::timeout(LOOKUP_TIMEOUT, look).await.ok()?;
        let settle = (asked.elapsed() * SLOWER).clamp(SETTLE, LONGEST);
        Some((seen, settle))
    };
    let called = Instant::now();
    let mut again = SETTLE;
    while name.is_none() && !now().came {
        if now().left.is_some() || called.elapsed() >= NAMED_BY {
            return None;
        }
        if called.elapsed() < again {
            tokio::time::sleep(PAUSE).await;
            continue;
        }
        again *= 3;
        if let (Seen::Runs | Seen::Others | Seen::Bare, _) = look().await? {
            // The engine lists it, so it has said its name.
            comes(known, connection);
        }
    }
    tokio::time::sleep_until(now().since + SETTLE).await;
    let mut looks = 0;
    loop {
        let (seen, settle) = look().await?;
        match seen {
            Seen::Runs => return Some((true, true)),
            Seen::Others | Seen::Bare | Seen::Unnamed => {
                // What runs steps has its functions by then.
                let settled = now().since + settle;
                if Instant::now() < settled {
                    tokio::time::sleep_until(settled).await;
                    continue;
                }
                if seen == Seen::Unnamed {
                    // If it has left, that is heard by then.
                    tokio::time::sleep(settle).await;
                    if now().left.is_some() {
                        return None;
                    }
                }
                return Some((false, seen == Seen::Others));
            }
            Seen::Unclear | Seen::Missing => {
                looks += 1;
                if looks == LOOKS {
                    return None;
                }
                tokio::time::sleep(PAUSE * 2_u32.pow(looks - 1)).await;
            }
        }
    }
}

async fn look<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    name: Option<&str>,
    ask: &impl Fn(&'static str, Value) -> Answer,
) -> Seen {
    if let Some(name) = name
        && let Some(seen) = under(connection, json!({ "name": name }), ask).await
    {
        return seen;
    }
    // It has another name by now, or the name is also somebody else's: of every
    // `iii call`, or of a worker in the namespace the engine looks in first.
    let Some(listed) = ask(LIST_WORKERS_FN, json!({})).await else {
        return Seen::Unclear;
    };
    let Some(workers) = listed["workers"].as_array() else {
        return Seen::Unclear;
    };
    if let Some(now) = workers.iter().find(|worker| worker["id"] == connection) {
        if now["name"] == STEPS_WORKER {
            return Seen::Runs;
        }
        if now["function_count"] == 0 {
            return Seen::Bare;
        }
        if now["name"].is_null() {
            return among_steps(connection, Seen::Others, ask).await;
        }
        let who = json!({ "name": now["name"], "namespace": now["namespace"] });
        return under(connection, who, ask).await.unwrap_or(Seen::Unclear);
    }
    // A connection without a process isn't listed.
    let Some(name) = name else {
        return among_steps(connection, Seen::Unnamed, ask).await;
    };
    let namespaces: BTreeSet<&str> = workers
        .iter()
        .filter_map(|worker| worker["namespace"].as_str())
        .collect();
    for namespace in namespaces {
        let who = json!({ "name": name, "namespace": namespace });
        if let Some(seen) = under(connection, who, ask).await {
            return seen;
        }
    }
    Seen::Missing
}

/// Looks for `connection` among those that run steps, when the engine doesn't
/// tell its functions: a step can register its worker without a name or without
/// a process. `other` is what it is when it is none of them.
async fn among_steps<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    other: Seen,
    ask: &impl Fn(&'static str, Value) -> Answer,
) -> Seen {
    let which = json!({ "prefix": format!("{STEPS_WORKER}::"), "include_internal": true });
    let Some(listed) = ask(LIST_FUNCTIONS_FN, which).await else {
        return Seen::Unclear;
    };
    let Some(functions) = listed["functions"].as_array() else {
        return Seen::Unclear;
    };
    for function in functions.iter().filter(|function| runs_steps(function)) {
        let who = json!({ "name": function["worker_name"], "namespace": function["namespace"] });
        match ask(WORKER_INFO_FN, who).await {
            Some(found) if found["worker"]["id"] == connection => return Seen::Runs,
            Some(found) if found["worker"]["id"].is_string() => {}
            // It has no name either, or another one by now.
            _ => return Seen::Unclear,
        }
    }
    other
}

fn runs_steps(function: &Value) -> bool {
    let id = function["function_id"].as_str();
    id.is_some_and(|id| RUN_STEPS.contains(&id))
}

/// What the engine has under a name, if that is `connection`.
async fn under<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    who: Value,
    ask: &impl Fn(&'static str, Value) -> Answer,
) -> Option<Seen> {
    let found = ask(WORKER_INFO_FN, who).await?;
    (found["worker"]["id"] == connection).then(|| seen(&found))
}

/// What an answer of [`WORKER_INFO_FN`] says of its worker.
fn seen(found: &Value) -> Seen {
    let Some(functions) = found["functions"].as_array() else {
        return Seen::Unclear;
    };
    if functions.iter().any(runs_steps) {
        Seen::Runs
    } else if found["worker"]["function_count"] != functions.len() {
        // It is going away: its functions are gone already, and still counted.
        Seen::Unclear
    } else if functions.is_empty() {
        Seen::Bare
    } else {
        Seen::Others
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const FP: &[&str] = &["fp::batch", "fp::get", "fp::pipe"];

    /// A connection as the engine has it at one moment.
    #[derive(Clone, Copy)]
    struct Connection {
        id: &'static str,
        name: Option<&'static str>,
        namespace: &'static str,
        pid: Option<u32>,
        functions: &'static [&'static str],
        /// More than `functions` while it goes away.
        count: usize,
    }

    /// A phone or a browser.
    fn screen(id: &'static str, name: &'static str) -> Connection {
        Connection {
            pid: None,
            ..program(id, name, &[])
        }
    }

    fn program(
        id: &'static str,
        name: &'static str,
        functions: &'static [&'static str],
    ) -> Connection {
        Connection {
            id,
            name: Some(name),
            namespace: "default",
            pid: Some(7),
            functions,
            count: functions.len(),
        }
    }

    fn unnamed(connection: Connection) -> Connection {
        Connection {
            name: None,
            ..connection
        }
    }

    /// Before it says its name. Its functions wait for that.
    fn arriving(id: &'static str) -> Connection {
        unnamed(screen(id, ""))
    }

    fn within(namespace: &'static str, connection: Connection) -> Connection {
        Connection {
            namespace,
            ..connection
        }
    }

    /// The engine as it answers: `at` gives its connections some time after it
    /// was made, in the order it looks through them.
    fn engine(
        at: impl Fn(u128) -> Vec<Connection>,
    ) -> impl Fn(&'static str, Value) -> std::future::Ready<Option<Value>> {
        let start = Instant::now();
        move |function_id, payload| {
            let there = at(start.elapsed().as_millis());
            let row = |c: &Connection| {
                json!({ "id": c.id, "name": c.name, "namespace": c.namespace, "pid": c.pid,
                    "function_count": c.count })
            };
            let answer = if function_id == LIST_FUNCTIONS_FN {
                assert_eq!(payload["prefix"], "fp::");
                let rows = there.iter().flat_map(|c| {
                    let ids = c.functions.iter().filter(|id| id.starts_with("fp::"));
                    ids.map(|id| {
                        json!({ "function_id": id, "namespace": c.namespace,
                            "worker_name": c.name.unwrap_or_default() })
                    })
                });
                Some(json!({ "functions": rows.collect::<Vec<_>>() }))
            } else if function_id == LIST_WORKERS_FN {
                let listed = there.iter().filter(|c| c.pid.is_some());
                Some(json!({ "workers": listed.map(row).collect::<Vec<_>>() }))
            } else {
                let named = |c: &&Connection| c.name.is_some_and(|name| payload["name"] == name);
                let mut places: Vec<_> = there.iter().filter(named).map(|c| c.namespace).collect();
                places.sort_unstable();
                places.dedup();
                let place = match payload["namespace"].as_str() {
                    Some(place) => Some(place),
                    None if places.contains(&"default") => Some("default"),
                    None if places.len() == 1 => Some(places[0]),
                    None => None,
                };
                let mut found = there.iter().filter(named);
                let found = found.find(|c| Some(c.namespace) == place);
                found.map(|c| {
                    let rows = c.functions.iter().map(|id| json!({ "function_id": id }));
                    json!({ "worker": row(c), "functions": rows.collect::<Vec<_>>() })
                })
            };
            std::future::ready(answer)
        }
    }

    fn by(id: &str, name: Option<&str>) -> Option<Caller> {
        Some(Caller {
            worker_id: Some(id.to_string()),
            worker_name: name.map(str::to_string),
            ..Caller::default()
        })
    }

    /// What a call of `c` gets, and after how many ms, when the engine tells of
    /// it `came` ms after the call.
    async fn told_of(
        caller: Option<Caller>,
        came: Option<u64>,
        known: &Known,
        ask: impl Fn(&'static str, Value) -> std::future::Ready<Option<Value>>,
    ) -> (Option<bool>, u128) {
        let called = Instant::now();
        let told = async {
            let told = tell(caller, known, ask).await;
            (told, called.elapsed().as_millis())
        };
        let heard = async {
            if let Some(ms) = came {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                comes(known, "c");
            }
        };
        tokio::join!(told, heard).0
    }

    fn from(id: &str, name: &str, function_id: &str) -> Option<Caller> {
        by(id, Some(name)).map(|caller| Caller {
            function_id: Some(function_id.to_string()),
            ..caller
        })
    }

    /// As the engine calls the function of an observer: it has no connection.
    fn for_observer(function_id: &str) -> Option<Caller> {
        Some(Caller {
            worker_name: Some("iii-engine".to_string()),
            function_id: Some(function_id.to_string()),
            ..Caller::default()
        })
    }

    /// What an ordinary call finds, with fp on the engine and without it: it
    /// always gets its answer, and waits for it the first time only.
    #[tokio::test(start_paused = true)]
    async fn an_ordinary_call_is_answered_and_when() {
        type Case<'a> = (
            &'a str,
            Option<Caller>,
            Option<u64>,
            fn(u128) -> Vec<Connection>,
            [u128; 2],
        );
        const PHONE: fn(u128) -> Vec<Connection> = |_| vec![screen("c", "phone")];
        const WORKER: fn(u128) -> Vec<Connection> =
            |_| vec![program("c", "harness", &["harness::send"])];
        let cases: [Case; 13] = [
            (
                "a phone that was there before this worker",
                by("c", Some("phone")),
                None,
                PHONE,
                [60, 0],
            ),
            (
                "a phone that has just come",
                by("c", Some("phone")),
                Some(0),
                PHONE,
                [60, 0],
            ),
            (
                "one whose call came before its name",
                by("c", None),
                Some(5),
                |ms| match ms {
                    0..5 => vec![arriving("c")],
                    _ => vec![screen("c", "phone")],
                },
                [125, 60],
            ),
            (
                "one with a lot to send before its name",
                by("c", None),
                Some(3_000),
                |ms| match ms {
                    0..3_000 => vec![arriving("c")],
                    _ => vec![screen("c", "phone")],
                },
                [3_120, 60],
            ),
            (
                "a program the engine didn't tell of",
                by("c", None),
                None,
                |_| vec![program("c", "job", &[])],
                [120, 0],
            ),
            (
                "a program that called before its name",
                by("c", None),
                Some(5),
                |_| vec![program("c", "job", &[])],
                [65, 0],
            ),
            (
                "one that is back while its old connection is there",
                by("c", Some("phone")),
                None,
                |ms| {
                    let old = (ms < 70).then(|| screen("c-old", "phone"));
                    old.into_iter().chain([screen("c", "phone")]).collect()
                },
                [80, 0],
            ),
            (
                "`iii call`, while others run",
                by("c", Some("iii-cli:call")),
                Some(0),
                |_| {
                    let other = |id| program(id, "iii-cli:call", &[]);
                    vec![other("c-1"), other("c-2"), other("c"), other("c-3")]
                },
                [60, 0],
            ),
            (
                "a phone with somebody else's name, in another namespace",
                by("c", Some("phone")),
                None,
                |_| {
                    let here = program("c-shop", "shop", &["shop::x"]);
                    let same = program("c-other", "phone", &["phone::x"]);
                    vec![
                        same,
                        within("shop", here),
                        within("shop", screen("c", "phone")),
                    ]
                },
                [60, 0],
            ),
            ("a worker", by("c", Some("harness")), None, WORKER, [60, 0]),
            (
                "a worker that never says a name",
                by("c", None),
                Some(0),
                |_| vec![unnamed(program("c", "", &["shop::x"]))],
                [60, 0],
            ),
            (
                "a worker's function, which has nothing to look up",
                from("c", "harness", "harness::send"),
                None,
                |_| vec![],
                [0, 0],
            ),
            (
                "the engine, for an observer",
                for_observer("orders::paid"),
                None,
                |_| vec![],
                [0, 0],
            ),
        ];
        for (who, caller, came, at, waits) in cases {
            for fp in [false, true] {
                let there = |ms| {
                    let mut there = at(ms);
                    there.extend(fp.then(|| program("c-fp", "fp", FP)));
                    there
                };
                let (known, ask) = (Known::default(), engine(there));
                for (came, waits) in [(came, waits[0]), (None, waits[1])] {
                    let told = told_of(caller.clone(), came, &known, &ask).await;
                    assert_eq!(told, (Some(false), waits), "{who}, fp: {fp}");
                }
            }
        }
        // A name from long ago says nothing of what is sent with the first call.
        let known = Known::default();
        comes(&known, "c");
        tokio::time::sleep(LONGEST).await;
        for wait in [60, 0] {
            let told = told_of(by("c", Some("phone")), None, &known, engine(PHONE)).await;
            assert_eq!(told, (Some(false), wait));
        }
    }

    /// The table at the top of this file. Each line is what is heard of a
    /// connection, in that order; its call is put before, between and after.
    #[tokio::test(start_paused = true)]
    async fn a_call_gets_the_same_in_every_order() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Heard {
            Name,
            Functions,
            Left,
        }
        use Heard::*;
        const ANSWERED: Option<bool> = Some(false);
        const REFUSED: Option<bool> = Some(true);
        /// Nobody can say who called, so it is refused too.
        const UNKNOWN: Option<bool> = None;
        // What is heard; the call when the functions run steps, and when they don't.
        // The worker can hear that it left before the rest of it.
        let table: [(&[Heard], _, _); 16] = [
            (&[], UNKNOWN, UNKNOWN),
            (&[Functions], UNKNOWN, UNKNOWN),
            (&[Name], ANSWERED, ANSWERED),
            (&[Name, Functions], REFUSED, ANSWERED),
            (&[Functions, Name], REFUSED, ANSWERED),
            (&[Left], UNKNOWN, UNKNOWN),
            (&[Functions, Left], UNKNOWN, UNKNOWN),
            (&[Name, Left], UNKNOWN, UNKNOWN),
            (&[Name, Functions, Left], UNKNOWN, UNKNOWN),
            (&[Functions, Name, Left], UNKNOWN, UNKNOWN),
            (&[Left, Name], UNKNOWN, UNKNOWN),
            (&[Left, Functions], UNKNOWN, UNKNOWN),
            (&[Left, Name, Functions], UNKNOWN, UNKNOWN),
            (&[Left, Functions, Name], UNKNOWN, UNKNOWN),
            (&[Name, Left, Functions], UNKNOWN, UNKNOWN),
            (&[Functions, Left, Name], UNKNOWN, UNKNOWN),
        ];
        // What came before the call may be long ago; the rest is on its way.
        let gaps = [(1, 1), (1, 19), (1_000, 1), (1_000, 19)];
        for (heard, steps, others) in table {
            for (functions, wanted) in [(FP, steps), (&["shop::x"], others)] {
                for (before, after) in gaps {
                    for call in 0..=heard.len() {
                        // The ms at which each is heard, and the call is made.
                        let called = call as u64 * before;
                        let at = |n: usize| match n < call {
                            true => n as u64 * before,
                            false => called + (n - call + 1) as u64 * after,
                        };
                        let is = |what, ms| {
                            let n = heard.iter().position(|heard| *heard == what);
                            n.is_some_and(|n| at(n) <= ms)
                        };
                        let known = Known::default();
                        let ask = engine(|ms| match ms as u64 {
                            ms if is(Left, ms) => vec![],
                            // The engine keeps its functions until it has the name.
                            ms if !is(Name, ms) => vec![arriving("c")],
                            ms if !is(Functions, ms) => vec![program("c", "helper", &[])],
                            _ => vec![program("c", "helper", functions)],
                        });
                        let start = Instant::now();
                        let hears = async {
                            for (n, heard) in heard.iter().enumerate() {
                                let when = start + Duration::from_millis(at(n));
                                tokio::time::sleep_until(when).await;
                                match heard {
                                    Name => comes(&known, "c"),
                                    Left => leaves(&known, "c"),
                                    // Nobody says so: it has to be asked for.
                                    Functions => {}
                                }
                            }
                        };
                        let calls = async {
                            tokio::time::sleep(Duration::from_millis(called)).await;
                            let name = is(Name, called).then_some("helper");
                            tell(by("c", name), &known, &ask).await
                        };
                        let told = tokio::join!(hears, calls).1;
                        let order = (&heard[..call], "the call", &heard[call..]);
                        assert_eq!(told, wanted, "{order:?}, {before} and {after} ms apart");
                    }
                }
            }
        }
    }

    /// The names a step gives its worker, and what its connection looks like
    /// while it comes and goes.
    #[tokio::test(start_paused = true)]
    async fn a_step_is_told_whatever_its_worker_is_called_and_whenever_it_calls() {
        const SOME: &[&str] = &["fp::get"];
        type Case<'a> = (
            &'a str,
            Option<Caller>,
            Option<u64>,
            fn(u128) -> Vec<Connection>,
            Option<bool>,
        );
        let cases: [Case; 23] = [
            (
                "under its own name",
                by("c", Some("fp")),
                None,
                |_| vec![],
                Some(true),
            ),
            (
                "by the function it calls from",
                from("c", "helper", "fp::pipe"),
                None,
                |_| vec![],
                Some(true),
            ),
            (
                "under another name",
                by("c", Some("helper")),
                None,
                |_| vec![program("c", "helper", FP)],
                Some(true),
            ),
            (
                "of an fp from before `fp::batch`",
                by("c", Some("helper")),
                None,
                |_| vec![program("c", "helper", &["fp::get", "fp::pipe"])],
                Some(true),
            ),
            (
                "of one that has only `fp::batch`",
                by("c", Some("helper")),
                None,
                |_| vec![program("c", "helper", &["fp::batch", "fp::get"])],
                Some(true),
            ),
            (
                "renamed again since it called",
                by("c", Some("helper")),
                None,
                |_| vec![program("c", "another", FP)],
                Some(true),
            ),
            (
                "with a phone's name",
                by("c", Some("phone")),
                None,
                |_| {
                    vec![
                        screen("c-phone", "phone"),
                        within("shop", program("c", "phone", FP)),
                    ]
                },
                Some(true),
            ),
            (
                "back, before it says its name",
                by("c", None),
                Some(18),
                |ms| match ms {
                    0..15 => vec![arriving("c")],
                    15..18 => vec![program("c", "helper", &[])],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back, with a lot to send before its name",
                by("c", None),
                Some(3_000),
                |ms| match ms {
                    0..3_000 => vec![arriving("c")],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back, with more than it is waited for",
                by("c", None),
                Some(9_000),
                |_| vec![arriving("c")],
                None,
            ),
            (
                "back, and the engine doesn't tell of it",
                by("c", None),
                None,
                |ms| match ms {
                    0..2_000 => vec![arriving("c")],
                    2_000..2_010 => vec![program("c", "helper", &[])],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back, with a name from a step, that has no process",
                by("c", None),
                Some(5),
                |_| {
                    vec![Connection {
                        pid: None,
                        ..program("c", "x", FP)
                    }]
                },
                Some(true),
            ),
            (
                "back, with a process from a step, that has no name",
                by("c", None),
                Some(5),
                |_| vec![unnamed(program("c", "", FP))],
                None,
            ),
            (
                "back, with neither",
                by("c", None),
                Some(5),
                |_| {
                    vec![unnamed(Connection {
                        pid: None,
                        ..program("c", "", FP)
                    })]
                },
                None,
            ),
            (
                "back, by its name, without its functions",
                by("c", Some("helper")),
                None,
                |ms| match ms {
                    0..15 => vec![program("c", "helper", &[])],
                    15..18 => vec![program("c", "helper", SOME)],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back, with the first of its functions",
                by("c", Some("helper")),
                None,
                |ms| vec![program("c", "helper", if ms < 15 { SOME } else { FP })],
                Some(true),
            ),
            (
                "back, and its functions later than the engine tells of it",
                by("c", Some("helper")),
                Some(50),
                |ms| vec![program("c", "helper", if ms < 90 { SOME } else { FP })],
                Some(true),
            ),
            (
                "back, with a name of its own choice first, as a phone says it",
                by("c", Some("phone")),
                None,
                |ms| match ms {
                    0..15 => vec![screen("c", "phone")],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back as fp, with a call from before",
                by("c", None),
                Some(5),
                |_| vec![program("c", "fp", &[])],
                Some(true),
            ),
            (
                "leaving, its functions gone first",
                by("c", Some("helper")),
                None,
                |ms| {
                    let leaving = Connection {
                        count: 3,
                        ..program("c", "helper", if ms < 70 { SOME } else { &[] })
                    };
                    if ms < 120 { vec![leaving] } else { vec![] }
                },
                None,
            ),
            (
                "gone",
                by("c", Some("helper")),
                None,
                |_| vec![program("c-other", "other", &["other::x"])],
                None,
            ),
            (
                "gone, and a phone has the name now",
                by("c", Some("phone")),
                None,
                |_| vec![screen("c-phone", "phone")],
                None,
            ),
            (
                "back, and a phone's name in the meantime",
                by("c", Some("phone")),
                None,
                |ms| {
                    let own = if ms < 100 { "phone" } else { "helper" };
                    vec![screen("c-phone", "phone"), program("c", own, FP)]
                },
                Some(true),
            ),
        ];
        for (when, caller, came, at, step) in cases {
            let told = told_of(caller, came, &Known::default(), engine(at)).await;
            assert_eq!(told.0, step, "{when}");
        }
    }

    /// It came back, sent what waited and left. For the engine that is a page
    /// that called before it said its name.
    #[tokio::test(start_paused = true)]
    async fn who_left_without_a_name_is_not_answered() {
        for came in [None, Some(0)] {
            for when in [0, 20, 100] {
                let known = Known::default();
                let gone = async {
                    tokio::time::sleep(Duration::from_millis(when)).await;
                    leaves(&known, "c");
                };
                let told = told_of(by("c", None), came, &known, engine(|_| vec![]));
                let told = tokio::join!(gone, told).1;
                assert_eq!(told.0, None, "came {came:?}, left after {when} ms");
            }
        }
        // Nobody waits for that answer, so the engine isn't asked.
        let asked = AtomicUsize::new(0);
        let asks = async |_: &'static str, _: Value| {
            asked.fetch_add(1, Ordering::SeqCst);
            Some(json!({ "workers": [] }))
        };
        for name in [None, Some("phone")] {
            let known = Known::default();
            comes(&known, "c");
            leaves(&known, "c");
            assert_eq!(tell(by("c", name), &known, asks).await, None);
        }
        assert_eq!(asked.into_inner(), 0);
        // Who was told before is not asked about again: a program may leave
        // without waiting for the answer.
        let known = Known::default();
        let there = engine(|_| vec![program("c", "shop", &["shop::x"])]);
        assert_eq!(
            tell(by("c", Some("shop")), &known, there).await,
            Some(false)
        );
        leaves(&known, "c");
        let gone = engine(|_| vec![]);
        assert_eq!(tell(by("c", Some("shop")), &known, gone).await, Some(false));
    }

    /// `engine`, with every answer `late` ms after it was asked.
    async fn told_late(
        caller: Option<Caller>,
        late: u64,
        at: impl Fn(u128) -> Vec<Connection>,
    ) -> (Option<bool>, u128) {
        let quick = engine(at);
        let called = Instant::now();
        let slow = |function_id: &'static str, payload: Value| {
            let answer = quick(function_id, payload);
            async move {
                tokio::time::sleep(Duration::from_millis(late)).await;
                answer.await
            }
        };
        let told = tell(caller, &Known::default(), slow).await;
        (told, called.elapsed().as_millis())
    }

    /// A machine that is busy is late with everything: with the answer, and with
    /// the functions of a connection that is back.
    #[tokio::test(start_paused = true)]
    async fn a_slow_engine_gets_more_time() {
        for (late, back) in [(9, 150), (250, 1_900), (1_500, 1_900)] {
            let at = move |ms| vec![program("c", "helper", if ms < back { &[] } else { FP })];
            let (told, _) = told_late(by("c", Some("helper")), late, at).await;
            assert_eq!(told, Some(true), "{late} ms late");
        }
    }

    /// And an ordinary call gets its answer, late as it is.
    #[tokio::test(start_paused = true)]
    async fn a_slow_engine_is_waited_for() {
        for (late, answered) in [
            (3, 63),
            (10, 210),
            (100, 2_100),
            (250, 2_250),
            (1_500, 3_500),
            (4_000, 4_060),
        ] {
            let phone = |_| vec![screen("c", "phone")];
            let told = told_late(by("c", Some("phone")), late, phone).await;
            assert_eq!(told, (Some(false), answered), "{late} ms late");
        }
    }

    /// Everybody's screen comes back when the network does. An engine is the
    /// slower the more it is asked at once.
    #[tokio::test(start_paused = true)]
    async fn many_at_once_are_answered_in_turns() {
        let (known, asked) = (Known::default(), AtomicUsize::new(0));
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let ask = async |_: &'static str, who: Value| {
            asked.fetch_add(1, Ordering::SeqCst);
            let others = now.fetch_add(1, Ordering::SeqCst);
            most.fetch_max(others + 1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(1 + others as u64)).await;
            now.fetch_sub(1, Ordering::SeqCst);
            let worker = json!({ "id": who["name"], "function_count": 0 });
            Some(json!({ "worker": worker, "functions": [] }))
        };
        let called = Instant::now();
        let calls = (0..600).map(|n| {
            let phone = format!("phone-{n}");
            tell(by(&phone, Some(&phone)), &known, &ask)
        });
        let told = futures::future::join_all(calls).await;
        assert!(told.iter().all(|told| *told == Some(false)));
        assert_eq!(most.into_inner(), AT_ONCE);
        assert!(asked.into_inner() <= 1_200);
        assert!(called.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn calls_made_together_share_a_lookup() {
        let (known, asked) = (Known::default(), AtomicUsize::new(0));
        let there = engine(|_| vec![screen("c", "phone")]);
        let ask = async |function_id: &'static str, payload: Value| {
            asked.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(1)).await;
            there(function_id, payload).await
        };
        for lookups in 1..3 {
            let calls = (0..5).map(|_| tell(by("c", Some("phone")), &known, &ask));
            let told = futures::future::join_all(calls).await;
            assert_eq!(told, [Some(false); 5]);
            // The next one is a new lookup: it may have functions by then.
            assert_eq!(asked.load(Ordering::SeqCst), lookups);
        }
        // Not with a call made under another name: it is what was looked for.
        let another = tell(by("c", Some("old")), &known, engine(|_| vec![]));
        let own = tell(by("c", Some("phone")), &known, ask);
        assert_eq!(tokio::join!(another, own), (None, Some(false)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_is_remembered_once_it_has_functions() {
        // One without any may still get them, whatever it was told before.
        let known = Known::default();
        let grows = engine(|ms| match ms {
            0..5_000 => vec![program("c", "helper", &[])],
            _ => vec![program("c", "helper", FP)],
        });
        assert_eq!(
            tell(by("c", Some("helper")), &known, &grows).await,
            Some(false)
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            tell(by("c", Some("helper")), &known, &grows).await,
            Some(true)
        );
        // From then on an engine that doesn't answer changes nothing.
        let hangs = async |_: &'static str, _: Value| std::future::pending().await;
        assert_eq!(
            tell(by("c", Some("helper")), &known, hangs).await,
            Some(true)
        );
        let works = engine(|_| vec![program("c-harness", "harness", &["harness::send"])]);
        let harness = || by("c-harness", Some("harness"));
        assert_eq!(tell(harness(), &known, works).await, Some(false));
        assert_eq!(tell(harness(), &known, hangs).await, Some(false));
    }

    #[tokio::test(start_paused = true)]
    async fn who_left_is_forgotten_but_not_while_a_call_is_looked_up() {
        let known = Known::default();
        let len = || known.connections.lock().unwrap().len();
        let works = engine(|_| vec![program("c-harness", "harness", &["harness::send"])]);
        let harness = || by("c-harness", Some("harness"));
        assert_eq!(tell(harness(), &known, works).await, Some(false));
        let nobody = || engine(|_| vec![]);
        // Many come and go while a call of one that left is looked up.
        comes(&known, "c");
        leaves(&known, "c");
        let crowd = async {
            for n in 0..MANY * 2 {
                leaves(&known, &format!("cli-{n}"));
            }
        };
        let told = tell(by("c", None), &known, nobody());
        assert_eq!(tokio::join!(crowd, told).1, None);
        assert!(len() > MANY);
        tokio::time::sleep(LOOKUP_TIMEOUT).await;
        leaves(&known, "one more");
        assert_eq!(len(), 2);
        assert_eq!(tell(harness(), &known, nobody()).await, Some(false));
        // Those that called once and are there still, or left unsaid. What is
        // told of a worker stays.
        for n in 0..MANY {
            note(&known, &format!("phone-{n}"), |_| {});
        }
        tokio::time::sleep(LOOKUP_TIMEOUT).await;
        note(&known, "one more phone", |_| {});
        assert_eq!(len(), 2);
        assert_eq!(tell(harness(), &known, nobody()).await, Some(false));
        // Nor is who left forgotten while its call waits long for a turn.
        let turns = known.turns.acquire_many(AT_ONCE as u32).await.unwrap();
        let crowd = async {
            comes(&known, "c");
            leaves(&known, "c");
            tokio::time::sleep(LOOKUP_TIMEOUT * 2).await;
            for n in 0..MANY * 2 {
                leaves(&known, &format!("cli-{n}"));
            }
            drop(turns);
        };
        let told = tell(by("c", None), &known, nobody());
        assert_eq!(tokio::join!(crowd, told).1, None);
    }

    /// Whatever keeps the engine from saying who calls, a step doesn't get by.
    #[tokio::test(start_paused = true)]
    async fn who_cannot_be_told_is_not_answered() {
        let asked = AtomicUsize::new(0);
        let fails = async |_: &'static str, _: Value| None;
        let hangs = async |_: &'static str, _: Value| std::future::pending().await;
        let always_renamed = |function_id: &'static str, _: Value| {
            let n = asked.fetch_add(1, Ordering::SeqCst);
            let now = json!({ "id": "c", "name": format!("n{n}"), "namespace": "default",
                "function_count": 3 });
            std::future::ready(
                (function_id == LIST_WORKERS_FN).then(|| json!({ "workers": [now] })),
            )
        };
        // An engine whose answers don't have what is looked for in them.
        let says_little = async |function_id: &'static str, _: Value| {
            let worker = json!({ "id": "c", "function_count": 0 });
            (function_id == WORKER_INFO_FN).then(|| json!({ "worker": worker }))
        };
        let says_nothing = async |_: &'static str, _: Value| Some(json!({}));
        let says_workers = async |_: &'static str, _: Value| Some(json!({ "workers": [] }));
        // Without its name it is waited for, and the next call has it.
        let phone = |_| vec![screen("c", "phone")];
        let known = Known::default();
        let unheard = told_of(by("c", None), None, &known, engine(phone)).await;
        assert_eq!(unheard, (None, NAMED_BY.as_millis()));
        let next = told_of(by("c", Some("phone")), None, &known, engine(phone)).await;
        assert_eq!(next, (Some(false), 0));
        // Nothing says who calls: there is nothing to look up, nor to wait for.
        for caller in [None, Some(Caller::default())] {
            let told = told_of(caller, None, &known, engine(phone)).await;
            assert_eq!(told, (None, 0));
        }
        for name in [None, Some("helper")] {
            let known = Known::default();
            comes(&known, "c");
            assert_eq!(tell(by("c", name), &known, fails).await, None);
            let called = Instant::now();
            assert_eq!(tell(by("c", name), &known, hangs).await, None);
            assert_eq!(called.elapsed(), LOOKUP_TIMEOUT);
            assert_eq!(tell(by("c", name), &known, always_renamed).await, None);
            assert_eq!(tell(by("c", name), &known, says_little).await, None);
            assert_eq!(tell(by("c", name), &known, says_nothing).await, None);
            assert_eq!(tell(by("c", name), &known, says_workers).await, None);
            // It is asked for again.
            let there = engine(|_| vec![screen("c", "phone")]);
            assert_eq!(
                tell(by("c", Some("phone")), &known, there).await,
                Some(false)
            );
        }
    }

    #[test]
    fn what_is_refused_says_why() {
        assert!(verdict("shop::pay", Some(false)).is_ok());
        let said = |step| verdict("shop::pay", step).unwrap_err().to_string();
        assert!(said(Some(true)).contains("shop::pay is not supported as a step"));
        assert!(said(None).contains("Try again"));
    }
}
