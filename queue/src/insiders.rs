//! Which queues are another worker's own: where it keeps the steps of its
//! work (the harness's turns, the memory's extractions), next to the queues a
//! person made.
//!
//! No list of names. A worker marks what it registers for itself alone with
//! `metadata.internal`, which keeps it out of `engine::functions::list`, and a
//! queue whose messages go only to such functions is that worker's.
//!
//! A topic's functions are its listeners' targets. A named queue's are in its
//! messages, so nothing tells them for one that was never used, or not since
//! this worker started: while such a queue is empty, it is taken for the
//! worker's it is called after, when that one marks functions internal.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::overview::OverviewQueue;
use crate::subscribers::{EngineChanges, EngineEvents};

/// This worker: what it is called says nothing of a queue called like it.
const THIS_WORKER: &str = "queue";
const LIST_FUNCTIONS_FN: &str = "engine::functions::list";
/// The overview waits no longer than this for the engine's list.
const LIST_TIMEOUT: Duration = Duration::from_secs(2);
/// Functions kept for one named queue: a worker's own has one or two.
const MAX_FUNCTIONS: usize = 32;

/// The functions each named queue was asked to run since the worker started.
#[derive(Clone, Default)]
pub struct Asked {
    by_queue: Arc<StdMutex<HashMap<String, BTreeSet<String>>>>,
}

impl Asked {
    pub fn note(&self, queue: &str, function_id: &str) {
        let mut all = self.by_queue.lock().unwrap_or_else(PoisonError::into_inner);
        match all.get_mut(queue) {
            Some(functions) if functions.contains(function_id) => {}
            Some(functions) if functions.len() >= MAX_FUNCTIONS => {}
            Some(functions) => {
                functions.insert(function_id.to_string());
            }
            None => {
                all.insert(queue.to_string(), BTreeSet::from([function_id.to_string()]));
            }
        }
    }

    fn of(&self, queue: &str) -> BTreeSet<String> {
        let all = self.by_queue.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(queue).cloned().unwrap_or_default()
    }
}

/// Who registered a function, and whether for itself alone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Registered {
    worker: String,
    internal: bool,
}

/// The functions there are, by id.
#[derive(Debug, Default)]
struct Functions(HashMap<String, Registered>);

impl Functions {
    fn read(answer: &Value) -> Self {
        let mut all: HashMap<String, Registered> = HashMap::new();
        for row in answer["functions"].as_array().into_iter().flatten() {
            let (Some(id), Some(worker)) =
                (row["function_id"].as_str(), row["worker_name"].as_str())
            else {
                continue;
            };
            let internal = row["metadata"]["internal"] == true;
            all.entry(id.to_string())
                // The same id in two namespaces: internal when both are.
                .and_modify(|before| before.internal &= internal)
                .or_insert(Registered {
                    worker: worker.to_string(),
                    internal,
                });
        }
        Self(all)
    }

    /// Whose the queue is that these functions run, as far as they are known.
    fn keeper(&self, functions: &BTreeSet<String>) -> Keeper {
        let mut known = functions.iter().filter_map(|id| self.0.get(id)).peekable();
        match known.peek() {
            None => Keeper::Untold,
            Some(first) => {
                let worker = first.worker.clone();
                if known.all(|function| function.internal) {
                    Keeper::Worker(worker)
                } else {
                    Keeper::Person
                }
            }
        }
    }

