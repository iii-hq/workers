//! Which queues are another worker's own: where it keeps the steps of its
//! work (the harness's turns, the memory's extractions), next to the queues a
//! person made.
//!
//! No list of names. A worker marks what it registers for itself alone with
//! `metadata.internal`, which keeps it out of `engine::functions::list`, and a
//! queue whose messages go only to such functions is that worker's.
//!
//! A topic's functions are its listeners' targets. A named queue's are in its
//! messages, so nothing tells them for one that has none and got none since this
//! worker started. Then nobody is said to keep it: a name proves nothing, and neither
//! does a function that is not there.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::overview::OverviewQueue;
use crate::subscribers::{EngineChanges, EngineEvents};
use crate::tries::now_ms;

const LIST_FUNCTIONS_FN: &str = "engine::functions::list";
/// The overview waits no longer than this for the engine's list.
const LIST_TIMEOUT: Duration = Duration::from_secs(2);
/// Functions kept for one named queue. A worker's own has one or two: one with
/// so many is nobody's, as the next ones are not known.
const MAX_FUNCTIONS: usize = 32;
/// A queue whose rules change hands out again what it holds: within this, a
/// function that was missing before still is.
const HANDED_OUT_AGAIN: Duration = Duration::from_secs(10);

/// The functions each named queue was asked to run since the worker started:
/// the ones its messages named when they were sent, or handed out.
#[derive(Clone, Default)]
pub struct Asked {
    by_queue: Arc<StdMutex<HashMap<String, BTreeSet<String>>>>,
    /// By queue and function.
    missing: Arc<StdMutex<HashMap<(String, String), Missing>>>,
}

/// A function that nobody runs now, for the messages of one queue.
struct Missing {
    /// How many messages wait for it.
    messages: usize,
    /// When the first of them found it missing, epoch ms.
    since: u64,
    /// When the last of them was dropped, epoch ms.
    dropped: u64,
}

/// One message that waits for a function nobody runs now, until it is dropped.
pub struct Missed {
    all: Arc<StdMutex<HashMap<(String, String), Missing>>>,
    key: (String, String),
    there: bool,
}

impl Missed {
    /// Its function is there: what misses it from now on counts anew.
    pub fn there(mut self) {
        self.there = true;
    }
}

