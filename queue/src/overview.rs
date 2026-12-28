//! Every queue in one answer, with what the last five minutes were: what a
//! screen needs to open on, without a call per queue and without watching
//! first.
//!
//! A [`Recorder`] reads the counts of every queue every [`EVERY`] and keeps
//! the last [`SAMPLES`] of each, in memory. The counts only: no message, no
//! name of a message, nothing a payload holds.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::fx::{Commutative, Fx, Idempotent, Read};
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use crate::adapter::{Abilities, QueueAdapter, SwappableAdapter};
use crate::fx::Jobs;
use crate::insiders::Insiders;
use crate::runtime::FunctionQueueRuntime;
use crate::store::{Look, TopicStats};
use crate::subscribers::Subscribers;
use crate::tries::now_ms;
use crate::zone::Clock;

pub const OVERVIEW_FN_ID: &str = "queue::overview";
/// Names for the `queue` parameter of the native app's widgets.
pub const OPTIONS_FN_ID: &str = "queue::options";

const EVERY: Duration = Duration::from_secs(10);
/// Five minutes: 30 stretches need 31 readings.
const SAMPLES: usize = 31;
/// So long one step of a worker's own work may take: a call to a model holds a
/// turn of the harness for up to 25 minutes.
const LONG: Duration = Duration::from_secs(30 * 60);
/// So long the function its messages wait for may be missing: the worker that
/// runs it may only be starting again.
const AWAY: Duration = Duration::from_secs(60);
/// Queues beyond this many are answered without their last minutes.
const MAX_QUEUES: usize = 500;
/// How the ids of the observers the engine itself opens begin.
const ENGINE_OBSERVERS: &str = "iii-telemetry::";
/// What is between a topic and an observer's id in a store queue's name.
const LEFT_OBSERVER: &str = "::observer:";

/// A queue's counts at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    depth: u64,
    running: u64,
    delivered: u64,
    failed: u64,
}

impl Reading {
    /// Whether `self` can come after `before`: the totals only grow, so a
    /// smaller one is another store (an adapter swap).
    fn follows(&self, before: &Self) -> bool {
        self.delivered >= before.delivered && self.failed >= before.failed
    }

    /// How many came in since `before`: the ones there now, and the ones that
    /// left meanwhile. One put back comes in too.
    fn arrived_since(&self, before: &Self) -> u64 {
        (self.here() + (self.delivered - before.delivered) + (self.failed - before.failed))
            .saturating_sub(before.here())
    }

    fn here(&self) -> u64 {
        self.depth + self.running
    }
}

/// How many arrived, were done and gave up in each stretch, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Recent {
    /// Where the last stretch ends, epoch ms.
    pub until: u64,
    /// How long each stretch is.
    pub every_ms: u64,
    /// What came in, the ones put back among them. At most 30 stretches:
    /// fewer after the worker started.
    pub arrived: Vec<u64>,
    pub done: Vec<u64>,
    pub gave_up: Vec<u64>,
    /// How many were there when the first stretch began, waiting or running.
    /// While none was done and none gave up since, these are still there.
    #[serde(default)]
    pub there_before: u64,
}

#[derive(Debug, Default)]
struct Readings {
    until: u64,
    queues: HashMap<String, VecDeque<Reading>>,
}

impl Readings {
    /// Takes one reading of every queue there is; one that is not there any
    /// more is forgotten.
    fn take(&mut self, at: u64, now: impl IntoIterator<Item = (String, Reading)>) {
        let mut before = std::mem::take(&mut self.queues);
        self.until = at;
        for (name, reading) in now.into_iter().take(MAX_QUEUES) {
            let mut readings = before.remove(&name).unwrap_or_default();
            if readings.back().is_some_and(|last| !reading.follows(last)) {
                readings.clear();
            }
            readings.push_back(reading);
            if readings.len() > SAMPLES {
                readings.pop_front();
            }
            self.queues.insert(name, readings);
        }
    }

