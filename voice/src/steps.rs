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
//! A connection has its functions only for part of its life, and a step can
//! come before and after. One that comes back sends the calls that waited, then
//! its name, and gets its functions with that: until then it looks like a phone
//! that has just connected. So the first call of any connection waits for
//! [`SETTLE`]. One that goes away loses its functions first, and is still counted
//! as having them ([`Seen::Unclear`]). And one that has left has no name, like a
//! client that never says one: its worker has to say who left ([`Steps::left`]).
//!
//! Nothing here is about queues: another worker can take this file as it is.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::Caller;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::time::Instant;

/// What only the worker that runs steps has.
const RUN_STEPS: [&str; 2] = ["fp::batch", "fp::pipe"];
/// How its functions begin, and its name as long as nobody changes it.
const STEPS_WORKER: &str = "fp";
const WORKER_INFO_FN: &str = "engine::workers::info";
const LIST_WORKERS_FN: &str = "engine::workers::list";
/// How long a connection may take from its first call here to having its name
/// and its functions. On fps that come back it took 2 ms, and 15 ms on a machine
/// that was busy. A person doesn't notice it.
const SETTLE: Duration = Duration::from_millis(60);
/// An engine that is slow to answer is as slow with the connection: it gets this
/// many times what the answer took, when that is more.
const SLOWER: u32 = 20;
/// How long it is looked for when it isn't where it said, and how often.
const GIVE_UP: Duration = Duration::from_millis(300);
const PAUSE: Duration = Duration::from_millis(20);
/// A call waits no longer than this for an engine that doesn't answer.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Past this many connections, those that are of no more use are forgotten.
const MANY: usize = 1_000;

/// Tells a step's call from the others.
#[derive(Clone)]
pub struct Steps {
    iii: Arc<IIIClient>,
    known: Known,
}

/// By connection.
type Known = Arc<Mutex<HashMap<String, Memory>>>;

#[derive(Clone, Copy)]
struct Memory {
    /// When it first called, or left.
    first: Instant,
    /// Whether it runs steps, once it has functions.
    told: Option<bool>,
    left: Option<Instant>,
}

/// What the engine says of a connection at one moment.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    /// It runs steps.
    Runs,
    /// It has functions, and none that runs steps.
    Others,
    /// It has no functions: a phone, a browser, an `iii call`.
    Bare,
    /// It isn't there, or has no process and didn't say its name when it called:
    /// the engine tells of those by their name only.
    Missing,
    /// It is going away, has another name by now, or the engine doesn't answer.
    Unclear,
}

impl Steps {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            known: Known::default(),
        }
    }

    /// Takes note that `connection` left: the `worker_id` of a
    /// `worker_disconnected`, from the engine's `on-workers-changed`. A worker
    /// that doesn't pass it on answers a step whose fp came back and left again
    /// before it said its name.
    pub fn left(&self, connection: &str) {
        note(&self.known, connection, |memory| {
            memory.left = Some(Instant::now());
        });
    }

    /// Whether the call that is being answered is a step. `None` when that
    /// can't be told: the caller is gone, or the engine doesn't answer.
    ///
    /// It asks nothing for a call made from another function, and for a
    /// connection it knows to have functions. Otherwise it asks once, and the
    /// first call of a connection waits for [`SETTLE`] before.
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
    // The engine stamps every call a connection makes. Without a stamp it is
    // the engine's own, for an observer, or an engine from before the stamps.
    let caller = caller.unwrap_or_default();
    if caller.worker_name.as_deref() == Some(STEPS_WORKER) {
        return Some(true);
    }
    // The function a call was made from, as its SDK says it. An older SDK
    // doesn't, and `fp::batch` leaves it out.
    if let Some(from) = caller.function_id {
        return Some(from.split("::").next() == Some(STEPS_WORKER));
    }
    let Some(connection) = caller.worker_id else {
        return Some(false);
    };
    let memory = note(known, &connection, |_| {});
    if memory.told.is_some() {
        return memory.told;
    }
    let name = caller.worker_name.as_deref();
    let lookup = async {
        tokio::time::sleep_until(memory.first + SETTLE).await;
        look_until_told(&connection, name, memory.first, ask).await
    };
    let (step, has_functions) = tokio::time::timeout(LOOKUP_TIMEOUT, lookup).await.ok()??;
    let memory = note(known, &connection, |memory| {
        // One without functions may still get them.
        memory.told = memory.told.or(has_functions.then_some(step));
    });
    if name.is_none() && !has_functions && memory.left.is_some() {
        return None;
    }
    Some(step)
}

