//! The keeper against an engine whose every part can be stopped: State, the
//! harness, the targets and the connection itself.
//!
//! They run in real time, with schedules of every second: what is asserted is
//! what must hold however the machine is loaded.

use std::sync::atomic::AtomicUsize;

use iii_sdk::errors::Error;

use super::*;
use crate::bus::Answer;
use crate::definition::FunctionWork;

mod overtime;
mod signed;
mod skip;
mod targets;
mod waits;

#[derive(Clone, Copy, PartialEq)]
enum StateIs {
    Up,
    /// Nothing is there to answer.
    Away,
    /// It does what it is asked, and the answer never comes.
    Mute,
    /// [`Self::Mute`], of what is written only.
    MuteToWrites,
    /// It never hears what it is asked.
    Deaf,
}

/// Called with each event, before whoever tells of it goes on.
type Hook = Arc<dyn Fn(&Value) + Send + Sync>;
type Target = Arc<dyn Fn(usize) -> (Duration, Result<Value, Error>) + Send + Sync>;

struct World {
    state: Mutex<StateIs>,
    stored: Mutex<HashMap<(String, String), Value>>,
    /// What of it is on disk: a durable write puts its whole scope there.
    disk: Mutex<HashMap<(String, String), Value>>,
    /// Holds the changes of schedules, on their way to State, while it is
    /// taken.
    on_the_way: tokio::sync::Mutex<()>,
    /// What State adds to the answer of a durable write.
    says: Mutex<Value>,
    /// An older State: a deleted key stays, with a `null`.
    keeps_nulls: AtomicBool,
    /// The runs of a schedule cannot be written, the schedule can.
    refuses_runs: AtomicBool,
    connected: AtomicBool,
    targets: Mutex<HashMap<String, Target>>,
    /// They answer, and the engine does not list them yet.
    unlisted: AtomicBool,
    calls: Mutex<Vec<Outgoing>>,
    events: Mutex<Vec<(&'static str, Value)>>,
    on_event: Mutex<Option<Hook>>,
}

fn remote(code: &str, message: &str) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.to_string(),
        stacktrace: None,
    }
}

