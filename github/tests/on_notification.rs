//! `github::on-notification` as an observer sees it, against
//! `tests/fixtures/notifications-gh.py`: what reaches it, once, and what waits
//! while nobody is there.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;
mod support;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{Engine, wait};
use github::config::Config;
use github::configuration::config_cell;
use github::on_notification::{
    AccountNotification, NotificationsStatus, ON_NOTIFICATION_FN, Pace, health, register_at,
};
use iii_sdk::{Error, IIIClient, ObserverHandle, ObserverOptions, RegisterFunction, Source};
use serde_json::{Value, json};

const TARGET: &str = "chat::on-notification";
/// What `github::info` answers is the process's, so these run one at a time.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The event its handler returns: its request and response format.
#[test]
fn the_event_schema_matches_its_golden() {
    let event = schemars::schema_for!(AccountNotification);
    let event = serde_json::to_string_pretty(&event).unwrap() + "\n";
    support::check_golden("schemas/github.on-notification.event.json", &event).unwrap();
}

/// What the target does with an event.
#[derive(Clone, Copy)]
enum Target {
    Takes,
    /// It observes once: the observer is disposed before the target answers,
    /// as an agent's is.
    TakesOne,
    /// It takes longer than the time between two looks.
    TakesLong,
    Fails,
}

struct World {
    engine: Engine,
    chat: Arc<IIIClient>,
    received: Arc<Mutex<Vec<Value>>>,
    observer: Arc<Mutex<Option<ObserverHandle>>>,
    github: PathBuf,
    dir: tempfile::TempDir,
}

impl World {
    /// With the github worker's connection.
    async fn start(target: Target) -> (Self, Arc<IIIClient>) {
        let dir = tempfile::tempdir().unwrap();
        let github = dir.path().join("github.json");
        std::fs::write(&github, json!({ "threads": [], "interval": 0 }).to_string()).unwrap();
        let mut engine = Engine::start().await;
        let chat = engine.client("chat").await;
        let received: Arc<Mutex<Vec<Value>>> = Arc::default();
        let observer: Arc<Mutex<Option<ObserverHandle>>> = Arc::default();
        let (log, current) = (received.clone(), observer.clone());
        chat.register_function(
            TARGET,
            RegisterFunction::new_async(move |event: Value| {
                let (log, current) = (log.clone(), current.clone());
                async move {
                    log.lock().unwrap().push(event);
                    match target {
                        Target::Takes => {}
                        Target::TakesLong => tokio::time::sleep(Duration::from_millis(400)).await,
                        Target::TakesOne => {
                            let once = current.lock().unwrap().take();
                            if let Some(once) = once {
                                once.dispose().await?;
                            }
                        }
                        Target::Fails => return Err(Error::Handler("no".into())),
                    }
                    Ok::<_, Error>(Value::Null)
                }
            }),
        );
        engine.function("chat", TARGET).await;
        let mut world = Self {
            engine,
            chat,
            received,
            observer,
            github,
            dir,
        };
        let github = world.worker("github").await;
        (world, github)
    }

    /// A github worker, or the next one after a restart.
    async fn worker(&mut self, namespace: &str) -> Arc<IIIClient> {
        let iii = self.engine.client(namespace).await;
        let mut config = Config {
            gh_executable: format!(
                "{}/tests/fixtures/notifications-gh.py",
                env!("CARGO_MANIFEST_DIR")
            ),
            token: self.github.display().to_string(),
            ..Config::default()
        };
        config.webhooks.storage_path = self.dir.path().join("data/store").display().to_string();
        let pace = Pace {
            least: Duration::from_millis(100),
            retry: Duration::from_millis(100),
        };
        register_at(&iii, &config_cell(config), pace).await;
        self.engine.function(namespace, ON_NOTIFICATION_FN).await;
        iii
    }

    async fn observe(&self, filters: Value) {
        self.observe_in("github", filters).await;
    }