/// Writes down what is new of `connection`, and gives what is known of it.
fn note(known: &Known, connection: &str, new: impl FnOnce(&mut Memory)) -> Memory {
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    if known.len() >= MANY && !known.contains_key(connection) {
        // A call that is being looked up needs to know who left meanwhile.
        let recent = |at: Instant| at.elapsed() < LOOKUP_TIMEOUT;
        known.retain(|_, memory| memory.left.is_none_or(recent));
        if known.len() >= MANY {
            known.retain(|_, memory| memory.left.is_some() || recent(memory.first));
        }
    }
    let memory = known.entry(connection.to_string()).or_insert(Memory {
        first: Instant::now(),
        told: None,
        left: None,
    });
    new(memory);
    *memory
}

/// Whether `connection` runs steps, and whether it has functions. `name` is
/// what it was called when it made the call, `first` when it first called.
async fn look_until_told<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    name: Option<&str>,
    first: Instant,
    ask: impl Fn(&'static str, Value) -> Answer,
) -> Option<(bool, bool)> {
    let started = Instant::now();
    loop {
        let asked = Instant::now();
        let seen = look(connection, name, &ask).await;
        let settled = first.elapsed() >= asked.elapsed() * SLOWER;
        match (seen, name) {
            (Seen::Runs, _) => return Some((true, true)),
            // What runs steps has its functions by now, and its own name.
            (Seen::Others | Seen::Bare, _) | (Seen::Missing, None) if settled => {
                return Some((false, seen == Seen::Others));
            }
            (Seen::Unclear, _) | (Seen::Missing, Some(_)) if started.elapsed() >= GIVE_UP => {
                return None;
            }
            _ => tokio::time::sleep(PAUSE).await,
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
            // What runs steps says its name together with its process.
            return Seen::Others;
        }
        let who = json!({ "name": now["name"], "namespace": now["namespace"] });
        return under(connection, who, ask).await.unwrap_or(Seen::Unclear);
    }
    // A connection without a process isn't listed.
    let Some(name) = name else {
        return Seen::Missing;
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
    let runs_steps = functions.iter().any(|function| {
        let id = function["function_id"].as_str();
        id.is_some_and(|id| RUN_STEPS.contains(&id))
    });
    if runs_steps {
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

    fn leaves(known: &Known, connection: &str) {
        note(known, connection, |memory| {
            memory.left = Some(Instant::now())
        });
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

    fn nameless(id: &'static str) -> Connection {
        Connection {
            name: None,
            ..screen(id, "")
        }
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
            let answer = if function_id == LIST_WORKERS_FN {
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

    fn from(id: &str, name: &str, function_id: &str) -> Option<Caller> {
        by(id, Some(name)).map(|caller| Caller {
            function_id: Some(function_id.to_string()),
            ..caller
        })
    }

    /// What an ordinary call finds, with fp on the engine and without it: it
    /// always gets its answer, and waits for it the first time only.
    #[tokio::test(start_paused = true)]
    async fn an_ordinary_call_is_answered_and_when() {
        type Case<'a> = (
            &'a str,
            Option<Caller>,
            Box<dyn Fn(u128) -> Vec<Connection>>,
            u64,
        );
        let cases: Vec<Case> = vec![
            (
                "a phone that said its name",
                by("c", Some("phone")),
                Box::new(|_| vec![screen("c", "phone")]),
                60,
            ),
            (
                "one whose call came before the engine had its name",
                by("c", None),
                Box::new(|ms| {
                    vec![if ms < 5 {
                        nameless("c")
                    } else {
                        screen("c", "phone")
                    }]
                }),
                60,
            ),
            (
                "one that never says a name",
                by("c", None),
                Box::new(|_| vec![nameless("c")]),
                60,
            ),
            (
                "one that is back while its old connection is there",
                by("c", Some("phone")),
                Box::new(|ms| {
                    let old = (ms < 70).then(|| screen("c-old", "phone"));
                    old.into_iter().chain([screen("c", "phone")]).collect()
                }),
                80,
            ),
            (
                "`iii call`, while others run",
                by("c", Some("iii-cli:call")),
                Box::new(|_| {
                    let other = |id| program(id, "iii-cli:call", &[]);
                    vec![other("c-1"), other("c-2"), other("c"), other("c-3")]
                }),
                60,
            ),
            (
                "a phone with somebody else's name, in another namespace",
                by("c", Some("phone")),
                Box::new(|_| {
                    let here = program("c-shop", "shop", &["shop::x"]);
                    let same = program("c-other", "phone", &["phone::x"]);
                    vec![
                        same,
                        within("shop", here),
                        within("shop", screen("c", "phone")),
                    ]
                }),
                60,
            ),
            (
                "a worker",
                by("c", Some("harness")),
                Box::new(|_| vec![program("c", "harness", &["harness::send"])]),
                60,
            ),
            (
                "a worker's function, which has nothing to look up",
                from("c", "harness", "harness::send"),
                Box::new(|_| vec![]),
                0,
            ),
            ("the engine", None, Box::new(|_| vec![]), 0),
        ];
        for (who, caller, at, first) in cases {
            for fp in [false, true] {
                let there = |ms| {
                    let mut there = at(ms);
                    there.extend(fp.then(|| program("c-fp", "fp", FP)));
                    there
                };
                let (known, ask) = (Known::default(), engine(there));
                for wait in [first, 0] {
                    let called = Instant::now();
                    let told = tell(caller.clone(), &known, &ask).await;
                    assert_eq!(told, Some(false), "{who}, fp: {fp}");
                    let waited = called.elapsed();
                    assert_eq!(waited, Duration::from_millis(wait), "{who}, fp: {fp}");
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
            fn(u128) -> Vec<Connection>,
            Option<bool>,
        );
        let cases: [Case; 14] = [
            (
                "under its own name",
                by("c", Some("fp")),
                |_| vec![],
                Some(true),
            ),
            (
                "by the function it calls from",
                from("c", "helper", "fp::pipe"),
                |_| vec![],
                Some(true),
            ),
            (
                "under another name",
                by("c", Some("helper")),
                |_| vec![program("c", "helper", FP)],
                Some(true),
            ),
            (
                "renamed again since it called",
                by("c", Some("helper")),
                |_| vec![program("c", "another", FP)],
                Some(true),
            ),
            (
                "with a phone's name",
                by("c", Some("phone")),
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
                |ms| match ms {
                    0..15 => vec![nameless("c")],
                    15..18 => vec![program("c", "helper", &[])],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back, by its name, without its functions",
                by("c", Some("helper")),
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
                |ms| vec![program("c", "helper", if ms < 15 { SOME } else { FP })],
                Some(true),
            ),
            (
                "back, with a name of its own choice first, as a phone says it",
                by("c", Some("phone")),
                |ms| match ms {
                    0..15 => vec![screen("c", "phone")],
                    _ => vec![program("c", "helper", FP)],
                },
                Some(true),
            ),
            (
                "back as fp, with a call from before",
                by("c", None),
                |_| vec![program("c", "fp", &[])],
                Some(true),
            ),
            (
                "leaving, its functions gone first",
                by("c", Some("helper")),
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
                |_| vec![program("c-other", "other", &["other::x"])],
                None,
            ),
            (
                "gone, and a phone has the name now",
                by("c", Some("phone")),
                |_| vec![screen("c-phone", "phone")],
                None,
            ),
            (
                "back, and a phone's name in the meantime",
                by("c", Some("phone")),
                |ms| {
                    let own = if ms < 100 { "phone" } else { "helper" };
                    vec![screen("c-phone", "phone"), program("c", own, FP)]
                },
                Some(true),
            ),
        ];
        for (when, caller, at, step) in cases {
            let told = tell(caller, &Known::default(), engine(at)).await;
            assert_eq!(told, step, "{when}");
        }
    }

    /// It came back, sent what waited and left before it said its name. For the
    /// engine that is a screen that never said one.
    #[tokio::test(start_paused = true)]
    async fn who_left_without_a_name_is_not_answered() {
        for when in [0, 20] {
            let known = Known::default();
            let gone = async {
                tokio::time::sleep(Duration::from_millis(when)).await;
                leaves(&known, "c");
            };
            let told = tell(by("c", None), &known, engine(|_| vec![]));
            assert_eq!(tokio::join!(gone, told).1, None, "left after {when} ms");
        }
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

    /// A machine that is busy is late with everything: with the answer, and with
    /// the functions of a connection that is back.
    #[tokio::test(start_paused = true)]
    async fn a_slow_engine_gets_more_time() {
        let at = |ms| vec![program("c", "helper", if ms < 150 { &[] } else { FP })];
        let quick = engine(at);
        let slow = |function_id: &'static str, payload: Value| {
            let answer = quick(function_id, payload);
            async {
                tokio::time::sleep(Duration::from_millis(9)).await;
                answer.await
            }
        };
        let told = tell(by("c", Some("helper")), &Known::default(), slow).await;
        assert_eq!(told, Some(true));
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
        let len = || known.lock().unwrap().len();
        let works = engine(|_| vec![program("c-harness", "harness", &["harness::send"])]);
        let harness = || by("c-harness", Some("harness"));
        assert_eq!(tell(harness(), &known, works).await, Some(false));
        let nobody = || engine(|_| vec![]);
        // Many come and go while a call of one that left is looked up.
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
        // Those that called once and are there still, or left unsaid.
        for n in 0..MANY {
            note(&known, &format!("phone-{n}"), |_| {});
        }
        tokio::time::sleep(LOOKUP_TIMEOUT).await;
        note(&known, "one more phone", |_| {});
        assert_eq!(len(), 1);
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
        for name in [None, Some("helper")] {
            let known = Known::default();
            assert_eq!(tell(by("c", name), &known, fails).await, None);
            assert_eq!(tell(by("c", name), &known, hangs).await, None);
            assert_eq!(tell(by("c", name), &known, always_renamed).await, None);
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