    fn recent(&self, name: &str) -> Option<Recent> {
        let readings = self.queues.get(name).filter(|all| all.len() > 1)?;
        let mut recent = Recent {
            until: self.until,
            every_ms: EVERY.as_millis() as u64,
            there_before: readings.front().map_or(0, Reading::here),
            ..Recent::default()
        };
        for (before, after) in readings.iter().zip(readings.iter().skip(1)) {
            recent.arrived.push(after.arrived_since(before));
            recent.done.push(after.delivered - before.delivered);
            recent.gave_up.push(after.failed - before.failed);
        }
        Some(recent)
    }
}

/// Keeps the last minutes of every queue. One per worker.
#[derive(Clone, Default)]
pub struct Recorder {
    readings: Arc<Mutex<Readings>>,
}

impl Recorder {
    /// Reads the counts from now on, until the handle is aborted.
    pub fn start(&self, adapter: Arc<SwappableAdapter>) -> JoinHandle<()> {
        let recorder = self.clone();
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(EVERY);
            // A late tick is one stretch like the others: they stay `EVERY` apart.
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                recorder.read(&adapter, now_ms()).await;
            }
        })
    }

    async fn read(&self, adapter: &SwappableAdapter, at: u64) {
        // One adapter for the whole reading, also when it is being swapped.
        let adapter = adapter.current().await;
        let mut now = Vec::new();
        // Without totals there is no pace to keep, and reading them would
        // cost the broker a round trip per queue.
        if adapter.abilities().await.totals {
            let topics = adapter.list_topics().await.fx::<Read<Jobs>>();
            for topic in topics.unwrap_or_default() {
                let stats = adapter.topic_stats(&topic.name).await.fx::<Read<Jobs>>();
                let Ok(stats) = stats else {
                    continue;
                };
                let running = running(adapter.as_ref(), &topic.name).await;
                let running = running.map_or(0, |(count, _)| count);
                now.push((topic.name, reading(&stats, running)));
            }
        }
        self.readings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(at, now);
    }

    fn recent(&self, name: &str) -> Option<Recent> {
        self.readings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recent(name)
    }
}

fn reading(stats: &TopicStats, running: u64) -> Reading {
    Reading {
        depth: stats.depth,
        running,
        delivered: stats.delivered,
        failed: stats.failed,
    }
}