    async fn observe_in(&self, namespace: &str, filters: Value) {
        let source = Source::function(ON_NOTIFICATION_FN)
            .namespace(namespace)
            .filters(filters);
        let handle = self.chat.observe(source, TARGET);
        *self.observer.lock().unwrap() = Some(handle.clone());
        ready(&handle).await;
    }

    async fn dispose(&self) {
        let handle = self.observer.lock().unwrap().take().unwrap();
        handle.dispose().await.unwrap();
    }

    /// A second worker with a target and an observer of its own, which keeps
    /// its id when the worker comes back.
    async fn reviewer(&mut self, received: &Arc<Mutex<Vec<Value>>>) -> Arc<IIIClient> {
        let iii = self.engine.client("reviewer").await;
        let log = received.clone();
        iii.register_function(
            TARGET,
            RegisterFunction::new_async(move |event: Value| {
                let log = log.clone();
                async move {
                    log.lock().unwrap().push(event);
                    Ok::<_, Error>(Value::Null)
                }
            }),
        );
        self.engine.function("reviewer", TARGET).await;
        let source = Source::function(ON_NOTIFICATION_FN).namespace("github");
        let options = ObserverOptions::default().id("reviewer");
        ready(&iii.observe_with(source, TARGET, options)).await;
        iii
    }