impl World {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(StateIs::Up),
            stored: Mutex::default(),
            disk: Mutex::default(),
            on_the_way: tokio::sync::Mutex::default(),
            says: Mutex::new(json!({ "durable": true })),
            keeps_nulls: AtomicBool::new(false),
            refuses_runs: AtomicBool::new(false),
            connected: AtomicBool::new(true),
            targets: Mutex::default(),
            unlisted: AtomicBool::new(false),
            calls: Mutex::default(),
            events: Mutex::default(),
            on_event: Mutex::default(),
        })
    }

    fn state_is(&self, state: StateIs) {
        *lock(&self.state) = state;
    }

    /// `function_id` answers `answer` after `delay`.
    fn serves(&self, function_id: &str, delay: Duration, answer: Result<Value, (&str, &str)>) {
        let answer = answer.map_err(|(code, why)| (code.to_string(), why.to_string()));
        self.serves_with(
            function_id,
            Arc::new(move |_| {
                let answer = answer.clone().map_err(|(code, why)| remote(&code, &why));
                (delay, answer)
            }),
        );
    }

    fn serves_with(&self, function_id: &str, target: Target) {
        lock(&self.targets).insert(function_id.to_string(), target);
    }

    fn calls_of(&self, function_id: &str) -> Vec<Outgoing> {
        lock(&self.calls)
            .iter()
            .filter(|call| call.function_id == function_id)
            .cloned()
            .collect()
    }

    fn events_of(&self, function_id: &str) -> Vec<Value> {
        lock(&self.events)
            .iter()
            .filter(|(id, _)| *id == function_id)
            .map(|(_, event)| event.clone())
            .collect()
    }

    fn record(&self, scope: &str, key: &str) -> Value {
        lock(&self.stored)
            .get(&(scope.to_string(), key.to_string()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn on_disk(&self, scope: &str, key: &str) -> Value {
        lock(&self.disk)
            .get(&(scope.to_string(), key.to_string()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// State is killed, and starts again from its disk.
    fn state_crashes(&self) {
        *lock(&self.stored) = lock(&self.disk).clone();
    }

    fn answer_of_state(&self, function_id: &str, payload: &Value) -> Result<Value, Error> {
        let mut stored = lock(&self.stored);
        let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        match function_id {
            "state::claim-namespace" => {
                assert_eq!(payload["functions_prefix"], "cron");
                Ok(json!({ "claimed": true }))
            }
            "cron::state::list" => Ok(stored
                .iter()
                .filter(|((scope, _), _)| *scope == text("scope"))
                .map(|(_, value)| value.clone())
                .collect()),
            "cron::state::get" => Ok(stored
                .get(&(text("scope"), text("key")))
                .cloned()
                .unwrap_or(Value::Null)),
            "cron::state::compare-and-set" => {
                let scope = text("scope");
                let key = (scope.clone(), text("key"));
                let current = stored.get(&key).cloned().unwrap_or(Value::Null);
                let expected = payload.get("expected").cloned().unwrap_or(Value::Null);
                let swapped = current == expected;
                let mut answer = json!({ "swapped": swapped });
                let deletes = payload["value"].is_null();
                if swapped && deletes && !self.keeps_nulls.load(Ordering::SeqCst) {
                    stored.remove(&key);
                } else if swapped {
                    stored.insert(key, payload["value"].clone());
                } else {
                    answer["current"] = current;
                }
                if payload["durable"] == json!(true) {
                    let mut disk = lock(&self.disk);
                    disk.retain(|(of, _), _| *of != scope);
                    disk.extend(
                        stored
                            .iter()
                            .filter(|((of, _), _)| *of == scope)
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                    for (name, value) in lock(&self.says).as_object().unwrap() {
                        answer[name] = value.clone();
                    }
                }
                Ok(answer)
            }
            other => panic!("State has no {other}"),
        }
    }
}

/// One worker's connection to the world.
struct Wire {
    changes: crate::bus::ChatChanges,
    world: Arc<World>,
    /// The worker was killed: nothing it was doing goes on.
    dead: Arc<AtomicBool>,
}

impl Wire {
    async fn alive(&self) {
        if self.dead.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

struct Worker {
    keeper: Arc<Keeper>,
    dead: Arc<AtomicBool>,
}

impl Worker {
    fn new(world: &Arc<World>) -> Self {
        Self::made(world, patience(), SavedTargets::default())
    }

    fn with(world: &Arc<World>, targets: SavedTargets) -> Self {
        Self::made(world, patience(), targets)
    }

    fn with_patience(world: &Arc<World>, patience: Patience) -> Self {
        Self::made(world, patience, SavedTargets::default())
    }

    fn made(world: &Arc<World>, patience: Patience, targets: SavedTargets) -> Self {
        let dead = Arc::new(AtomicBool::new(false));
        let wire = Wire {
            changes: Default::default(),
            world: world.clone(),
            dead: dead.clone(),
        };
        Self {
            keeper: Keeper::start(Arc::new(wire), patience, targets),
            dead,
        }
    }

    /// As `kill -9`.
    fn kill(self) {
        self.dead.store(true, Ordering::SeqCst);
        self.keeper.shutdown();
    }
}

impl std::ops::Deref for Worker {
    type Target = Arc<Keeper>;

    fn deref(&self) -> &Arc<Keeper> {
        &self.keeper
    }
}

impl Bus for Wire {
    fn chat_changes(&self) -> &crate::bus::ChatChanges {
        &self.changes
    }

    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        let world = self.world.clone();
        Box::pin(async move {
            self.alive().await;
            if !world.connected.load(Ordering::SeqCst) {
                return Err(Error::NotConnected);
            }
            let id = call.function_id.clone();
            if id.starts_with("cron::state::") || id == "state::claim-namespace" {
                // As over the wire: never in the same instant.
                tokio::time::sleep(Duration::from_millis(2)).await;
                if id == "cron::state::compare-and-set" && call.payload["scope"] == SCHEDULES {
                    drop(world.on_the_way.lock().await);
                }
                let of_runs =
                    id == "cron::state::compare-and-set" && call.payload["scope"] != SCHEDULES;
                if of_runs && world.refuses_runs.load(Ordering::SeqCst) {
                    return Err(remote("internal", "the disk is full"));
                }
                let state = *lock(&world.state);
                return match state {
                    StateIs::Up => world.answer_of_state(&id, &call.payload),
                    StateIs::Away => Err(remote("function_not_found", "no state worker")),
                    StateIs::Mute => {
                        let _ = world.answer_of_state(&id, &call.payload);
                        Err(Error::Timeout)
                    }
                    StateIs::MuteToWrites => {
                        let answer = world.answer_of_state(&id, &call.payload);
                        match id == "cron::state::compare-and-set" {
                            true => Err(Error::Timeout),
                            false => answer,
                        }
                    }
                    StateIs::Deaf => Err(Error::Timeout),
                };
            }
            if id == crate::fire::FUNCTION_INFO_FN {
                lock(&world.calls).push(call.clone());
                let asked = call.payload["function_id"].as_str().unwrap_or_default();
                let listed = !world.unlisted.load(Ordering::SeqCst);
                return match listed && lock(&world.targets).contains_key(asked) {
                    true => Ok(json!({ "function_id": asked })),
                    false => Err(remote("NOT_FOUND", asked)),
                };
            }
            let nth = world.calls_of(&id).len();
            lock(&world.calls).push(call.clone());
            let target = lock(&world.targets).get(&id).cloned();
            let Some(target) = target else {
                return Err(remote("function_not_found", &format!("no function {id}")));
            };
            let (delay, answer) = target(nth);
            let answered = tokio::time::timeout(call.timeout, tokio::time::sleep(delay)).await;
            self.alive().await;
            match answered {
                Ok(()) => answer,
                Err(_) => Err(Error::Timeout),
            }
        })
    }

    fn emit(&self, function_id: &'static str, event: Value) {
        if !self.dead.load(Ordering::SeqCst) {
            let hook = lock(&self.world.on_event).clone();
            if let Some(hook) = hook {
                hook(&event);
            }
            lock(&self.world.events).push((function_id, event));
        }
    }

    fn connected(&self) -> bool {
        self.world.connected.load(Ordering::SeqCst)
    }
}

const SYNC: &str = "acme::sync";
const HOURLY: &str = "0 0 * * * *";
const EVERY_SECOND: &str = "* * * * * *";

fn patience() -> Patience {
    Patience {
        grace: TimeDelta::seconds(4),
        starting: Duration::from_millis(600),
        after: TimeDelta::milliseconds(50),
        apart: TimeDelta::milliseconds(400),
        look: TimeDelta::milliseconds(200),
    }
}

async fn start(world: &Arc<World>) -> Worker {
    ready(Worker::new(world)).await
}

async fn ready(worker: Worker) -> Worker {
    until("State is found", || worker.store() == Store::Ready).await;
    worker
}

/// How late this process's own timers were at worst while it is kept: a
/// machine starved for about a second passes over a fire of every second,
/// which is then missed, rightly. A test of what the keeper does gives that
/// room, and no more.
pub(super) struct Stalls {
    worst: Arc<std::sync::atomic::AtomicU64>,
    watch: tokio::task::JoinHandle<()>,
}

impl Stalls {
    const STEP: Duration = Duration::from_millis(20);

    pub(super) fn watch() -> Self {
        let worst = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let seen = worst.clone();
        let watch = tokio::spawn(async move {
            loop {
                let before = std::time::Instant::now();
                tokio::time::sleep(Self::STEP).await;
                let late = before.elapsed().saturating_sub(Self::STEP).as_millis();
                seen.fetch_max(u64::try_from(late).unwrap_or(u64::MAX), Ordering::Relaxed);
            }
        });
        Self { worst, watch }
    }

    /// Whether the process was held long enough to pass over a fire.
    pub(super) fn held(&self) -> bool {
        self.worst.load(Ordering::Relaxed) >= 250
    }
}

impl Drop for Stalls {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

fn calling(function_id: &str, input: Value) -> Option<Work> {
    Some(Work::Function(FunctionWork {
        function_id: function_id.to_string(),
        namespace: None,
        input,
    }))
}

fn wanted(expression: &str) -> Wanted {
    Wanted {
        name: Some("Sync the orders".to_string()),
        expression: Some(expression.to_string()),
        target: calling(SYNC, json!({ "full": true })),
        ..Wanted::default()
    }
}

fn grant(name: &str) -> Authority {
    Authority::Harness {
        grant: name.to_string(),
        session_id: None,
    }
}

async fn create(keeper: &Arc<Keeper>, wanted: Wanted) -> String {
    let written = keeper.create(None, wanted, "Acme".to_string()).await;
    written
        .unwrap_or_else(|e| panic!("{e:?}"))
        .kept
        .definition
        .id
        .clone()
}

fn log(keeper: &Arc<Keeper>, id: &str) -> Arc<Log> {
    keeper.get(id).unwrap_or_else(|e| panic!("{e:?}")).log
}

fn code<T>(refused: Outcomes<T>) -> &'static str {
    refused.err().expect("a refusal").code
}

fn with_status(log: &Log, status: RunStatus) -> Vec<Run> {
    log.runs
        .iter()
        .filter(|run| run.status == status)
        .cloned()
        .collect()
}

/// Each call of the target is one run, and no scheduled time has two.
fn never_twice(world: &World, log: &Log) {
    let called: Vec<String> = world
        .calls_of(SYNC)
        .into_iter()
        .map(|call| call.trace_id.expect("each run has its trace"))
        .collect();
    let distinct: HashSet<&String> = called.iter().collect();
    assert_eq!(
        distinct.len(),
        called.len(),
        "a run called its target twice"
    );
    let started: Vec<&Run> = log
        .active
        .iter()
        .chain(&log.runs)
        .filter(|run| run.status.started() && run.scheduled_at.is_some())
        .collect();
    let times: HashSet<_> = started.iter().map(|run| run.scheduled_at).collect();
    assert_eq!(
        times.len(),
        started.len(),
        "a scheduled time ran twice: {log:?}"
    );
}

/// A schedule as an earlier worker left it in State, whose fires counted from
/// `ago` on, and which last dealt with the one at `cursor`.
fn left_behind(world: &World, wanted: Wanted, ago: TimeDelta, log: Option<Log>) -> String {
    let then = Utc::now() - ago;
    let definition = Definition::new(new_id(), wanted, "Acme".to_string(), then).unwrap();
    let id = definition.id.clone();
    let mut stored = lock(&world.stored);
    let value = serde_json::to_value(&definition).unwrap();
    stored.insert((SCHEDULES.to_string(), id.clone()), value);
    if let Some(log) = log {
        let log = Log {
            id: id.clone(),
            ..log
        };
        let value = serde_json::to_value(&log).unwrap();
        stored.insert((runs_of(&id), id.clone()), value);
    }
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_schedule_calls_its_target_at_each_of_its_times() {
    let stalls = Stalls::watch();
    let world = World::new();
    world.serves(SYNC, Duration::from_millis(20), Ok(json!({ "synced": 3 })));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    until("three runs", || log(&keeper, &id).totals.ok >= 3).await;
    let log = log(&keeper, &id);
    never_twice(&world, &log);
    assert_eq!(log.totals.failed, 0);
    let passed_over = log.totals.missed + log.totals.skipped;
    assert!(passed_over == 0 || stalls.held(), "{:?}", log.totals);
    let call = &world.calls_of(SYNC)[0];
    assert_eq!(
        call.payload,
        json!({ "full": true }),
        "the input as it was given"
    );
    assert_eq!(call.timeout, Duration::from_secs(600));
    // Every second is dense: counted by the hour, and only the last kept.
    assert!(log.runs.is_empty());
    assert!(log.hours[0].ok >= 1 && log.hours[0].took_ms >= 20);
    let last = log.latest.clone().unwrap();
    assert_eq!(last.status, RunStatus::Ok);
    assert!(last.started_at >= last.scheduled_at);
    let events = world.events_of(ON_RUN_FN);
    let statuses: Vec<_> = events.iter().map(|e| e["run"]["status"].clone()).collect();
    assert_eq!(&statuses[..2], [json!("running"), json!("ok")]);
    assert_eq!(events[0]["schedule_id"], json!(id));
    assert_eq!(events[0]["run"]["id"], events[1]["run"]["id"]);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_run_says_why_and_the_next_one_still_comes() {
    let world = World::new();
    let target: Target = Arc::new(|nth| match nth {
        0 => (Duration::ZERO, Err(remote("TARGET_ERROR", "disk is full"))),
        _ => (Duration::ZERO, Ok(Value::Null)),
    });
    world.serves_with(SYNC, target);
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    until("a good run after", || log(&keeper, &id).totals.ok >= 1).await;
    let log = log(&keeper, &id);
    assert_eq!(log.totals.failed, 1);
    let failed = &with_status(&log, RunStatus::Failed)[0];
    assert_eq!(failed.error.as_deref(), Some("TARGET_ERROR: disk is full"));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_is_not_there_is_a_failed_run() {
    let world = World::new();
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    keeper.run_now(&id, None).await.unwrap();
    until("it failed", || log(&keeper, &id).totals.failed == 1).await;
    let error = log(&keeper, &id).runs[0].error.clone().unwrap();
    assert!(error.contains("function_not_found"), "{error}");
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_takes_too_long_fails() {
    let world = World::new();
    world.serves(SYNC, Duration::from_secs(60), Ok(Value::Null));
    let keeper = start(&world).await;
    let wanted = Wanted {
        timeout_ms: Some(1000),
        ..wanted(HOURLY)
    };
    let id = create(&keeper, wanted).await;
    keeper.run_now(&id, None).await.unwrap();
    until("it failed", || log(&keeper, &id).totals.failed == 1).await;
    let run = log(&keeper, &id).runs[0].clone();
    assert_eq!(run.error.as_deref(), Some("no answer after 1 s"));
    assert!(run.took_ms.unwrap() >= 1000);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_cut_by_a_restart_is_interrupted_and_never_made_again() {
    let world = World::new();
    world.serves(SYNC, Duration::from_secs(60), Ok(Value::Null));
    let first = start(&world).await;
    // Skips while it works, so that one time is claimed and no other.
    let id = create(&first, wanted(EVERY_SECOND)).await;
    until("a run started", || !log(&first, &id).active.is_empty()).await;
    let cut = log(&first, &id).active[0].clone();
    first.kill();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));

    let second = start(&world).await;
    until("the next ones ran", || log(&second, &id).totals.ok >= 2).await;
    let log = log(&second, &id);
    assert_eq!(log.totals.interrupted, 1);
    let interrupted = &with_status(&log, RunStatus::Interrupted)[0];
    assert_eq!(interrupted.id, cut.id);
    assert_eq!(interrupted.scheduled_at, cut.scheduled_at);
    never_twice(&world, &log);
    second.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_run_again_the_time_it_already_ran() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    for _ in 0..5 {
        let keeper = start(&world).await;
        let id = match keeper.all().first() {
            Some(kept) => kept.definition.id.clone(),
            None => create(&keeper, wanted(EVERY_SECOND)).await,
        };
        let before = log(&keeper, &id).totals.ok;
        until("it runs", || log(&keeper, &id).totals.ok > before).await;
        never_twice(&world, &log(&keeper, &id));
        keeper.kill();
    }
    // One call for each fire counted, over all five.
    let keeper = start(&world).await;
    let log = keeper.all()[0].log.clone();
    let counted = log.totals.ok + log.totals.interrupted;
    let called = world.calls_of(SYNC).len() as u64;
    assert!(
        called <= log.fired && counted <= log.fired,
        "{called} {log:?}"
    );
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_passed_while_it_was_away_is_missed_by_default() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let id = left_behind(&world, wanted(HOURLY), TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    until("it is written", || log(&keeper, &id).totals.missed > 0).await;
    let log = log(&keeper, &id);
    assert_eq!(log.totals.missed, 5);
    assert_eq!(log.runs.len(), 1, "one row for all five: {log:?}");
    assert_eq!(log.runs[0].count, Some(5));
    let (first, last) = (
        log.runs[0].scheduled_at.unwrap(),
        log.runs[0].until.unwrap(),
    );
    assert_eq!(last - first, 4 * 3_600_000);
    assert_eq!(log.last_scheduled_at, Some(last));
    assert!(world.calls_of(SYNC).is_empty());
    keeper.kill();

    // And once is enough.
    let again = start(&world).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(self::log(&again, &id).totals.missed, 5);
    again.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn run_once_runs_once_however_many_were_missed() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let wanted = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let id = left_behind(&world, wanted, TimeDelta::hours(48), None);
    let keeper = start(&world).await;
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let log = log(&keeper, &id);
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert_eq!((log.totals.ok, log.totals.missed), (1, 47));
    let ran = &with_status(&log, RunStatus::Ok)[0];
    assert!(ran.late);
    assert_eq!(ran.scheduled_at, log.last_scheduled_at);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_makes_up_for_others_waits_for_its_target_to_be_back() {
    let world = World::new();
    let once = || Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let late = left_behind(&world, once(), TimeDelta::hours(3), None);
    let keeper = start(&world).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(
        *log(&keeper, &late),
        Log::of(&late),
        "nothing is claimed yet"
    );
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    until("it ran", || log(&keeper, &late).totals.ok == 1).await;
    keeper.kill();

    // But not for ever.
    let world = World::new();
    let late = left_behind(&world, once(), TimeDelta::hours(3), None);
    let keeper = start(&world).await;
    until("it failed", || log(&keeper, &late).totals.failed == 1).await;
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_was_missed_while_it_was_paused_or_had_other_times() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let paused = Wanted {
        enabled: Some(false),
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let id = left_behind(&world, paused, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    keeper.resume(&id, None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*log(&keeper, &id), Log::of(&id));
    assert!(world.calls_of(SYNC).is_empty());
    let other = Wanted {
        expression: Some("0 30 * * * *".to_string()),
        ..Wanted::default()
    };
    keeper.update(&id, None, other).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*log(&keeper, &id), Log::of(&id));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn state_may_start_after_the_worker() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let id = left_behind(&world, wanted(EVERY_SECOND), TimeDelta::zero(), None);
    world.state_is(StateIs::Away);
    let keeper = Worker::new(&world);
    assert_eq!(keeper.store(), Store::Starting);
    let refused = keeper
        .create(None, wanted(HOURLY), "Acme".to_string())
        .await;
    assert_eq!(code(refused), codes::STORE_UNAVAILABLE);
    // After a while it is not starting, it is not there.
    until("given up on", || keeper.store() == Store::None).await;
    let refused = keeper
        .create(None, wanted(HOURLY), "Acme".to_string())
        .await;
    let refusal = refused.err().unwrap();
    assert_eq!(refusal.code, codes::STORE_UNAVAILABLE);
    assert!(
        refusal.message.contains("worker=state"),
        "{}",
        refusal.message
    );
    assert_eq!(code(keeper.get("any")), codes::STORE_UNAVAILABLE);

    world.state_is(StateIs::Up);
    until("found", || keeper.store() == Store::Ready).await;
    until("it runs", || log(&keeper, &id).totals.ok >= 1).await;
    assert_eq!(code(keeper.get("any")), codes::SCHEDULE_NOT_FOUND);
    let ready = json!({ "change": "ready" });
    assert!(world.events_of(ON_SCHEDULE_CHANGED_FN).contains(&ready));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fire_waits_for_state_a_while_and_is_missed_after_that() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    until("it runs", || log(&keeper, &id).totals.ok >= 1).await;
    world.state_is(StateIs::Away);
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let called = world.calls_of(SYNC).len();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(world.calls_of(SYNC).len(), called, "nothing runs unclaimed");
    world.state_is(StateIs::Up);
    let before = log(&keeper, &id).totals.ok;
    until("it runs again", || log(&keeper, &id).totals.ok > before + 1).await;
    let log = log(&keeper, &id);
    assert!(log.totals.missed >= 3, "{log:?}");
    assert!(log.active.is_empty() || log.active.len() == 1);
    never_twice(&world, &log);
    // What ran, what was written off and what is in progress are all there is.
    assert_eq!(world.calls_of(SYNC).len() as u64, log.fired);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fire_that_finds_state_away_still_runs_if_it_is_back_soon() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let at = instant((now_ms() / 1000 + 3) * 1000);
    let once = at.format("%-S %-M %-H %-d %-m * %Y").to_string();
    let mut ids = Vec::new();
    for _ in 0..10 {
        ids.push(create(&keeper, wanted(&once)).await);
    }
    let reaches = |offset: i64| async move {
        let left = at + TimeDelta::milliseconds(offset) - Utc::now();
        tokio::time::sleep(left.to_std().unwrap_or_default()).await;
    };
    // State is found again between the first try to claim the fire and the
    // second: whoever reads it must not take the fire for a missed one.
    reaches(-1300).await;
    world.state_is(StateIs::Away);
    assert_eq!(code(keeper.pause(&ids[0]).await), codes::STORE_UNAVAILABLE);
    reaches(60).await;
    world.state_is(StateIs::Up);
    until("all ran", || {
        ids.iter().all(|id| log(&keeper, id).totals.ok == 1)
    })
    .await;
    assert_eq!(world.calls_of(SYNC).len(), ids.len());
    for id in &ids {
        assert_eq!(log(&keeper, id).totals.missed, 0);
    }
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_whose_answer_was_lost_runs_once() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    // Fires once, two seconds from now or so.
    let at = Utc::now() + TimeDelta::milliseconds(2200);
    let once = at.format("%-S %-M %-H %-d %-m * %Y").to_string();
    let id = create(&keeper, wanted(&once)).await;
    world.state_is(StateIs::MuteToWrites);
    until("the claim is written", || {
        world.record(&runs_of(&id), &id)["active"][0]["id"].is_string()
    })
    .await;
    assert!(world.calls_of(SYNC).is_empty(), "not before it knows");
    world.state_is(StateIs::Up);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let log = log(&keeper, &id);
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert_eq!((log.fired, log.totals.missed), (1, 0));
    assert_eq!(world.record(&runs_of(&id), &id)["active"], json!([]));
    keeper.shutdown();
}

/// State has the claim and its answer was lost; then the schedule is given
/// another target, before the claim is asked for again.
#[tokio::test(flavor = "multi_thread")]
async fn a_claim_asked_for_again_is_of_the_schedule_it_was_made_for() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    world.serves("acme::other", Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let at = Utc::now() + TimeDelta::milliseconds(2200);
    let once = at.format("%-S %-M %-H %-d %-m * %Y").to_string();
    let id = create(&keeper, wanted(&once)).await;
    world.state_is(StateIs::MuteToWrites);
    until("the claim is written", || {
        world.record(&runs_of(&id), &id)["active"][0]["id"].is_string()
    })
    .await;
    world.state_is(StateIs::Up);
    let other = Wanted {
        target: calling("acme::other", Value::Null),
        ..Wanted::default()
    };
    keeper.update(&id, None, other).await.unwrap();
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert!(world.calls_of("acme::other").is_empty());
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_nobody_waited_for_is_interrupted_when_state_is_back() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    world.state_is(StateIs::MuteToWrites);
    // It says so: the run is in the history, and nothing was called.
    assert_eq!(
        code(keeper.run_now(&id, None).await),
        codes::OUTCOME_UNKNOWN
    );
    assert_eq!(
        world.record(&runs_of(&id), &id)["active"][0]["status"],
        "running"
    );
    world.state_is(StateIs::Up);
    until("it is settled", || {
        log(&keeper, &id).totals.interrupted == 1
    })
    .await;
    assert!(world.calls_of(SYNC).is_empty());
    // One that State never heard of is nowhere.
    world.state_is(StateIs::Deaf);
    assert_eq!(
        code(keeper.run_now(&id, None).await),
        codes::STORE_UNAVAILABLE
    );
    assert_eq!(world.record(&runs_of(&id), &id)["active"], json!([]));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_whose_answer_was_lost_is_read_again() {
    let world = World::new();
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    world.state_is(StateIs::Mute);
    assert_eq!(code(keeper.pause(&id).await), codes::OUTCOME_UNKNOWN);
    world.state_is(StateIs::Up);
    until("it is as State has it", || {
        !keeper.get(&id).unwrap().definition.enabled
    })
    .await;
    world.state_is(StateIs::Mute);
    assert_eq!(code(keeper.delete(&id).await), codes::OUTCOME_UNKNOWN);
    world.state_is(StateIs::Up);
    until("it is gone", || keeper.all().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(keeper.all().is_empty() && world.record(SCHEDULES, &id).is_null());
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_state_in_memory_is_said_to_be_one() {
    for (says, durable) in [
        (json!({ "durable": true }), true),
        (json!({ "durable": true, "volatile": true }), false),
        // Before State had durable writes.
        (json!({}), false),
    ] {
        let world = World::new();
        *lock(&world.says) = says;
        let keeper = start(&world).await;
        assert_eq!(keeper.durable(), None);
        let written = keeper
            .create(None, wanted(HOURLY), "Acme".to_string())
            .await;
        assert_eq!(written.ok().unwrap().durable, durable);
        assert_eq!(keeper.durable(), Some(durable));
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_state_that_lost_everything_gets_it_back() {
    lost_everything(json!({ "durable": true })).await;
    lost_everything(json!({ "durable": true, "volatile": true })).await;
}

async fn lost_everything(says: Value) {
    let world = World::new();
    *lock(&world.says) = says;
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    let quiet = create(&keeper, wanted(HOURLY)).await;
    until("it runs", || log(&keeper, &id).totals.ok >= 1).await;
    let before = log(&keeper, &id).totals.ok;
    world.state_is(StateIs::Away);
    until("it is noticed", || keeper.store() != Store::Ready).await;
    lock(&world.stored).clear();
    world.state_is(StateIs::Up);
    until("it runs again", || log(&keeper, &id).totals.ok > before + 1).await;
    for id in [&id, &quiet] {
        assert_eq!(world.record(SCHEDULES, id)["id"], json!(id));
    }
    never_twice(&world, &log(&keeper, &id));

    // Nor does it take the loss for a deletion when nobody noticed it was
    // away: a fire looks at the schedule first, and finds nothing at all.
    let before = log(&keeper, &id).totals.ok;
    lock(&world.stored).clear();
    until("it runs on", || {
        keeper
            .get(&id)
            .is_ok_and(|kept| kept.log.totals.ok > before)
    })
    .await;
    for id in [&id, &quiet] {
        assert_eq!(world.record(SCHEDULES, id)["id"], json!(id));
    }

    // The next write may be what finds nothing.
    lock(&world.stored).clear();
    keeper.pause(&quiet).await.unwrap();
    assert_eq!(world.record(SCHEDULES, &quiet)["enabled"], json!(false));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_schedule_deleted_elsewhere_stays_deleted() {
    deleted_elsewhere(json!({ "durable": true })).await;
    deleted_elsewhere(json!({ "durable": true, "volatile": true })).await;
}

async fn deleted_elsewhere(says: Value) {
    let world = World::new();
    *lock(&world.says) = says;
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    world.state_is(StateIs::Away);
    let _ = keeper.pause(&id).await;
    until("it is noticed", || keeper.store() != Store::Ready).await;
    // By another worker, while this one cannot see it.
    lock(&world.stored).retain(|(_, key), _| *key != id);
    world.state_is(StateIs::Up);
    until("State is found", || keeper.store() == Store::Ready).await;
    assert!(keeper.all().is_empty());
    assert!(world.record(SCHEDULES, &id).is_null());
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_interrupts_the_runs_in_progress() {
    let world = World::new();
    world.serves(SYNC, Duration::from_secs(60), Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    let run = keeper.run_now(&id, None).await.unwrap().run;
    until("it was called", || !world.calls_of(SYNC).is_empty()).await;
    world.connected.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(400)).await;
    world.connected.store(true, Ordering::SeqCst);
    until("it is written", || {
        log(&keeper, &id).totals.interrupted == 1
    })
    .await;
    let log = log(&keeper, &id);
    assert_eq!(log.runs[0].id, run.id);
    assert!(log.runs[0].took_ms.unwrap() < 10_000);
    assert_eq!(world.calls_of(SYNC).len(), 1);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fire_during_a_run_is_skipped_or_waits() {
    for overlap in [Overlap::Skip, Overlap::Queue] {
        let world = World::new();
        let working = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        world.serves(SYNC, Duration::from_millis(1400), Ok(Value::Null));
        let keeper = start(&world).await;
        let every_second = Wanted {
            overlap: Some(overlap),
            ..wanted(EVERY_SECOND)
        };
        let id = create(&keeper, every_second).await;
        until("three runs", || {
            let now = log(&keeper, &id).active.len();
            working.store(now, Ordering::SeqCst);
            most.fetch_max(now, Ordering::SeqCst);
            log(&keeper, &id).totals.ok >= 3
        })
        .await;
        let log = log(&keeper, &id);
        never_twice(&world, &log);
        // One ends as the next is claimed: never more than that.
        assert!(most.load(Ordering::SeqCst) <= 2);
        match overlap {
            Overlap::Skip => assert!(log.totals.skipped >= 2, "{log:?}"),
            Overlap::Queue => assert_eq!(log.totals.skipped + log.totals.missed, 0, "{log:?}"),
        }
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_runs_by_hand_once_at_a_time_paused_or_not() {
    let world = World::new();
    world.serves(SYNC, Duration::from_millis(300), Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    keeper.pause(&id).await.unwrap();
    let run = keeper.run_now(&id, None).await.unwrap().run;
    assert_eq!((run.status, run.scheduled_at), (RunStatus::Running, None));
    assert_eq!(
        code(keeper.run_now(&id, None).await),
        codes::ALREADY_RUNNING
    );
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let log = log(&keeper, &id);
    assert_eq!(
        (log.fired, log.last_scheduled_at),
        (0, None),
        "no fire of its own"
    );
    assert_eq!(log.runs[0].id, run.id);
    let refused = keeper.run_now("nobody", None).await;
    assert_eq!(code(refused), codes::SCHEDULE_NOT_FOUND);
    keeper.shutdown();
}

/// Prevents: a run whose chat nobody finds, since its schedule has none.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_a_chat_of_its_own_says_which() {
    let world = World::new();
    world.serves(
        "harness::send",
        Duration::ZERO,
        Ok(json!({ "accepted": true })),
    );
    world.serves(
        "harness::status",
        Duration::ZERO,
        Ok(json!({ "status": "completed" })),
    );
    let keeper = start(&world).await;
    let agent = json!({ "prompt": "Look", "model": "acme/small", "each_run": "new_chat" });
    let agents = Wanted {
        target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
        ..wanted(HOURLY)
    };
    let id = create(&keeper, agents).await;
    let run = keeper.run_now(&id, None).await.unwrap().run;
    let chat = Some(format!("cron-{id}-{}", run.id));
    assert_eq!(log(&keeper, &id).active[0].session_id, chat);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).runs[0].session_id, chat);
    let sent = world.calls_of("harness::send");
    assert_eq!(sent[0].payload["session_id"], json!(chat));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_if_counts_as_a_good_fire_without_a_chat_and_run_now_bypasses_it() {
    let world = World::new();
    let no = json!({ "decision": "skip", "reason": "no orders" });
    world.serves(SYNC, Duration::ZERO, Ok(no));
    for name in ["harness::send", "harness::status"] {
        world.serves(name, Duration::ZERO, Ok(json!({ "status": "completed" })));
    }
    let checked = |function_id| {
        let agent =
            json!({ "prompt": "Look", "model": "m", "only_if": { "function_id": function_id } });
        let wanted = Wanted {
            target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
            missed: Some(Missed::RunOnce),
            max_fires: Some(Some(1)),
            ..wanted(HOURLY)
        };
        left_behind(&world, wanted, TimeDelta::hours(1), None)
    };
    let id = checked(SYNC);
    let missing = checked("acme::missing");
    let keeper = start(&world).await;
    until("both ended", || {
        log(&keeper, &id).totals.ok == 1 && log(&keeper, &missing).totals.failed == 1
    })
    .await;
    let history = log(&keeper, &id);
    let run = &history.runs[0];
    assert_eq!(history.fired, 1);
    assert!(
        keeper
            .get(&id)
            .unwrap()
            .definition
            .is_over(history.fired, now_ms())
    );
    assert_eq!(run.status, RunStatus::Ok);
    assert!(run.nothing_to_do && !run.quiet && run.session_id.is_none());
    assert_eq!(
        (run.reason.as_deref(), &run.error),
        (Some("no orders"), &None)
    );
    let calls = world.calls_of(SYNC);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].trace_id.as_ref(), Some(&run.id));
    assert_eq!(calls[0].payload, json!({}));
    until("the event arrived", || {
        world
            .events_of(ON_RUN_FN)
            .iter()
            .any(|event| event["run"]["id"] == run.id && event["run"]["nothing_to_do"] == true)
    })
    .await;
    let other = log(&keeper, &missing);
    assert_eq!(other.runs[0].status, RunStatus::Failed);
    assert!(other.runs[0].session_id.is_none());
    assert!(
        other.runs[0]
            .error
            .as_deref()
            .unwrap()
            .contains("acme::missing was not found")
    );
    assert!(world.calls_of("harness::send").is_empty());
    keeper.run_now(&id, None).await.unwrap();
    until("it ran by hand", || log(&keeper, &id).totals.ok == 2).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert_eq!(world.calls_of("harness::send").len(), 1);
    assert_eq!(log(&keeper, &id).fired, 1);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_start_fresh_fails_the_run_without_sending() {
    let world = World::new();
    let keeper = start(&world).await;
    let agent = json!({ "prompt": "Look", "model": "acme/small", "each_run": "fresh_session" });
    let agents = Wanted {
        target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
        ..wanted(HOURLY)
    };
    let id = create(&keeper, agents).await;
    keeper.run_now(&id, None).await.unwrap();
    until("it failed", || log(&keeper, &id).totals.failed == 1).await;
    let run = &log(&keeper, &id).runs[0];
    assert_eq!(run.session_id, Some(format!("cron-{id}")));
    assert!(
        run.error
            .as_deref()
            .unwrap()
            .contains("start a fresh session")
    );
    assert!(world.calls_of("harness::send").is_empty());
    keeper.shutdown();
}

/// Prevents: a client that tells a person of a run that found nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_run_is_said_to_be_one_in_the_history_and_the_event() {
    let world = World::new();
    let turn = json!({ "accepted": true, "status": "completed", "turn_id": "t-1" });
    for function in ["harness::send", "harness::status"] {
        world.serves(function, Duration::ZERO, Ok(turn.clone()));
    }
    world.serves(
        "session::list",
        Duration::ZERO,
        Ok(json!({ "sessions": [] })),
    );
    let says = |role: &str, text: &str| json!({ "message": { "role": role, "content": [{ "type": "text", "text": text }] } });
    let keeper = start(&world).await;
    for quiet in [true, false] {
        let agent = json!({ "prompt": "Look", "model": "acme/small", "quiet": quiet });
        let agents = Wanted {
            target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
            ..wanted(HOURLY)
        };
        let id = create(&keeper, agents).await;
        let before = world.calls_of("harness::send").len();
        keeper.run_now(&id, None).await.unwrap();
        // The chat has the prompt as it was sent, with the time in it. Cron
        // looks at it some seconds later.
        until("it is sent", || {
            world.calls_of("harness::send").len() > before
        })
        .await;
        let sent = &world.calls_of("harness::send")[before].payload;
        let chat = json!({ "messages": [
            says("user", sent["message"].as_str().unwrap()),
            says("assistant", "Nothing to report."),
        ] });
        world.serves("session::messages-tail", Duration::ZERO, Ok(chat));
        until("it ran", || log(&keeper, &id).totals.ok == 1).await;
        assert_eq!(log(&keeper, &id).runs[0].quiet, quiet);
        until("it is told", || {
            world.events_of(ON_RUN_FN).iter().any(|event| {
                event["schedule_id"] == json!(id)
                    && event["run"]["status"] == "ok"
                    && (event["run"]["quiet"] == true) == quiet
            })
        })
        .await;
    }
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_ends_after_its_last_fire() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let twice = Wanted {
        max_fires: Some(Some(2)),
        ..wanted(EVERY_SECOND)
    };
    let twice = create(&keeper, twice).await;
    let soon = Wanted {
        expires_at: Some(Some(now_ms() - now_ms().rem_euclid(1000) + 2000)),
        ..wanted(EVERY_SECOND)
    };
    let soon = create(&keeper, soon).await;
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert_eq!(log(&keeper, &twice).fired, 2);
    assert!(log(&keeper, &soon).fired <= 1, "the end is not in it");
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_of_runs_holds_after_a_crash() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let worker = start(&world).await;
    let twice = Wanted {
        max_fires: Some(Some(2)),
        ..wanted(EVERY_SECOND)
    };
    let id = create(&worker, twice).await;
    until("both ran", || log(&worker, &id).totals.ok == 2).await;
    worker.kill();
    world.state_crashes();
    let worker = start(&world).await;
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(world.calls_of(SYNC).len(), 2);
    assert_eq!(log(&worker, &id).fired, 2);
    worker.shutdown();
}

/// A fire that comes while State writes a limit down is one of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_claimed_as_a_limit_is_set_counts_after_a_crash() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let worker = start(&world).await;
    let id = create(&worker, wanted(EVERY_SECOND)).await;
    let on_the_way = world.on_the_way.lock().await;
    let limit = tokio::spawn({
        let (keeper, id) = (worker.keeper.clone(), id.clone());
        async move {
            let limited = Wanted {
                max_fires: Some(Some(1000)),
                ..Wanted::default()
            };
            keeper.update(&id, None, limited).await.is_ok()
        }
    });
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let before = log(&worker, &id).fired;
    drop(on_the_way);
    assert!(limit.await.unwrap());
    until("the fire that waited runs", || {
        log(&worker, &id).fired > before
    })
    .await;
    let kept = world.on_disk(&runs_of(&id), &id);
    assert!(kept["fired"].as_u64() > Some(before), "{kept}");
    worker.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_made_over_the_revision_it_was_read_at() {
    let world = World::new();
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    let rename = |name: &str| Wanted {
        name: Some(name.to_string()),
        ..Wanted::default()
    };
    let written = keeper.update(&id, Some(1), rename("Orders")).await.ok();
    assert_eq!(written.unwrap().kept.definition.revision, 2);
    let late = keeper.update(&id, Some(1), rename("Late")).await;
    assert_eq!(code(late), codes::REVISION_CONFLICT);
    let definition = keeper.get(&id).unwrap().definition;
    assert_eq!(
        (definition.name.as_str(), definition.revision),
        ("Orders", 2)
    );
    // Nor does one resume what it did not read, paused or not.
    for paused in [false, true] {
        let late = keeper.resume(&id, Some(1)).await;
        assert_eq!(code(late), codes::REVISION_CONFLICT);
        assert_eq!(keeper.get(&id).unwrap().definition.enabled, !paused);
        if !paused {
            keeper.pause(&id).await.unwrap();
        }
    }
    let resumed = keeper.resume(&id, Some(3)).await.ok().unwrap();
    assert!(resumed.kept.definition.enabled);
    let changes: Vec<_> = world
        .events_of(ON_SCHEDULE_CHANGED_FN)
        .into_iter()
        .map(|event| (event["change"].clone(), event["revision"].clone()))
        .collect();
    assert_eq!(
        changes,
        [
            (json!("ready"), Value::Null),
            (json!("created"), json!(1)),
            (json!("updated"), json!(2)),
            (json!("paused"), json!(3)),
            (json!("resumed"), json!(4)),
        ]
    );
    keeper.shutdown();
}

/// Any agent may observe the two events, whoever the schedule is of.
#[tokio::test(flavor = "multi_thread")]
async fn the_events_say_ids_times_and_states_and_nothing_else() {
    let secret = "s3cret";
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Err(("DENIED", secret)));
    world.serves("harness::send", Duration::ZERO, Err(("DENIED", secret)));
    let keeper = start(&world).await;
    let named = Wanted {
        name: Some(secret.to_string()),
        target: calling(SYNC, json!({ "token": secret })),
        ..wanted(HOURLY)
    };
    let called = create(&keeper, named.clone()).await;
    let agent = json!({ "agent": { "prompt": secret, "session_id": secret, "model": secret } });
    let agent_run = Wanted {
        target: Some(serde_json::from_value(agent).unwrap()),
        ..named
    };
    let agent_run = create(&keeper, agent_run).await;
    for id in [&called, &agent_run] {
        keeper.run_now(id, None).await.unwrap();
        until("it failed", || log(&keeper, id).totals.failed == 1).await;
        assert!(log(&keeper, id).latest.as_ref().unwrap().error.is_some());
        keeper.pause(id).await.unwrap();
        keeper.delete(id).await.unwrap();
    }
    let fields = |event: &Value| -> Vec<String> {
        let fields = event.as_object().unwrap().keys();
        fields.cloned().collect()
    };
    let runs = world.events_of(ON_RUN_FN);
    assert_eq!(runs.len(), 4);
    for (event, ended) in runs.iter().zip([false, true, false, true]) {
        assert_eq!(fields(event), ["run", "schedule_id"]);
        let expected: &[&str] = match ended {
            false => &["id", "started_at", "status"],
            true => &["id", "started_at", "status", "took_ms"],
        };
        assert_eq!(fields(&event["run"]), expected);
    }
    let changes = world.events_of(ON_SCHEDULE_CHANGED_FN);
    for event in &changes {
        let expected: &[&str] = match event["change"].as_str().unwrap() {
            "ready" => &["change"],
            "created" => &["change", "enabled", "id", "next_at", "revision"],
            "paused" => &["change", "enabled", "id", "revision"],
            "deleted" => &["change", "id", "revision"],
            other => panic!("{other}"),
        };
        assert_eq!(fields(event), expected);
    }
    assert_eq!(changes.len(), 7);
    assert!(!json!([runs, changes]).to_string().contains(secret));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_schedule_leaves_nothing_and_stops() {
    for keeps_nulls in [false, true] {
        let world = World::new();
        world.keeps_nulls.store(keeps_nulls, Ordering::SeqCst);
        world.serves(SYNC, Duration::from_millis(500), Ok(Value::Null));
        let keeper = start(&world).await;
        let id = create(&keeper, wanted(EVERY_SECOND)).await;
        until("a run is in progress", || {
            !log(&keeper, &id).active.is_empty()
        })
        .await;
        keeper.delete(&id).await.unwrap();
        let called = world.calls_of(SYNC).len();
        assert_eq!(code(keeper.get(&id)), codes::SCHEDULE_NOT_FOUND);
        assert_eq!(code(keeper.delete(&id).await), codes::SCHEDULE_NOT_FOUND);
        tokio::time::sleep(Duration::from_millis(2200)).await;
        assert_eq!(world.calls_of(SYNC).len(), called);
        assert!(
            world.record(SCHEDULES, &id).is_null() && world.record(&runs_of(&id), &id).is_null()
        );
        keeper.kill();
        // Nor does it come back with a restart.
        let again = start(&world).await;
        assert!(again.all().is_empty() && again.broken().is_empty());
        again.shutdown();
    }
}

/// Changes what State has behind the worker's back.
fn tamper(world: &World, scope: &str, id: &str, change: impl Fn(&mut Value)) {
    let mut stored = lock(&world.stored);
    change(
        stored
            .entry((scope.to_string(), id.to_string()))
            .or_insert_with(|| json!({ "id": id })),
    );
}

/// A stored record is checked as a new schedule is.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_is_no_schedule_is_broken_and_left_as_it_is() {
    let world = with_harness("ok", None);
    let left = || left_behind(&world, wanted(EVERY_SECOND), TimeDelta::hours(1), None);
    let (newer, odd, looping, timeless) = (left(), left(), left(), left());
    let good = left_behind(&world, wanted(HOURLY), TimeDelta::zero(), None);
    tamper(&world, SCHEDULES, &newer, |it| it["colour"] = json!("red"));
    tamper(&world, &runs_of(&newer), &newer, |it| {
        it["colour"] = json!("red")
    });
    // Its cursor is unknown: it could run a time again.
    tamper(&world, &runs_of(&odd), &odd, |it| it["cursor"] = json!(5));
    tamper(&world, SCHEDULES, &looping, |it| {
        it["target"]["function_id"] = json!("cron::schedules::run");
        it["authority"] = json!({ "via": "harness", "grant": "made" });
    });
    tamper(&world, SCHEDULES, &timeless, |it| {
        it["timezone"] = json!("Mars/Olympus")
    });
    tamper(&world, SCHEDULES, "nameless", |it| *it = json!({ "x": 1 }));
    // Two records that say they are the same schedule.
    let twin = world.record(SCHEDULES, &good);
    tamper(&world, SCHEDULES, "twin", |it| *it = twin.clone());
    tamper(&world, &runs_of("gone"), "gone", |_| ());
    let before = lock(&world.stored).clone();

    let keeper = start(&world).await;
    let kept: Vec<_> = keeper
        .all()
        .iter()
        .map(|k| k.definition.id.clone())
        .collect();
    assert_eq!(kept, [good]);
    let why: HashMap<String, String> = keeper
        .broken()
        .into_iter()
        .map(|broken| (broken.id, broken.why))
        .collect();
    assert_eq!(why.len(), 4, "{why:?}");
    assert!(why[&newer].contains("colour"), "{why:?}");
    assert!(why[&odd].contains("its runs"), "{why:?}");
    assert!(why[&looping].contains("cron::schedules::run"), "{why:?}");
    assert!(why[&timeless].contains("Mars/Olympus"), "{why:?}");

    for id in why.keys() {
        let change = Wanted {
            name: Some("Mine".to_string()),
            ..Wanted::default()
        };
        for refused in [
            keeper.get(id).err(),
            keeper.update(id, None, change).await.err(),
            keeper.pause(id).await.err(),
            keeper.resume(id, None).await.err(),
            keeper.run_now(id, None).await.err(),
        ] {
            let refused = refused.expect("a refusal");
            assert_eq!(refused.code, codes::BROKEN_SCHEDULE);
            assert!(refused.message.contains(&why[id]), "{refused:?}");
        }
    }
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert!(world.calls_of(SYNC).is_empty());
    assert!(
        world.record(&runs_of("gone"), "gone").is_null(),
        "a deleted schedule's runs"
    );
    for id in why.keys() {
        for scope in [SCHEDULES.to_string(), runs_of(id)] {
            let was = before.get(&(scope.clone(), id.clone()));
            assert_eq!(&world.record(&scope, id), was.unwrap_or(&Value::Null));
        }
    }

    // It can be deleted, with what it left.
    for id in why.keys() {
        keeper.delete(id).await.unwrap();
        assert!(world.record(SCHEDULES, id).is_null());
        until("its runs are gone", || {
            world.record(&runs_of(id), id).is_null()
        })
        .await;
    }
    assert!(keeper.broken().is_empty());
    until("its grant is released", || released(&world) == ["made"]).await;
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_that_stops_being_one_stops_firing() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    tamper(&world, SCHEDULES, &id, |it| it["timeout_ms"] = json!(1));
    // A change is made over what is stored, which is when it is seen.
    assert_eq!(code(keeper.pause(&id).await), codes::BROKEN_SCHEDULE);
    let called = world.calls_of(SYNC).len();
    assert!(keeper.all().is_empty());
    assert!(keeper.broken()[0].why.contains("timeout_ms"));
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert!(
        world.calls_of(SYNC).len() <= called + 1,
        "one was on its way"
    );
    assert_eq!(world.record(SCHEDULES, &id)["timeout_ms"], 1);
    keeper.delete(&id).await.unwrap();
    assert!(world.record(SCHEDULES, &id).is_null());
    keeper.shutdown();
}

// ── Schedules agents make ─────────────────────────────────────────────────

/// The grants released so far. Each is released once.
fn released(world: &World) -> Vec<String> {
    let mut released: Vec<String> = world
        .calls_of(HARNESS_RELEASE_FN)
        .iter()
        .map(|call| call.payload["grant"].as_str().unwrap().to_string())
        .collect();
    released.sort();
    released
}

fn with_harness(status: &str, error: Option<&str>) -> Arc<World> {
    let world = World::new();
    let mut answer = json!({ "status": status });
    if let Some(error) = error {
        answer["error"] = json!(error);
    }
    world.serves(crate::fire::HARNESS_FIRE_FN, Duration::ZERO, Ok(answer));
    world.serves(
        HARNESS_RELEASE_FN,
        Duration::ZERO,
        Ok(json!({ "released": true })),
    );
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    world
}

fn by_an_agent(expression: &str) -> Wanted {
    Wanted {
        authority: Some(Some(grant("made"))),
        ..wanted(expression)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_schedule_fires_through_the_harness_and_never_around_it() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let id = create(&keeper, by_an_agent(EVERY_SECOND)).await;
    until("it ran", || log(&keeper, &id).totals.ok >= 1).await;
    let log = log(&keeper, &id);
    let call = &world.calls_of(crate::fire::HARNESS_FIRE_FN)[0];
    let at = call.payload["scheduled_at"].as_i64().unwrap();
    assert_eq!(at % 1000, 0);
    assert!(at <= log.last_scheduled_at.unwrap());
    assert_eq!(
        call.payload,
        json!({
            "grant": "made",
            "schedule_id": id,
            "scheduled_at": at,
            "function_id": SYNC,
            "input": { "full": true },
            "timeout_ms": 600_000,
        })
    );
    assert!(call.timeout > Duration::from_secs(600));
    assert!(world.calls_of(SYNC).is_empty());
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_harness_refuses_is_blocked_and_its_absence_fails() {
    let refused = with_harness("blocked", Some("acme::sync needs a person's approval"));
    let failed = with_harness("failed", Some("disk is full"));
    let odd = with_harness("later", None);
    let absent = World::new();
    absent.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    for (world, status, why) in [
        (
            refused,
            RunStatus::Blocked,
            "acme::sync needs a person's approval",
        ),
        (failed, RunStatus::Failed, "disk is full"),
        (odd, RunStatus::Failed, "harness::schedules::fire answered"),
        (absent, RunStatus::Failed, "Nothing was called"),
    ] {
        let keeper = start(&world).await;
        let id = create(&keeper, by_an_agent(HOURLY)).await;
        keeper.run_now(&id, None).await.unwrap();
        until("it ended", || !log(&keeper, &id).runs.is_empty()).await;
        let run = log(&keeper, &id).runs[0].clone();
        assert_eq!(run.status, status);
        assert!(run.error.as_deref().unwrap().contains(why), "{run:?}");
        assert!(world.calls_of(SYNC).is_empty());
        keeper.shutdown();
    }
}

/// Whatever serves the call goes away before it answers: the work may be
/// done, so nothing makes the call again, not even a schedule that makes up
/// for what it missed.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_worker_went_away_is_interrupted_and_not_made_again() {
    let gone = || Err(("invocation_stopped", "Invocation stopped"));
    let harness = with_harness("ok", None);
    harness.serves(crate::fire::HARNESS_FIRE_FN, Duration::ZERO, gone());
    let target = World::new();
    target.serves(SYNC, Duration::ZERO, gone());
    let of_a_person = |expression: &str| wanted(expression);
    for (world, wanted, called, why) in [
        (
            harness,
            by_an_agent as fn(&str) -> Wanted,
            crate::fire::HARNESS_FIRE_FN,
            "the harness stopped in the middle of this run: what it calls may have run or not",
        ),
        (
            target,
            of_a_person,
            SYNC,
            "its worker stopped before the answer",
        ),
    ] {
        let keeper = start(&world).await;
        let makes_up = Wanted {
            missed: Some(Missed::RunOnce),
            ..wanted(HOURLY)
        };
        let id = create(&keeper, makes_up).await;
        keeper.run_now(&id, None).await.unwrap();
        until("it ended", || !log(&keeper, &id).runs.is_empty()).await;
        let run = log(&keeper, &id).runs[0].clone();
        assert_eq!(run.status, RunStatus::Interrupted);
        assert_eq!(run.error.as_deref(), Some(why));
        keeper.shutdown();
        // The next start finds it ended, and leaves it so.
        let keeper = start(&world).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log(&keeper, &id).runs.len(), 1);
        assert_eq!(world.calls_of(called).len(), 1);
        keeper.shutdown();
    }
}

/// The table of "the authority follows the target": what a schedule with
/// `stored` has after `write`, and which grants are then released.
#[tokio::test(flavor = "multi_thread")]
async fn the_authority_follows_the_target() {
    type Write = fn() -> Wanted;
    let time: Write = || Wanted {
        expression: Some("0 30 * * * *".to_string()),
        ..Wanted::default()
    };
    let same: Write = || Wanted {
        target: calling(SYNC, json!({ "full": true })),
        ..Wanted::default()
    };
    let other: Write = || Wanted {
        target: calling("acme::purge", Value::Null),
        ..Wanted::default()
    };
    let other_input: Write = || Wanted {
        target: calling(SYNC, json!({ "full": false })),
        ..Wanted::default()
    };
    let (none, made, new) = (None, Some("made"), Some("new"));
    // write, what it sends, what was stored, what is stored, what is released
    type Row = (Write, Option<Option<&'static str>>, Option<&'static str>);
    let rows: Vec<(Row, Option<&str>, Vec<&str>)> = vec![
        // Doesn't change the target: the stored one, whoever writes.
        ((time, None, made), made, vec![]),
        ((time, Some(new), made), made, vec!["new"]),
        ((time, Some(new), none), none, vec!["new"]),
        ((same, None, made), made, vec![]),
        ((same, Some(new), made), made, vec!["new"]),
        ((same, Some(new), none), none, vec!["new"]),
        // Changes it, with an authority.
        ((other, Some(new), made), new, vec!["made"]),
        ((other, Some(new), none), new, vec![]),
        ((other_input, Some(new), made), new, vec!["made"]),
        // Changes it, without one.
        ((other, None, made), none, vec!["made"]),
        ((other_input, None, made), none, vec!["made"]),
        // Sends `null`: a person takes it over.
        ((time, Some(none), made), none, vec!["made"]),
        ((same, Some(none), made), none, vec!["made"]),
        ((other, Some(none), made), none, vec!["made"]),
        ((time, Some(none), none), none, vec![]),
    ];
    for (at, ((write, sent, before), after, freed)) in rows.into_iter().enumerate() {
        let world = with_harness("ok", None);
        let keeper = start(&world).await;
        let made = Wanted {
            authority: Some(before.map(grant)),
            ..wanted(HOURLY)
        };
        let id = create(&keeper, made).await;
        let write = Wanted {
            authority: sent.map(|sent| sent.map(grant)),
            ..write()
        };
        keeper
            .update(&id, None, write)
            .await
            .unwrap_or_else(|e| panic!("row {at}: {e:?}"));
        let stored = world.record(SCHEDULES, &id);
        assert_eq!(
            stored["authority"]["grant"].as_str(),
            after,
            "row {at}: {stored}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(released(&world), freed, "row {at}");
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_resuming_and_running_keep_the_authority() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    for stored in [Some("made"), None] {
        let made = Wanted {
            authority: Some(stored.map(grant)),
            ..wanted(HOURLY)
        };
        let id = create(&keeper, made).await;
        let of = |world: &World| {
            world.record(SCHEDULES, &id)["authority"]["grant"]
                .as_str()
                .map(str::to_string)
        };
        lock(&world.calls).clear();
        keeper.pause(&id).await.unwrap();
        assert_eq!(of(&world).as_deref(), stored);
        keeper.resume(&id, None).await.unwrap();
        assert_eq!(of(&world).as_deref(), stored);

        // A run under its own grant, which the fire spends: not released.
        keeper.run_now(&id, Some(grant("runs"))).await.unwrap();
        until("it ran", || log(&keeper, &id).totals.ok == 1).await;
        let fires = world.calls_of(crate::fire::HARNESS_FIRE_FN);
        assert_eq!(fires[0].payload["grant"], "runs");
        assert!(fires[0].payload["scheduled_at"].as_i64().unwrap() > 0);
        assert_eq!(of(&world).as_deref(), stored);
        // A person's run of it: under the schedule's own, or under none.
        keeper.run_now(&id, None).await.unwrap();
        until("it ran", || log(&keeper, &id).totals.ok == 2).await;
        let fires = world.calls_of(crate::fire::HARNESS_FIRE_FN);
        assert_eq!(fires.len(), 1 + usize::from(stored.is_some()));
        assert_eq!(world.calls_of(SYNC).len(), usize::from(stored.is_none()));
        assert!(released(&world).is_empty());

        keeper.delete(&id).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(released(&world), stored.into_iter().collect::<Vec<_>>());
    }
    keeper.shutdown();
}

/// A grant is released when no schedule carries it, not when one that does
/// not says its name.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_another_schedule_carries_is_not_released() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let theirs = create(&keeper, by_an_agent(HOURLY)).await;
    let mine = create(&keeper, wanted(HOURLY)).await;
    let renamed = Wanted {
        name: Some("Mine".to_string()),
        authority: Some(Some(grant("made"))),
        ..Wanted::default()
    };
    keeper.update(&mine, None, renamed).await.unwrap();
    assert!(world.record(SCHEDULES, &mine)["authority"].is_null());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(released(&world).is_empty());
    keeper.delete(&theirs).await.unwrap();
    until("it is released", || released(&world) == ["made"]).await;
    keeper.shutdown();
}

/// Whoever wins, the stored authority is the stored target's, and each grant
/// that is not stored is released once.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_belongs_to_whoever_had_the_schedule_when_it_was_claimed() {
    let world = with_harness("ok", None);
    world.serves("acme::other", Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, by_an_agent(HOURLY)).await;
    // It is given to a person. State is slow to write that down, and a run is
    // asked for meanwhile.
    let on_the_way = world.on_the_way.lock().await;
    let change = tokio::spawn({
        let (keeper, id) = (keeper.keeper.clone(), id.clone());
        async move {
            let taken = Wanted {
                target: calling("acme::other", Value::Null),
                authority: Some(None),
                ..Wanted::default()
            };
            keeper.update(&id, None, taken).await.is_ok()
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let run = tokio::spawn({
        let (keeper, id) = (keeper.keeper.clone(), id.clone());
        async move { keeper.run_now(&id, None).await.is_ok() }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(on_the_way);
    assert!(change.await.unwrap() && run.await.unwrap());
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let kept = keeper.get(&id).unwrap();
    let started = kept.log.latest.as_ref().unwrap().started_at;
    let of_the_person = started > kept.definition.owned_since;
    assert_eq!(
        world.calls_of("acme::other").len(),
        usize::from(of_the_person)
    );
    keeper.shutdown();
}

/// A change that comes between a run's claim and its call is of the next one.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_calls_what_it_was_claimed_for() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    world.serves("acme::other", Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    let (started, changed) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    *lock(&world.on_event) = Some(Arc::new({
        let (started, changed) = (started.clone(), changed.clone());
        move |event| {
            if event["run"]["status"] == "running" && !started.swap(true, Ordering::SeqCst) {
                tokio::task::block_in_place(|| {
                    while !changed.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                });
            }
        }
    }));
    keeper.run_now(&id, None).await.unwrap();
    until("it starts", || started.load(Ordering::SeqCst)).await;
    let other = Wanted {
        target: calling("acme::other", Value::Null),
        ..Wanted::default()
    };
    keeper.update(&id, None, other).await.unwrap();
    changed.store(true, Ordering::SeqCst);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert!(world.calls_of("acme::other").is_empty());
    keeper.run_now(&id, None).await.unwrap();
    until("the next one ran", || log(&keeper, &id).totals.ok == 2).await;
    assert_eq!(world.calls_of("acme::other").len(), 1);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_change_racing_a_resume_never_mixes_them_up() {
    let purge = "acme::purge";
    for round in 0..40 {
        let world = with_harness("ok", None);
        let keeper = start(&world).await;
        let made = Wanted {
            enabled: Some(false),
            ..by_an_agent(HOURLY)
        };
        let id = create(&keeper, made).await;
        let retarget = Wanted {
            target: calling(purge, Value::Null),
            authority: (round % 2 == 0).then(|| Some(grant("purge"))),
            ..Wanted::default()
        };
        let back = Wanted {
            target: calling(SYNC, json!({ "full": true })),
            authority: Some(Some(grant("back"))),
            ..Wanted::default()
        };
        let pause = async {
            tokio::time::sleep(Duration::from_millis(round % 5)).await;
            keeper.pause(&id).await
        };
        let (a, b, c, d) = tokio::join!(
            keeper.update(&id, None, retarget),
            keeper.resume(&id, None),
            keeper.update(&id, None, back),
            pause,
        );
        for written in [a, b, c, d] {
            assert!(written.is_ok(), "{:?}", written.err());
        }
        let stored = world.record(SCHEDULES, &id);
        let target = stored["target"]["function_id"].as_str().unwrap();
        let authority = stored["authority"]["grant"].as_str();
        let allowed: &[Option<&str>] = match (target, round % 2 == 0) {
            (SYNC, _) => &[Some("made"), Some("back")],
            (_, true) => &[Some("purge")],
            (_, false) => &[None],
        };
        assert!(allowed.contains(&authority), "round {round}: {stored}");
        let mut grants = vec!["made", "back"];
        if round % 2 == 0 {
            grants.push("purge");
        }
        grants.retain(|grant| Some(*grant) != authority);
        grants.sort_unstable();
        until("the others are released", || {
            released(&world).len() >= grants.len()
        })
        .await;
        assert_eq!(released(&world), grants, "round {round}");
        keeper.shutdown();
    }
}

#[path = "tests/edges.rs"]
mod edges;