impl Drop for Missed {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(function) = all.get_mut(&self.key) else {
            return;
        };
        function.messages -= 1;
        function.dropped = now_ms();
        if self.there {
            function.since = function.dropped;
            if function.messages == 0 {
                all.remove(&self.key);
            }
        }
    }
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

    /// A message of `queue` waits for this function: nobody runs it now.
    pub fn miss(&self, queue: &str, function_id: &str) -> Missed {
        let key = (queue.to_string(), function_id.to_string());
        let mut all = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
        let now = now_ms();
        let again = HANDED_OUT_AGAIN.as_millis() as u64;
        all.retain(|_, one| one.messages > 0 || now.saturating_sub(one.dropped) <= again);
        let function = all.entry(key.clone()).or_insert(Missing {
            messages: 0,
            since: now,
            dropped: now,
        });
        function.messages += 1;
        Missed {
            all: self.missing.clone(),
            key,
            there: false,
        }
    }

    /// The functions that messages of `queue` wait for, by name, and since
    /// when the first of them is missing, epoch ms.
    pub fn missed(&self, queue: &str) -> (Vec<String>, Option<u64>) {
        let all = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
        let of_queue = || {
            all.iter()
                .filter(|((of, _), missing)| of == queue && missing.messages > 0)
        };
        let mut functions: Vec<_> = of_queue()
            .map(|((_, function), _)| function.clone())
            .collect();
        functions.sort();
        (
            functions,
            of_queue().map(|(_, missing)| missing.since).min(),
        )
    }

    pub(crate) fn of(&self, queue: &str) -> BTreeSet<String> {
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

    /// Whose the queue is that these functions run.
    fn keeper(&self, functions: &BTreeSet<String>) -> Keeper {
        let there: Vec<_> = functions.iter().filter_map(|id| self.0.get(id)).collect();
        let persons = there.iter().any(|function| !function.internal);
        if persons || functions.len() >= MAX_FUNCTIONS {
            return Keeper::Person;
        }
        match there.first() {
            Some(first) if there.len() == functions.len() => Keeper::Worker(first.worker.clone()),
            _ => Keeper::Untold,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Keeper {
    Worker(String),
    /// A function anyone can call is among them.
    Person,
    /// There is none, or one that is not there.
    Untold,
}

/// Whose a queue was when its functions last told.
#[derive(Debug, Clone)]
struct Told {
    worker: String,
    by: BTreeSet<String>,
}

#[derive(Default)]
struct Known {
    functions: Functions,
    /// `None` until the first reading.
    changes: Option<EngineChanges>,
    /// The last reading failed.
    stale: bool,
    /// The queues whose functions told: each stays its worker's while that one
    /// is away.
    told: HashMap<String, Told>,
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
    let mut all = HashMap::new();
    for queue in queues {
        let mut functions = asked.of(&queue.name);
        functions.extend(listeners.get(&queue.name).into_iter().flatten().cloned());
        let told = match known.functions.keeper(&functions) {
            Keeper::Worker(worker) => Some(Told {
                worker,
                by: functions,
            }),
            Keeper::Person => None,
            // The ones that told may be away with their worker. Any other says
            // nothing, and until it does the queue is nobody's.
            Keeper::Untold => known
                .told
                .remove(&queue.name)
                .filter(|told| functions.is_subset(&told.by)),
        };
        queue.internal_to = told.as_ref().map(|told| told.worker.clone());
        if let Some(told) = told {
            all.insert(queue.name.clone(), told);
        }
    }
    known.told = all;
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
            // What a worker with a screen of its own registers for the app.
            { "function_id": "shop::native-ui", "worker_name": "shop", "metadata": { "internal": true } },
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
    fn a_name_alone_tells_nothing() {
        let queues = vec![
            queue("harness-session-deletion", true, 0),
            queue("harness", true, 0),
            queue("harness.topic", false, 0),
            queue("shop-emails", true, 0),
        ];
        assert_eq!(
            told(&mut known(), queues, &[], &[]),
            [None, None, None, None]
        );
    }

    #[test]
    fn one_function_that_is_not_there_makes_it_nobodys() {
        let mut known = known();
        let turns = || vec![queue("harness-turn", true, 1)];
        let right = ("harness-turn", "harness::turn");
        let wrong = ("harness-turn", "harness::trun");
        assert_eq!(told(&mut known, turns(), &[], &[wrong]), [None]);
        assert_eq!(told(&mut known, turns(), &[], &[right, wrong]), [None]);
        // Nor does what was told before count then, also with its worker away.
        assert_eq!(told(&mut known, turns(), &[], &[right]), [by("harness")]);
        known.functions = Functions::default();
        assert_eq!(told(&mut known, turns(), &[], &[right]), [by("harness")]);
        assert_eq!(told(&mut known, turns(), &[], &[right, wrong]), [None]);
        assert_eq!(told(&mut known, turns(), &[], &[right]), [None]);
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
    fn a_function_is_missing_since_the_first_that_waits_for_it() {
        let asked = Asked::default();
        let missed = || asked.missed("turns");
        let later = || std::thread::sleep(Duration::from_millis(5));
        assert_eq!(missed(), (vec![], None));

        let before = now_ms();
        let first = asked.miss("turns", "harness::turn");
        let since = missed().1.unwrap();
        assert!((before..=now_ms()).contains(&since));
        later();
        let second = asked.miss("turns", "harness::turn");
        // Of two functions, the one that is missing for longer counts.
        let other = asked.miss("turns", "harness::sweep");
        let both = vec!["harness::sweep".to_string(), "harness::turn".to_string()];
        assert_eq!(missed(), (both, Some(since)));
        // It is there: what misses it later counts anew, and the other stays.
        later();
        first.there();
        second.there();
        let (functions, others) = missed();
        assert_eq!(functions, ["harness::sweep"]);
        assert!(others.unwrap() > since);
        later();
        let again = asked.miss("turns", "harness::turn");
        other.there();
        let since = missed().1;
        assert!(since > others);

        // Dropped with the consumer of its queue, and handed out again.
        drop(again);
        assert_eq!(missed(), (vec![], None));
        later();
        let again = asked.miss("turns", "harness::turn");
        assert_eq!(missed().1, since);
        drop(again);
        // Long after, nothing tells that it was missing all the time.
        let key = ("turns".to_string(), "harness::turn".to_string());
        let mut all = asked.missing.lock().unwrap();
        all.get_mut(&key).unwrap().dropped -= 11_000;
        drop(all);
        let _again = asked.miss("turns", "harness::turn");
        assert!(missed().1 > since);
        assert_eq!(asked.missed("emails"), (vec![], None));
    }

    #[test]
    fn the_functions_of_one_queue_are_not_kept_without_end() {
        let asked = Asked::default();
        for i in 0..MAX_FUNCTIONS + 5 {
            asked.note("emails", &format!("shop::{i:02}"));
            asked.note("emails", "shop::00");
        }
        let kept = asked.of("emails");
        assert_eq!(kept.len(), MAX_FUNCTIONS);
        assert!(asked.of("orders").is_empty());
        // The ones left out may be a person's.
        let rows = kept.iter().map(|id| json!({ "function_id": id, "worker_name": "shop", "metadata": { "internal": true } }));
        let all = Functions::read(&json!({ "functions": rows.collect::<Vec<_>>() }));
        assert_eq!(all.keeper(&kept), Keeper::Person);
    }
}