    fn state(&self) -> Value {
        // The fixture may be writing it.
        for _ in 0..200 {
            let text = std::fs::read(&self.github).unwrap();
            if let Ok(state) = serde_json::from_slice(&text) {
                return state;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the state of the fake GitHub stays unreadable");
    }

    /// The looks so far.
    fn looks(&self) -> usize {
        let calls = self.state()["calls"].as_array().cloned();
        let calls = calls.unwrap_or_default();
        let lists = calls.iter().filter_map(|args| args[4].as_str());
        lists
            .filter(|path| path.starts_with("notifications?"))
            .count()
    }

    async fn looked_again(&self) {
        let before = self.looks();
        // The one that is running may have asked already.
        wait(|| self.looks() >= before + 2).await;
    }

    /// GitHub lists `threads` from now on, all changed just now.
    fn list(&self, threads: &[(u64, &str)]) {
        let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let rows: Vec<Value> = threads
            .iter()
            .map(|(number, reason)| {
                json!({ "id": format!("t{number}"), "reason": reason, "updated_at": now,
                    "repository": { "full_name": "acme/shop" },
                    "subject": { "title": "Private words", "type": "PullRequest",
                        "url": format!("https://api.github.com/repos/acme/shop/pulls/{number}") } })
            })
            .collect();
        self.write("threads", json!(rows));
    }

    /// Under the fixture's own lock, so that neither loses what the other wrote.
    fn write(&self, field: &str, value: Value) {
        use std::io::{Read, Seek, Write};
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.github)
            .unwrap();
        file.lock().unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        let mut state: Value = serde_json::from_str(&text).unwrap();
        state[field] = value;
        file.rewind().unwrap();
        file.set_len(0).unwrap();
        file.write_all(state.to_string().as_bytes()).unwrap();
    }

    fn numbers(&self) -> Vec<u64> {
        let received = self.received.lock().unwrap();
        let numbers = received.iter().map(|event| event["number"].as_u64());
        numbers.map(Option::unwrap).collect()
    }
}

async fn ready(handle: &ObserverHandle) {
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("the observer is answered")
        .expect("the observer is accepted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_concerns_the_account_reaches_an_observer_once() {
    let _alone = ALONE.lock().await;
    let (mut world, first) = World::start(Target::Takes).await;
    let registration = world
        .engine
        .frames()
        .into_iter()
        .find(|f| f["type"] == "registerfunction" && f["id"] == ON_NOTIFICATION_FN)
        .unwrap();
    assert_eq!(registration["private"], true);
    assert!(registration["args_format"].is_null(), "takes no args");
    assert_eq!(
        registration["request_format"]["title"],
        "AccountNotification"
    );

    // Nobody observes it: GitHub is not asked, and nothing is written.
    world.list(&[(1, "mention")]);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(world.looks(), 0);
    assert!(!world.dir.path().join("data").exists());

    // What is there when it starts is no news.
    world
        .observe(json!({ "input.reason": { "$eq": "review_requested" } }))
        .await;
    world.looked_again().await;
    world.list(&[(1, "mention"), (2, "review_requested"), (3, "author")]);
    wait(|| !world.numbers().is_empty()).await;
    world.looked_again().await;
    assert_eq!(world.numbers(), [2], "once, and only what its filter takes");
    let event = world.received.lock().unwrap()[0].clone();
    assert_eq!(event["repo"], "acme/shop");
    assert_eq!(event["type"], "pull_request");
    assert!(event["kind"].is_null(), "that is for each item");
    assert_eq!(event["items"].as_array().unwrap().len(), 1);
    assert_eq!(event["items"][0]["kind"], "changed");
    assert!(event["items"][0]["event_id"].is_string());
    assert!(!event.to_string().contains("Private words"));
    let said = health();
    assert_eq!(said.status, NotificationsStatus::Listening);
    assert!(said.last_look_at.is_some());

    // The worker restarts: nothing comes a second time, and what comes then
    // arrives once.
    first.shutdown_async().await;
    wait(|| world.engine.departures() == 1).await;
    let next = world.worker("github").await;
    wait(|| next.is_observed(ON_NOTIFICATION_FN)).await;
    world.looked_again().await;
    assert_eq!(world.numbers(), [2]);
    world.list(&[(2, "review_requested"), (4, "review_requested")]);
    wait(|| world.numbers().contains(&4)).await;
    world.looked_again().await;
    let mut numbers = world.numbers();
    numbers.retain(|number| *number == 4);
    assert_eq!(numbers, [4]);
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_that_delivers_once_misses_nothing() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::TakesOne).await;
    world.observe(json!({})).await;
    world.looked_again().await;
    // Two at once: the observer is gone after the first.
    world.list(&[(1, "mention"), (2, "assign")]);
    wait(|| !world.numbers().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(world.numbers().len(), 1);
    // While nobody observes GitHub is left alone.
    let looks = world.looks();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(world.looks(), looks);

    world.observe(json!({})).await;
    wait(|| world.numbers().len() == 2).await;
    world.observe(json!({})).await;
    world.looked_again().await;
    let mut numbers = world.numbers();
    numbers.sort_unstable();
    assert_eq!(numbers, [1, 2], "each of them once");
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_that_fails_gets_the_same_event_five_times() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::Fails).await;
    world.observe(json!({})).await;
    world.looked_again().await;
    world.list(&[(1, "mention")]);
    wait(|| world.numbers().len() == 5).await;
    world.looked_again().await;
    let received = world.received.lock().unwrap().clone();
    assert_eq!(received.len(), 5);
    assert!(
        received
            .iter()
            .all(|e| e["event_id"] == received[0]["event_id"])
    );
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_that_github_refuses_is_said_and_not_asked_with_again() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::Takes).await;
    let words = "Resource not accessible by personal access token";
    let refusal = json!({ "status": "403 Forbidden", "message": words });
    world.write("refuse", refusal);
    world.observe(json!({})).await;
    wait(|| health().status == NotificationsStatus::Refused).await;
    let problem = health().problem.unwrap();
    assert!(
        problem.contains("classic personal access token"),
        "{problem}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(world.looks(), 1);
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_whose_worker_reconnects_gets_what_another_has_had() {
    let _alone = ALONE.lock().await;
    // The engine takes its observer out at once, or only calls it not active.
    for suspended in [false, true] {
        let (mut world, _) = World::start(Target::Takes).await;
        world.observe(json!({})).await;
        let received: Arc<Mutex<Vec<Value>>> = Arc::default();
        let reviewer = world.reviewer(&received).await;
        world.looked_again().await;
        if suspended {
            world.engine.hold_departed();
        }
        reviewer.shutdown_async().await;
        wait(|| world.engine.departures() == 1).await;
        world.list(&[(1, "mention")]);
        wait(|| world.numbers() == [1]).await;
        world.looked_again().await;
        assert!(received.lock().unwrap().is_empty());

        world.reviewer(&received).await;
        wait(|| !received.lock().unwrap().is_empty()).await;
        world.looked_again().await;
        let events = received.lock().unwrap().clone();
        assert_eq!(events.len(), 1, "suspended: {suspended}");
        assert_eq!(events[0]["number"], 1);
        assert_eq!(world.numbers(), [1], "nobody gets it twice");
        world.engine.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_worker_on_the_same_file_says_so_and_takes_over() {
    let _alone = ALONE.lock().await;
    let (mut world, first) = World::start(Target::Takes).await;
    world.observe(json!({})).await;
    world.looked_again().await;
    let _second = world.worker("second").await;
    world.observe_in("second", json!({})).await;
    // Here both write the same health; of two processes each has its own.
    let mut problem = String::new();
    wait(|| {
        problem = health().problem.unwrap_or_default();
        problem.contains("Another github worker")
    })
    .await;
    assert!(problem.contains("on-notification-"), "{problem}");

    // One of them hears it, and once.
    world.list(&[(1, "mention")]);
    wait(|| !world.numbers().is_empty()).await;
    world.looked_again().await;
    assert_eq!(world.numbers(), [1]);

    first.shutdown_async().await;
    world.looked_again().await;
    world.list(&[(1, "mention"), (2, "assign")]);
    wait(|| world.numbers().contains(&2)).await;
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_file_is_said_until_it_is_deleted() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::Takes).await;
    let folder = world.dir.path().join("data");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("on-notification-github.json"), "half a fi").unwrap();
    world.observe(json!({})).await;
    let said = || health().problem.unwrap_or_default();
    wait(|| health().status == NotificationsStatus::Listening && said().contains("kept as")).await;
    let files = std::fs::read_dir(&folder).unwrap();
    let mut files = files.map(|file| file.unwrap().path());
    let kept = files
        .find(|file| file.to_str().unwrap().contains(".unreadable-"))
        .unwrap();
    assert!(said().contains(kept.to_str().unwrap()), "{}", said());
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "half a fi");

    // Between an agent's turns nothing observes, and it is said all the same.
    world.dispose().await;
    wait(|| health().status == NotificationsStatus::Unobserved).await;
    assert!(said().contains(kept.to_str().unwrap()), "{}", said());
    std::fs::remove_file(kept).unwrap();
    wait(|| health().problem.is_none()).await;
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_target_does_not_hold_up_the_next_look() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::TakesLong).await;
    world.observe(json!({})).await;
    world.looked_again().await;
    world.list(&[
        (1, "mention"),
        (2, "mention"),
        (3, "mention"),
        (4, "mention"),
    ]);
    wait(|| !world.numbers().is_empty()).await;
    let looks = world.looks();
    wait(|| world.numbers().len() == 4).await;
    assert!(world.looks() >= looks + 2, "it looks between two events");
    world.looked_again().await;
    let mut numbers = world.numbers();
    numbers.sort_unstable();
    assert_eq!(numbers, [1, 2, 3, 4], "each of them once");
    world.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_that_comes_back_reads_how_the_last_look_went() {
    let _alone = ALONE.lock().await;
    let (world, _) = World::start(Target::Takes).await;
    let limited = json!({ "status": "429 Too Many Requests", "message": "rate limit",
        "headers": { "Retry-After": "3000" } });
    world.write("refuse", limited);
    world.observe(json!({})).await;
    wait(|| health().status == NotificationsStatus::Retrying).await;
    world.dispose().await;
    wait(|| health().status == NotificationsStatus::Unobserved).await;
    assert_eq!(health().problem, None);

    // The next look is far away, and it is said all the same.
    world.observe(json!({})).await;
    wait(|| health().status == NotificationsStatus::Retrying).await;
    assert!(health().problem.unwrap().contains("rate limit"));
    assert_eq!(world.looks(), 1);
    world.engine.shutdown().await;
}