/// How many run, and since when the oldest of them does.
async fn running(adapter: &dyn QueueAdapter, topic: &str) -> Option<(u64, Option<u64>)> {
    let all = adapter
        .waiting(topic, Look::First(0))
        .await
        .fx::<Read<Jobs>>()?;
    Some((all.running.len() as u64, all.running_since))
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct OverviewInput {
    /// The IANA name of the timezone the reader writes times in, for `clock`.
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// What a topic's store queues hold that nobody takes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LeftCounts {
    pub depth: u64,
    pub dlq_depth: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct OverviewQueue {
    pub name: String,
    /// Only the engine itself listens to this topic, for its own usage
    /// counts: nothing a person made.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    /// The worker that keeps the steps of its own work here: every function
    /// its messages go to is one that worker marked internal. Absent for a
    /// queue somebody made, and when nothing tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_to: Option<String>,
    /// It is the engine's or another worker's own, and nothing in it asks for
    /// a person: nothing gave up, no listener left messages behind, and what
    /// waits moves or waits for one that runs. A screen keeps it out of the
    /// counts. Absent when it is somebody's, and when one of these is not so or
    /// can't be told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
    /// Nobody listens to this topic now, or this named queue is not set up:
    /// it is here for what the store still holds of it. Put back, a message
    /// waits until its listener is back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_listener: bool,
    /// Of `depth` and `dlq_depth`, what was for listeners that are gone.
    /// Absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_behind: Option<LeftCounts>,
    /// What waits, also for its next try or for a function that nobody runs
    /// now. `null` when the transport doesn't say (Redis).
    pub depth: Option<u64>,
    /// The functions that messages of this named queue wait for: nobody runs
    /// them now. They go on when somebody does. Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nobody_runs: Vec<String>,
    /// Since when messages wait for one of `nobody_runs`, epoch ms: the one
    /// missing for longest counts. It starts anew once the function was there,
    /// and with this worker. Absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nobody_runs_since: Option<u64>,
    /// How many run: their function is called and did not answer yet. `null`
    /// when the transport doesn't say.
    pub running: Option<u64>,
    /// When the oldest of the running ones began, epoch ms. Absent when none
    /// runs, and when the transport doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since: Option<u64>,
    /// What gave up; `null` when the transport doesn't say.
    pub dlq_depth: Option<u64>,
    /// When `dlq_depth` was counted, epoch ms, where it can't be counted now:
    /// on RabbitMQ, while something goes through the dead letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlq_counted_at: Option<u64>,
    /// Totals since the store began; `null` when the transport doesn't count,
    /// and for a topic nobody listens to.
    pub delivered: Option<u64>,
    pub failed: Option<u64>,
    /// The rules of a named queue; absent for a topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    /// The last five minutes; absent until there are two readings, and on a
    /// transport without totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent: Option<Recent>,
}

impl OverviewQueue {
    /// See [`Self::apart`].
    fn is_apart(&self, now: u64) -> bool {
        let kept = self.internal || self.internal_to.is_some();
        // What a listener that is gone left may be somebody's: who it called
        // is not known any more.
        let left = self.left_behind.unwrap_or_default().depth > 0;
        kept && !self.no_listener && !left && self.dlq_depth == Some(0) && self.moves(now)
    }

    /// Whether a queue another worker keeps goes on by itself. It stands still
    /// only when some wait and none was settled in the last minutes though some
    /// were there all that time. One step of its work may take long, and hold
    /// the ones behind it: not while one runs, unless the oldest is known to run
    /// for longer than [`LONG`]. Nor while the function they wait for has been
    /// missing for less than [`AWAY`].
    fn moves(&self, now: u64) -> bool {
        // Settled one, or has only what came in meanwhile: the worker that
        // keeps it may be starting again.
        let goes_on = |recent: &Recent| {
            let mut settled = recent.done.iter().chain(&recent.gave_up);
            recent.there_before == 0 || settled.any(|n| *n > 0)
        };
        if self.depth == Some(0) || self.recent.as_ref().is_some_and(goes_on) {
            return true;
        }
        let ago = |at: Option<u64>| at.map(|at| Duration::from_millis(now.saturating_sub(at)));
        if self.running.is_some_and(|n| n > 0) {
            return ago(self.running_since).is_none_or(|ago| ago <= LONG);
        }
        ago(self.nobody_runs_since).is_some_and(|ago| ago < AWAY)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct OverviewOutput {
    /// `builtin`, `rabbitmq` or `redis`.
    pub adapter: String,
    /// What this one can tell and do.
    pub can: Abilities,
    pub clock: Clock,
    pub queues: Vec<OverviewQueue>,
}

/// What is left of each topic, by its name, and whether all of it was the
/// engine's own.
async fn left_behind(
    adapter: &dyn QueueAdapter,
) -> anyhow::Result<BTreeMap<String, (LeftCounts, bool)>> {
    let mut topics: BTreeMap<String, (LeftCounts, bool)> = BTreeMap::new();
    for left in adapter.left_behind().await.fx::<Read<Jobs>>() {
        let stats = adapter.topic_stats(&left.queue).await.fx::<Read<Jobs>>()?;
        let engines = left.queue[left.topic.len()..]
            .strip_prefix(LEFT_OBSERVER)
            .is_some_and(|id| id.starts_with(ENGINE_OBSERVERS));
        let (counts, own) = topics
            .entry(left.topic)
            .or_insert((LeftCounts::default(), true));
        counts.depth += stats.depth;
        counts.dlq_depth += stats.dlq_depth;
        *own &= engines;
    }
    Ok(topics)
}

/// The topics nobody listens to but the engine itself.
async fn engines_own(subscribers: &Subscribers) -> HashSet<String> {
    let mut own: HashMap<String, bool> = HashMap::new();
    for registration in subscribers.registrations().await {
        let engines = registration.id.starts_with(ENGINE_OBSERVERS);
        *own.entry(registration.spec.queue).or_insert(true) &= engines;
    }
    own.into_iter()
        .filter_map(|(topic, own)| own.then_some(topic))
        .collect()
}

/// The functions each topic's messages go to.
async fn targets(subscribers: &Subscribers) -> HashMap<String, BTreeSet<String>> {
    let mut all: HashMap<String, BTreeSet<String>> = HashMap::new();
    for registration in subscribers.registrations().await {
        let functions = all.entry(registration.spec.queue).or_default();
        functions.extend(registration.target);
    }
    all
}

pub async fn overview(
    adapter: Arc<SwappableAdapter>,
    runtime_queues: &BTreeMap<String, crate::adapter::FunctionQueueConfig>,
    recorder: &Recorder,
    own: &HashSet<String>,
    input: OverviewInput,
) -> Result<OverviewOutput, Error> {
    let name = adapter.current_name().await;
    let can = adapter.abilities().await;
    let topics = adapter
        .list_topics()
        .await
        .fx::<Read<Jobs>>()
        .map_err(|e| Error::Handler(e.to_string()))?;
    let mut left = left_behind(adapter.as_ref())
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    let mut queues = Vec::with_capacity(topics.len() + left.len());
    for topic in topics {
        let left = left.remove(&topic.name).map(|(counts, _)| counts);
        let config = runtime_queues.get(&topic.name);
        // Redis tells nothing: its zeros are not the same as nothing waiting.
        let stats = if can.totals || can.dead {
            let stats = adapter.topic_stats(&topic.name).await.fx::<Read<Jobs>>();
            Some(stats.map_err(|e| Error::Handler(e.to_string()))?)
        } else {
            None
        };
        let total =
            |count: fn(&TopicStats) -> u64| stats.as_ref().filter(|_| can.totals).map(count);
        let gone = left.unwrap_or_default();
        let running = running(adapter.as_ref(), &topic.name).await;
        queues.push(OverviewQueue {
            internal: config.is_none() && own.contains(&topic.name),
            internal_to: None,
            apart: false,
            no_listener: false,
            left_behind: left,
            depth: stats.as_ref().map(|stats| stats.depth + gone.depth),
            nobody_runs: Vec::new(),
            nobody_runs_since: None,
            running: running.map(|(count, _)| count),
            running_since: running.and_then(|(_, since)| since),
            dlq_depth: stats
                .as_ref()
                .and_then(TopicStats::known_dlq_depth)
                .map(|here| here + gone.dlq_depth),
            dlq_counted_at: stats.as_ref().and_then(TopicStats::dlq_counted_at),
            delivered: total(|stats| stats.delivered),
            failed: total(|stats| stats.failed),
            config: config.and_then(|config| serde_json::to_value(config).ok()),
            recent: recorder.recent(&topic.name),
            name: topic.name,
        });
    }
    // Of the ones left, nothing moves: no totals, no pace.
    for (name, (counts, engines)) in left {
        queues.push(OverviewQueue {
            name,
            internal: engines,
            internal_to: None,
            apart: false,
            no_listener: true,
            left_behind: Some(counts),
            depth: Some(counts.depth),
            nobody_runs: Vec::new(),
            nobody_runs_since: None,
            running: Some(0),
            running_since: None,
            dlq_depth: Some(counts.dlq_depth),
            dlq_counted_at: None,
            delivered: None,
            failed: None,
            config: None,
            recent: None,
        });
    }
    queues.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(OverviewOutput {
        adapter: name,
        can,
        clock: Clock::around(chrono::Utc::now(), input.time_zone.as_deref()),
        queues,
    })
}

/// The most choices a widget's parameter takes (`limits.maxWidgetParamOptions`).
const MAX_OPTIONS: usize = 64;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct OptionsInput {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct QueueOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct OptionsOutput {
    pub options: Vec<QueueOption>,
}

/// The queues that are not apart and that something listens to, by name, after
/// the one that needs no name.
fn options(queues: Vec<OverviewQueue>) -> OptionsOutput {
    let names = queues
        .into_iter()
        .filter(|queue| !queue.apart && !queue.no_listener)
        .map(|queue| queue.name);
    let longest = QueueOption {
        value: "any".to_string(),
        label: "Where the wait is longest".to_string(),
    };
    let each = names.map(|name| QueueOption {
        value: name.clone(),
        label: name,
    });
    OptionsOutput {
        options: std::iter::once(longest)
            .chain(each)
            .take(MAX_OPTIONS)
            .collect(),
    }
}

pub fn register(
    iii: &Arc<IIIClient>,
    adapter: Arc<SwappableAdapter>,
    runtime: FunctionQueueRuntime,
    recorder: Recorder,
    subscribers: Subscribers,
    insiders: Insiders,
) {
    let read = move |input: OverviewInput| {
        let (adapter, runtime, recorder) = (adapter.clone(), runtime.clone(), recorder.clone());
        let (subscribers, insiders) = (subscribers.clone(), insiders.clone());
        async move {
            let config = runtime.config_snapshot().await;
            let own = engines_own(&subscribers).await;
            let mut answer =
                overview(adapter, &config.queue_configs, &recorder, &own, input).await?;
            let listeners = targets(&subscribers).await;
            insiders.mark(&mut answer.queues, &listeners).await;
            let asked = runtime.asked();
            for queue in &mut answer.queues {
                (queue.nobody_runs, queue.nobody_runs_since) = asked.missed(&queue.name);
                queue.apart = queue.is_apart(now_ms());
            }
            Ok::<_, Error>(answer)
        }
    };
    let for_options = read.clone();
    iii.register_function(
        OPTIONS_FN_ID,
        RegisterFunction::new_async(move |_: OptionsInput| {
            let answer = for_options(OverviewInput::default());
            async move { Ok::<_, Error>(options(answer.await.map_or_else(|_| vec![], |a| a.queues))) }
        })
        .description("The queues a widget of the iii app can show. Read-only")
        .metadata(serde_json::json!({ "internal": true, "trace_hidden": true }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );
    iii.register_function(
        OVERVIEW_FN_ID,
        RegisterFunction::new_async(read)
            .description(
                "Every queue with what waits, what gave up, its rules and what its last five \
             minutes were. Read-only; no message is in it",
            )
            // A screen asks every few seconds: its spans would bury the others'.
            .metadata(
                serde_json::json!({ "title": "See every queue at once", "trace_hidden": true }),
            )
            .fx::<Idempotent>()
            .fx::<Commutative>(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{FunctionQueueConfig, FunctionQueues};
    use crate::adapters::builtin::BuiltinAdapter;
    use crate::store::{InMemoryStore, QueueStore};
    use crate::subscribers::RegisteredSubscriber;
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn a_widget_picks_a_queue_by_name_or_none() {
        let adapter = BuiltinAdapter::new(Arc::new(InMemoryStore::new()), Arc::new(Quiet));
        for name in [
            "orders",
            "emails",
            "email:signup",
            "harness-turn",
            "old",
            "memory-jobs",
        ] {
            adapter
                .setup_function_queue(name, &FunctionQueueConfig::default())
                .await
                .unwrap();
        }
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(adapter), "builtin"));
        let (rules, recorder) = (BTreeMap::new(), Recorder::default());
        let own = HashSet::from(["email:signup".to_string()]);
        let mut queues = overview(adapter, &rules, &recorder, &own, OverviewInput::default())
            .await
            .unwrap()
            .queues;
        for queue in &mut queues {
            queue.no_listener = queue.name == "old";
            queue.internal_to = queue
                .name
                .split_once('-')
                .map(|(worker, _)| worker.to_string());
            // One where some gave up is shown among the others, and can be picked.
            queue.dlq_depth = Some(u64::from(queue.name == "memory-jobs"));
            queue.apart = queue.is_apart(NOW);
        }
        let options = options(queues).options;
        let values: Vec<_> = options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["any", "emails", "memory-jobs", "orders"]);
    }

    /// One inside another worker: what waits, what runs, and what arrived and
    /// was done in each of the last stretches.
    fn turns(depth: u64, running: u64, arrived: &[u64], done: &[u64]) -> OverviewQueue {
        let left = |all: &[u64]| all.iter().sum::<u64>();
        let row = json!({
            "name": "harness-turn",
            "internal_to": "harness",
            "depth": depth,
            "running": running,
            "dlq_depth": 0,
            "delivered": 9,
            "failed": 0,
            "recent": {
                "until": 1,
                "every_ms": 10_000,
                "arrived": arrived,
                "done": done,
                "gave_up": vec![0; done.len()],
                "there_before": (depth + running + left(done)).saturating_sub(left(arrived)),
            },
        });
        serde_json::from_value(row).unwrap()
    }

    /// Now, in the tests of the rule.
    const NOW: u64 = 1_790_000_000_000;

    #[test]
    fn one_inside_a_worker_is_apart_only_while_it_asks_for_nobody() {
        let calm = turns(2, 1, &[1, 1, 1], &[0, 1, 1]);
        assert!(calm.is_apart(NOW));
        assert!(turns(0, 0, &[0, 0, 0], &[0, 0, 0]).is_apart(NOW));

        let not = |change: fn(&mut OverviewQueue)| {
            let mut queue = calm.clone();
            change(&mut queue);
            assert!(!queue.is_apart(NOW), "{queue:?}");
        };
        not(|q| q.internal_to = None);
        not(|q| q.dlq_depth = Some(1));
        not(|q| q.dlq_depth = None);
        not(|q| q.no_listener = true);
        not(|q| (q.depth, q.running, q.recent) = (None, None, None));
        // What waits for a listener that is gone was maybe somebody's.
        not(|q| {
            q.left_behind = Some(LeftCounts {
                depth: 3,
                dlq_depth: 0,
            });
        });
        // The engine's own is no other.
        let mut own = calm.clone();
        (own.internal_to, own.internal) = (None, true);
        assert!(own.is_apart(NOW));
        own.dlq_depth = Some(1);
        assert!(!own.is_apart(NOW));
    }

    #[test]
    fn a_step_that_takes_long_is_no_line_that_stands_still() {
        const MIN: u64 = 60_000;
        let since = |depth: u64, running: u64, ago: Option<u64>| {
            let mut queue = turns(depth, running, &[1, 0, 0, 0, 0, 0, 0], &[0; 7]);
            queue.running_since = ago.map(|ago| NOW - ago);
            queue
        };
        // Nothing waits: however long the ones that run take.
        for ago in [None, Some(0), Some(25 * MIN), Some(300 * MIN)] {
            assert!(since(0, 1, ago).is_apart(NOW), "{ago:?}");
        }
        // Some wait behind one that runs, as the turns of one session do.
        for ago in [None, Some(0), Some(25 * MIN), Some(30 * MIN)] {
            assert!(since(1, 1, ago).is_apart(NOW), "{ago:?}");
        }
        assert!(!since(1, 1, Some(30 * MIN + 1)).is_apart(NOW));
        // Others are done meanwhile: it moves.
        let mut one_hangs = turns(1, 2, &[1, 1, 1], &[0, 1, 0]);
        one_hangs.running_since = Some(NOW - 40 * MIN);
        assert!(one_hangs.is_apart(NOW));
        // Some wait, none runs and none is done: it stands still.
        assert!(!since(2, 0, None).is_apart(NOW));
        // All that wait came in since: their worker may be starting again.
        assert!(turns(4, 0, &[0, 0, 4, 0], &[0; 4]).is_apart(NOW));
        assert!(!turns(4, 0, &[0, 0, 3, 0], &[0; 4]).is_apart(NOW));
        // Nothing tells how many run, or how fast it goes.
        let mut untold = since(2, 0, None);
        untold.running = None;
        assert!(!untold.is_apart(NOW));
        let mut fresh = turns(2, 0, &[], &[]);
        fresh.recent = None;
        assert!(!fresh.is_apart(NOW));
        fresh.running = Some(1);
        assert!(fresh.is_apart(NOW));
    }

    /// A turn of over five minutes was cut by the harness, which starts again:
    /// that it was there for so long says nothing of how long nobody runs it.
    #[test]
    fn a_line_stands_still_only_once_its_function_is_missing_for_a_minute() {
        let away = |running: u64, ago: Option<u64>| {
            let mut queue = turns(1, running, &[0; 30], &[0; 30]);
            queue.nobody_runs = vec!["harness::turn".to_string()];
            queue.nobody_runs_since = ago.map(|ago| NOW - ago);
            queue
        };
        for ago in [0, 2_000, 59_999] {
            assert!(away(0, Some(ago)).is_apart(NOW), "{ago}");
        }
        for ago in [60_000, 300_000] {
            assert!(!away(0, Some(ago)).is_apart(NOW), "{ago}");
        }
        // Another one runs for too long: it stood still before.
        let mut one_hangs = away(1, Some(2_000));
        assert!(one_hangs.is_apart(NOW));
        one_hangs.running_since = Some(NOW - 31 * 60_000);
        assert!(!one_hangs.is_apart(NOW));
        // Their worker is there, and none of them runs.
        assert!(!away(0, None).is_apart(NOW));
    }

    fn at(depth: u64, running: u64, delivered: u64, failed: u64) -> Reading {
        Reading {
            depth,
            running,
            delivered,
            failed,
        }
    }

    #[test]
    fn the_pace_is_what_came_in_what_was_done_and_what_gave_up() {
        let mut readings = Readings::default();
        for (when, reading) in [
            (10, at(5, 1, 100, 2)),
            // 3 done, 1 gave up, 2 more here than before: 6 came in.
            (20, at(7, 1, 103, 3)),
            // Nothing happened.
            (30, at(7, 1, 103, 3)),
            // Thrown away from the dead letters: nothing here changes.
            (40, at(0, 0, 111, 3)),
        ] {
            readings.take(when, [("emails".to_string(), reading)]);
        }
        let recent = readings.recent("emails").unwrap();
        assert_eq!((recent.until, recent.every_ms), (40, 10_000));
        assert_eq!(recent.arrived, [6, 0, 0]);
        assert_eq!(recent.done, [3, 0, 8]);
        assert_eq!(recent.gave_up, [1, 0, 0]);
    }

    #[test]
    fn five_minutes_are_kept_and_a_queue_that_is_gone_is_forgotten() {
        let mut readings = Readings::default();
        for i in 0..100 {
            readings.take(i, [("a".to_string(), at(0, 0, i, 0))]);
        }
        assert_eq!(readings.recent("a").unwrap().done.len(), 30);
        readings.take(100, [("b".to_string(), at(0, 0, 0, 0))]);
        assert_eq!(readings.recent("a"), None);
        assert_eq!(readings.queues.len(), 1);
        // One reading is no pace.
        assert_eq!(readings.recent("b"), None);
    }

    #[test]
    fn totals_that_go_down_begin_anew() {
        let mut readings = Readings::default();
        for (when, delivered) in [(1, 50), (2, 60), (3, 1), (4, 2)] {
            readings.take(when, [("a".to_string(), at(0, 0, delivered, 0))]);
        }
        assert_eq!(readings.recent("a").unwrap().done, [1]);
    }

    #[test]
    fn only_so_many_queues_are_kept() {
        let mut readings = Readings::default();
        let all = (0..MAX_QUEUES + 20).map(|i| (format!("q{i}"), at(0, 0, 0, 0)));
        readings.take(1, all);
        assert_eq!(readings.queues.len(), MAX_QUEUES);
    }

    struct Quiet;

    #[async_trait::async_trait]
    impl TestInvoker for Quiet {
        async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(Quiet);

    #[tokio::test]
    async fn a_topic_only_the_engine_listens_to_is_marked() {
        let builtin = BuiltinAdapter::new(Arc::new(InMemoryStore::new()), Arc::new(Quiet));
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        let subscribers = Subscribers::new(adapter.clone());
        for (id, topic) in [
            ("iii-telemetry::identify-watch", "email:signup"),
            ("iii-telemetry::harness-usage-watch", "harness:usage"),
            // Somebody's own listener: the topic is theirs too.
            ("usage-report", "harness:usage"),
            ("shop", "orders"),
        ] {
            let spec = serde_json::from_value(json!({ "topic": topic })).unwrap();
            let id = id.to_string();
            subscribers
                .register(RegisteredSubscriber {
                    id,
                    spec,
                    target: None,
                })
                .await
                .unwrap();
        }
        let own = engines_own(&subscribers).await;
        let (rules, recorder) = (BTreeMap::new(), Recorder::default());
        let marked: Vec<_> = overview(adapter, &rules, &recorder, &own, OverviewInput::default())
            .await
            .unwrap()
            .queues
            .into_iter()
            .map(|queue| (queue.name, queue.internal))
            .collect();
        assert_eq!(
            marked,
            [
                ("email:signup".to_string(), true),
                ("harness:usage".to_string(), false),
                ("orders".to_string(), false),
            ]
        );
    }

    /// After a restart, before the listeners are back, or when they never
    /// come: what the store holds is still told of.
    #[tokio::test]
    async fn what_nobody_listens_to_any_more_is_in_the_overview() {
        use crate::subscribers::Subscriber;

        let store = Arc::new(InMemoryStore::new());
        for (queue, dead) in [
            ("orders::observer:here", true),
            ("orders::observer:gone", true),
            ("orders::observer:gone", false),
            ("stock::observer:gone", true),
            ("stock::observer:gone", true),
            ("stock::@all", false),
            ("email:signup::observer:iii-telemetry::watch", true),
        ] {
            store.enqueue(queue, json!(1)).await.unwrap();
            if dead {
                let job = store.dequeue(queue).await.unwrap().unwrap();
                store.nack_job(queue, job, 1, 1).await.unwrap();
            }
        }
        let builtin = BuiltinAdapter::new(store, Arc::new(Quiet));
        builtin
            .subscribe("orders", "observer:here", Subscriber::new("here"), None)
            .await;
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        let (rules, own) = (BTreeMap::new(), HashSet::new());
        let recorder = Recorder::default();
        let answer = overview(adapter, &rules, &recorder, &own, OverviewInput::default())
            .await
            .unwrap();
        let told: Vec<_> = answer
            .queues
            .iter()
            .map(|q| {
                let left = q.left_behind.map(|left| (left.depth, left.dlq_depth));
                (q.name.as_str(), q.no_listener, q.depth, q.dlq_depth, left)
            })
            .collect();
        assert_eq!(
            told,
            [
                ("email:signup", true, Some(0), Some(1), Some((0, 1))),
                ("orders", false, Some(1), Some(2), Some((1, 1))),
                ("stock", true, Some(1), Some(2), Some((1, 2))),
            ]
        );
        assert_eq!(answer.queues.iter().filter(|q| q.internal).count(), 1);
        let row = serde_json::to_value(&answer.queues[2]).unwrap();
        assert_eq!(row["no_listener"], true);
        assert!(row.get("recent").is_none());
    }

    #[tokio::test]
    async fn the_overview_has_every_queue_its_rules_and_its_last_minutes() {
        let store = Arc::new(InMemoryStore::new());
        let builtin = Arc::new(BuiltinAdapter::new(store.clone(), Arc::new(Quiet)));
        let config = FunctionQueueConfig {
            max_retries: 4,
            ..FunctionQueueConfig::default()
        };
        builtin
            .setup_function_queue("emails", &config)
            .await
            .unwrap();
        let adapter = Arc::new(SwappableAdapter::new(builtin.clone(), "builtin"));
        let queues = BTreeMap::from([("emails".to_string(), config)]);
        let recorder = Recorder::default();
        recorder.read(&adapter, 1_000).await;
        builtin
            .publish_to_function_queue(
                "emails",
                "mailer::send",
                json!({}),
                "m1",
                4,
                1,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        recorder.read(&adapter, 11_000).await;

        let input = OverviewInput {
            time_zone: Some("America/Sao_Paulo".to_string()),
        };
        let read = || async {
            let own = HashSet::new();
            overview(adapter.clone(), &queues, &recorder, &own, input.clone())
                .await
                .unwrap()
        };
        let answer = read().await;
        assert_eq!(answer.adapter, "builtin");
        assert!(answer.can.totals && answer.can.replace);
        assert_eq!(answer.clock.timezone, "America/Sao_Paulo");
        let [emails] = answer.queues.as_slice() else {
            panic!("{:?}", answer.queues);
        };
        assert_eq!((emails.depth, emails.running), (Some(1), Some(0)));
        assert_eq!((emails.dlq_depth, emails.delivered), (Some(0), Some(0)));
        assert_eq!(emails.config.as_ref().unwrap()["max_retries"], 4);
        let recent = emails.recent.as_ref().unwrap();
        assert_eq!((recent.until, &recent.arrived[..]), (11_000, &[1][..]));

        assert_eq!(emails.running_since, None);
        let before = now_ms();
        store.dequeue("emails").await.unwrap().unwrap();
        let emails = &read().await.queues[0];
        assert_eq!((emails.depth, emails.running), (Some(0), Some(1)));
        assert!(emails.running_since.unwrap() >= before);
    }
}
