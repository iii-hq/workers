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
//! Nothing here is about queues: another worker can take this file as it is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::Caller;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// What only the worker that runs steps has.
const RUN_STEPS: [&str; 2] = ["fp::batch", "fp::pipe"];
/// Its name, as long as nobody changes it.
const STEPS_WORKER: &str = "fp";
const WORKER_INFO_FN: &str = "engine::workers::info";
const LIST_WORKERS_FN: &str = "engine::workers::list";
/// A call waits no longer than this to know who makes it.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a connection may change its name while it is looked up.
const LOOKUPS: usize = 3;
/// Connections remembered at once.
const MAX_KNOWN: usize = 1_000;

/// Tells a step's call from the others. Each connection is looked up once: it
/// has its functions before it can be asked to run a step, and keeps its id.
#[derive(Clone)]
pub struct Steps {
    iii: Arc<IIIClient>,
    known: Known,
}

/// By connection, whether it runs steps.
type Known = Arc<Mutex<HashMap<String, bool>>>;

impl Steps {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            known: Known::default(),
        }
    }

    /// An error when the call that is being answered, of this worker's function
    /// `id`, is a step. Also when that can't be told: a person can press again,
    /// and a step must not get through.
    pub async fn refuse(&self, id: &str) -> Result<(), Error> {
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
        verdict(id, is_step(caller, &self.known, ask).await)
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

/// `None` when it can't be told.
async fn is_step<Answer: Future<Output = Option<Value>>>(
    caller: Option<Caller>,
    known: &Known,
    ask: impl Fn(&'static str, Value) -> Answer,
) -> Option<bool> {
    // The engine stamps every call a connection makes. Without a stamp it is
    // the engine's own, for an observer, or an engine from before the stamps.
    let Some(caller) = caller else {
        return Some(false);
    };
    if caller.worker_name.as_deref() == Some(STEPS_WORKER) {
        return Some(true);
    }
    let Some(connection) = caller.worker_id else {
        return Some(false);
    };
    let remembered = |known: &Known| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(&connection).copied()
    };
    if let Some(step) = remembered(known) {
        return Some(step);
    }
    let lookup = runs_steps(&connection, caller.worker_name, ask);
    let step = tokio::time::timeout(LOOKUP_TIMEOUT, lookup).await.ok()??;
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    if known.len() >= MAX_KNOWN {
        known.clear();
    }
    known.insert(connection, step);
    Some(step)
}

/// Whether `connection` has the functions that run steps. `name` is what it was
/// called when it made the call. `None` when the engine doesn't say, when the
/// connection is gone, or when its name changes each time it is looked up.
async fn runs_steps<Answer: Future<Output = Option<Value>>>(
    connection: &str,
    name: Option<String>,
    ask: impl Fn(&'static str, Value) -> Answer,
) -> Option<bool> {
    let mut called = json!({ "name": name });
    for _ in 0..LOOKUPS {
        if called["name"].is_string()
            && let Some(found) = ask(WORKER_INFO_FN, called).await
            && found["worker"]["id"] == connection
        {
            let functions = found["functions"].as_array()?;
            return Some(functions.iter().any(|function| {
                let id = function["function_id"].as_str();
                id.is_some_and(|id| RUN_STEPS.contains(&id))
            }));
        }
        // It has another name by now, or the name is somebody else's in the
        // namespace the engine looks in first.
        let listed = ask(LIST_WORKERS_FN, json!({})).await?;
        let mut workers = listed["workers"].as_array()?.iter();
        let now = workers.find(|worker| worker["id"] == connection)?;
        called = json!({ "name": now["name"], "namespace": now["namespace"] });
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn caller(id: &str, name: &str) -> Option<Caller> {
        Some(Caller {
            worker_id: Some(id.to_string()),
            worker_name: Some(name.to_string()),
            ..Caller::default()
        })
    }

    fn worker(id: &str, name: &str, namespace: &str) -> Value {
        json!({ "id": id, "name": name, "namespace": namespace })
    }

    fn info(id: &str, functions: &[&str]) -> Option<Value> {
        let functions: Vec<Value> = functions
            .iter()
            .map(|id| json!({ "function_id": id }))
            .collect();
        Some(json!({ "worker": { "id": id }, "functions": functions }))
    }

    /// The engine: `c-fp` runs steps and is called `helper` now, `c-phone` is a
    /// person's own screen.
    async fn engine(function_id: &'static str, payload: Value) -> Option<Value> {
        match (function_id, payload["name"].as_str()) {
            (WORKER_INFO_FN, Some("helper")) => info("c-fp", &["fp::get", "fp::pipe"]),
            (WORKER_INFO_FN, Some("phone")) => info("c-phone", &[]),
            (WORKER_INFO_FN, Some("harness")) => info("c-harness", &["harness::send"]),
            (LIST_WORKERS_FN, _) => Some(json!({ "workers": [
                worker("c-fp", "helper", "default"), worker("c-phone", "phone", "default"),
            ]})),
            _ => None,
        }
    }

    #[tokio::test]
    async fn a_step_is_told_by_its_connection_whatever_its_worker_is_called() {
        let known = Known::default();
        for (who, step) in [
            (caller("c-fp", "fp"), true),
            (caller("c-fp", "helper"), true),
            // It changed its name again since it called.
            (caller("c-fp", "another"), true),
            // It took the name that somebody else has now.
            (caller("c-fp", "phone"), true),
            (caller("c-phone", "phone"), false),
            (caller("c-harness", "harness"), false),
            // The engine's own call, and an engine that stamps nothing.
            (
                Some(Caller {
                    worker_name: Some("iii-engine".to_string()),
                    ..Caller::default()
                }),
                false,
            ),
            (None, false),
        ] {
            let forgotten = Known::default();
            let told = is_step(who.clone(), &forgotten, engine).await;
            assert_eq!(told, Some(step), "{who:?}");
            assert_eq!(is_step(who.clone(), &known, engine).await, Some(step));
        }
    }

    #[tokio::test]
    async fn the_same_name_in_another_namespace_is_another_worker() {
        let engine = async |function_id: &'static str, payload: Value| match function_id {
            WORKER_INFO_FN if payload["namespace"] == "project" => info("c-fp", &["fp::batch"]),
            WORKER_INFO_FN => info("c-other", &["other::x"]),
            _ => Some(json!({ "workers": [
                worker("c-other", "helper", "default"), worker("c-fp", "helper", "project"),
            ]})),
        };
        let told = is_step(caller("c-fp", "helper"), &Known::default(), engine).await;
        assert_eq!(told, Some(true));
    }

    /// Whatever keeps the engine from saying who calls, a step doesn't get by.
    #[tokio::test(start_paused = true)]
    async fn who_cannot_be_told_is_refused_and_asked_for_again() {
        let known = Known::default();
        let asked = AtomicUsize::new(0);
        let fails = async |_: &'static str, _: Value| None;
        let hangs = async |_: &'static str, _: Value| std::future::pending().await;
        let is_gone = async |function_id: &'static str, _: Value| {
            (function_id == LIST_WORKERS_FN).then(|| json!({ "workers": [] }))
        };
        let always_renamed = |function_id: &'static str, _: Value| {
            let n = asked.fetch_add(1, Ordering::SeqCst);
            let now = worker("c-fp", &format!("n{n}"), "default");
            std::future::ready(
                (function_id == LIST_WORKERS_FN).then(|| json!({ "workers": [now] })),
            )
        };
        let who = || caller("c-fp", "helper");
        assert_eq!(is_step(who(), &known, fails).await, None);
        assert_eq!(is_step(who(), &known, hangs).await, None);
        assert_eq!(is_step(who(), &known, is_gone).await, None);
        assert_eq!(is_step(who(), &known, always_renamed).await, None);
        // It is asked for again, and remembered once it is known: then an
        // engine that doesn't answer keeps nobody from their own screens.
        assert_eq!(is_step(who(), &known, engine).await, Some(true));
        let phone = || caller("c-phone", "phone");
        assert_eq!(is_step(phone(), &known, engine).await, Some(false));
        assert_eq!(is_step(who(), &known, hangs).await, Some(true));
        assert_eq!(is_step(phone(), &known, hangs).await, Some(false));
    }

    #[test]
    fn what_is_refused_says_why() {
        assert!(verdict("queue::replace", Some(false)).is_ok());
        let said = |step| verdict("queue::replace", step).unwrap_err().to_string();
        assert!(said(Some(true)).contains("queue::replace is not supported as a step"));
        assert!(said(None).contains("Try again"));
    }
}