    /// The worker a queue is called after, among the ones that mark functions
    /// internal: `harness` for `harness-turn`.
    fn namesake(&self, queue: &str) -> Option<&str> {
        self.0
            .values()
            .filter(|function| function.internal && function.worker != THIS_WORKER)
            .map(|function| function.worker.as_str())
            .filter(|worker| {
                queue
                    .strip_prefix(worker)
                    .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
            })
            .max_by_key(|worker| worker.len())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Keeper {
    Worker(String),
    Person,
    Untold,
}

#[derive(Default)]
struct Known {
    functions: Functions,
    /// `None` until the first reading.
    changes: Option<EngineChanges>,
    /// The last reading failed.
    stale: bool,
    /// Whose each queue was when it was last told: it stays that while its
    /// worker is away.
    keepers: HashMap<String, String>,
    /// The ones taken for a worker's by their name alone.
    guessed: HashSet<String>,
}

/// Tells which queues are another worker's own. One per worker.
#[derive(Clone)]
pub struct Insiders {
    iii: Arc<IIIClient>,
    events: EngineEvents,
    asked: Asked,
    known: Arc<Mutex<Known>>,
}

impl Insiders {
    pub fn new(iii: Arc<IIIClient>, events: EngineEvents, asked: Asked) -> Self {
        Self {
            iii,
            events,
            asked,
            known: Arc::default(),
        }
    }

    /// Sets `internal_to` on the queues that are another worker's own.
    /// `listeners`: each topic's targets.
    pub async fn mark(
        &self,
        queues: &mut [OverviewQueue],
        listeners: &HashMap<String, BTreeSet<String>>,
    ) {
        let mut known = self.known.lock().await;
        self.refresh(&mut known).await;
        mark(&mut known, queues, listeners, &self.asked);
    }

    /// Reads the engine's functions again when they changed since the last
    /// time. What was known stays when it doesn't answer.
    async fn refresh(&self, known: &mut Known) {
        let changed = match known.changes.as_mut() {
            Some(changes) => changes.take(),
            None => {
                known.changes = Some(self.events.subscribe());
                true
            }
        };
        if !changed && !known.stale {
            return;
        }
        let request = CallRequest {
            function_id: LIST_FUNCTIONS_FN.to_string(),
            payload: json!({ "include_internal": true }),
            action: None,
            timeout_ms: Some(LIST_TIMEOUT.as_millis() as u64),
        };
        let answer = tokio::time::timeout(LIST_TIMEOUT, self.iii.call(request)).await;
        known.stale = !matches!(answer, Ok(Ok(_)));
        match answer {
            Ok(Ok(answer)) => known.functions = Functions::read(&answer),
            Ok(Err(error)) => tracing::debug!(%error, "the engine's functions were not read"),
            Err(_) => tracing::debug!("the engine's functions were not read in time"),
        }
    }
}

fn mark(
    known: &mut Known,
    queues: &mut [OverviewQueue],
    listeners: &HashMap<String, BTreeSet<String>>,
    asked: &Asked,
) {
    let (mut keepers, mut guessed) = (HashMap::new(), HashSet::new());
    for queue in queues {
        let mut functions = asked.of(&queue.name);
        functions.extend(listeners.get(&queue.name).into_iter().flatten().cloned());
        let worker = match known.functions.keeper(&functions) {
            Keeper::Worker(worker) => Some(worker),
            Keeper::Person => None,
            Keeper::Untold if known.keepers.contains_key(&queue.name) => {
                known.keepers.get(&queue.name).cloned()
            }
            Keeper::Untold => {
                let empty = queue.depth == Some(0)
                    && queue.running.unwrap_or(0) == 0
                    && queue.dlq_depth.unwrap_or(0) == 0;
                // What comes into one that was empty doesn't change whose it
                // is; a function it was asked to run does, also one that is
                // not there.
                let unused = queue.config.is_some()
                    && functions.is_empty()
                    && (empty || known.guessed.contains(&queue.name));
                let namesake = known.functions.namesake(&queue.name).filter(|_| unused);
                if namesake.is_some() {
                    guessed.insert(queue.name.clone());
                }
                queue.internal_to = namesake.map(str::to_string);
                continue;
            }
        };
        if let Some(worker) = &worker {
            keepers.insert(queue.name.clone(), worker.clone());
        }
        queue.internal_to = worker;
    }
    known.guessed = guessed;
    known.keepers = keepers;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn functions() -> Functions {
        Functions::read(&json!({ "functions": [
            { "function_id": "harness::turn", "worker_name": "harness", "metadata": { "internal": true, "trace_hidden": true } },
            { "function_id": "harness::spawn", "worker_name": "harness" },
            { "function_id": "memory::extract-job", "worker_name": "memory", "metadata": { "internal": true } },
            { "function_id": "shop::send", "worker_name": "shop", "metadata": { "team": "orders" } },
            { "function_id": "shop::pack", "worker_name": "shop" },
            { "function_id": "queue::options", "worker_name": THIS_WORKER, "metadata": { "internal": true } },
            { "function_id": "orphan", "worker_name": null, "metadata": { "internal": true } },
        ] }))
    }

    fn queue(name: &str, named: bool, depth: u64) -> OverviewQueue {
        serde_json::from_value(json!({
            "name": name,
            "depth": depth,
            "running": 0,
            "dlq_depth": 0,
            "delivered": 0,
            "failed": 0,
            "config": named.then(|| json!({ "max_retries": 3 })),
        }))
        .unwrap()
    }

    fn known() -> Known {
        Known {
            functions: functions(),
            ..Known::default()
        }
    }

    /// Whose each one is, with the topics' `listeners` and the named queues' `asked`.
    fn told(
        known: &mut Known,
        queues: Vec<OverviewQueue>,
        listeners: &[(&str, &[&str])],
        asked: &[(&str, &str)],
    ) -> Vec<Option<String>> {
        let listeners = listeners
            .iter()
            .map(|(topic, targets)| {
                let targets = targets.iter().map(|target| target.to_string()).collect();
                (topic.to_string(), targets)
            })
            .collect();
        let notes = Asked::default();
        for (queue, function) in asked {
            notes.note(queue, function);
        }
        let mut queues = queues;
        mark(known, &mut queues, &listeners, &notes);
        queues.into_iter().map(|queue| queue.internal_to).collect()
    }

    fn by(worker: &str) -> Option<String> {
        Some(worker.to_string())
    }

    #[test]
    fn a_queue_is_a_workers_when_only_functions_it_keeps_for_itself_take_from_it() {
        let queues = vec![
            queue("jobs", true, 3),
            queue("mixed", true, 3),
            queue("emails", true, 3),
            queue("memory-extraction", false, 1),
            queue("orders.created", false, 1),
            queue("shared", false, 1),
        ];
        let listeners: &[(&str, &[&str])] = &[
            ("memory-extraction", &["memory::extract-job"]),
            ("orders.created", &["shop::pack"]),
            // A person's listener on it: the topic is theirs too.
            ("shared", &["memory::extract-job", "shop::pack"]),
        ];
        let asked = [
            ("jobs", "harness::turn"),
            ("mixed", "harness::turn"),
            ("mixed", "harness::spawn"),
            ("emails", "shop::send"),
        ];
        let told = told(&mut known(), queues, listeners, &asked);
        assert_eq!(told, [by("harness"), None, None, by("memory"), None, None]);
    }

    #[test]
    fn one_that_was_never_used_is_the_workers_it_is_called_after() {
        let queues = vec![
            queue("harness-session-deletion", true, 0),
            queue("harness", true, 0),
            queue("harnessing", true, 0),
            // It holds something and nothing tells what for: a person sees it.
            queue("harness-turn", true, 2),
            // No function of its worker is marked.
            queue("shop-emails", true, 0),
            // A topic has listeners that tell.
            queue("harness.topic", false, 0),
            // This worker's own name says nothing.
            queue("queue-emails", true, 0),
        ];
        let harness = by("harness");
        assert_eq!(
            told(&mut known(), queues, &[], &[]),
            [harness.clone(), harness, None, None, None, None, None]
        );
    }

    #[test]
    fn a_name_alone_counts_only_until_something_tells() {
        let mut known = known();
        let hooks = |depth| vec![queue("harness-hooks", true, depth)];
        assert_eq!(told(&mut known, hooks(0), &[], &[]), [by("harness")]);
        // Another instance put something in it: nothing new is known here.
        assert_eq!(told(&mut known, hooks(2), &[], &[]), [by("harness")]);
        // A function a person can call, and one that is not there.
        for function in ["shop::send", "shop::sned"] {
            let asked = [("harness-hooks", function)];
            assert_eq!(told(&mut known, hooks(1), &[], &asked), [None]);
        }
        assert_eq!(told(&mut known, hooks(1), &[], &[]), [None]);
        // Its namesake is away: what waits is told of.
        assert_eq!(told(&mut known, hooks(0), &[], &[]), [by("harness")]);
        known.functions = Functions::default();
        assert_eq!(told(&mut known, hooks(3), &[], &[]), [None]);
    }

    #[test]
    fn it_stays_the_workers_while_that_one_is_away() {
        let mut known = known();
        let turns = |depth| vec![queue("harness-turn", true, depth)];
        let topic = || vec![queue("memory-extraction", false, 4)];
        let asked = [("harness-turn", "harness::turn")];
        let listens: &[(&str, &[&str])] = &[("memory-extraction", &["memory::extract-job"])];
        assert_eq!(told(&mut known, turns(1), &[], &asked), [by("harness")]);
        known.functions = Functions::default();
        assert_eq!(told(&mut known, turns(9), &[], &asked), [by("harness")]);
        // One that is gone is forgotten.
        assert_eq!(told(&mut known, topic(), listens, &[]), [None]);
        assert_eq!(told(&mut known, turns(9), &[], &asked), [None]);

        known.functions = functions();
        assert_eq!(told(&mut known, topic(), listens, &[]), [by("memory")]);
        // Its listener is gone with it: only what it left is there.
        known.functions = Functions::default();
        assert_eq!(told(&mut known, topic(), &[], &[]), [by("memory")]);
    }

    #[test]
    fn the_functions_of_one_queue_are_not_kept_without_end() {
        let asked = Asked::default();
        for i in 0..MAX_FUNCTIONS + 5 {
            asked.note("emails", &format!("shop::{i:02}"));
            asked.note("emails", "shop::00");
        }
        assert_eq!(asked.of("emails").len(), MAX_FUNCTIONS);
        assert!(asked.of("orders").is_empty());
    }
}
