#![cfg(all(unix, feature = "test-fixtures"))]
//! The recheck: the built-ins follow the agent PATH, and the agents that are
//! not ready are probed again. Every CLI is the fake agent, declared or
//! behind a shell wrapper in a temp folder; `recheck` is called directly
//! except in the timer's test.

mod support;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acp_client::agent_path::PathSources;
use acp_client::builtin::Builtin;
use acp_client::cache::ProbeStatus;
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::runtime::RunTimings;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, Started, boot, eventually, fast_run};
use tempfile::TempDir;

const TABLE: &[Builtin] = &[Builtin {
    key: "found",
    name: "Found CLI",
    command: "fake-cli",
    args: &[],
}];

const DESCRIBE: &str = "acp-found::harness::describe";

fn says_ok() -> Value {
    let ok =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    json!({"prompts": [{"updates": [ok]}]})
}

fn initialize_fails() -> Value {
    json!({"answers": {"initialize": {"error": {"code": -32603, "message": "broken"}}}})
}

fn initialize_hangs() -> Value {
    json!({"answers": {"initialize": {"hang": true}}})
}

fn idle(ms: u64) -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

/// The test table, a worker PATH of `dir` alone, and `run`.
fn options(dir: &Path, run: RunTimings) -> ManagerOptions {
    ManagerOptions {
        builtins: TABLE,
        paths: PathSources {
            worker: Some(dir.to_str().unwrap().to_string()),
            ..PathSources::default()
        },
        ..support::options(run, None)
    }
}

fn methods(agent: &Scripted) -> Vec<String> {
    let log = agent.log().into_iter();
    log.filter_map(|f| f["method"].as_str().map(str::to_string))
        .collect()
}

fn initializes(agent: &Scripted) -> usize {
    methods(agent).iter().filter(|m| *m == "initialize").count()
}

async fn status(manager: &Manager, key: &str) -> Option<ProbeStatus> {
    manager.cache(key).await.map(|c| c.status)
}

struct Lab {
    host: Arc<FakeHost>,
    manager: Arc<Manager>,
    /// The worker PATH's one folder.
    dir: TempDir,
    /// The conversation's working folder.
    folder: TempDir,
}

impl Lab {
    /// A manager on the test table with `{"agents": {}}` applied; the agent
    /// behind `fake-cli` is installed when `installed` holds it.
    async fn new(installed: Option<&Scripted>, run: RunTimings) -> Lab {
        let lab = Lab::unconfigured(installed, |dir| options(dir, run));
        let raw = RawConfig::from_value(&json!({"agents": {}}));
        lab.manager.apply_config(raw).await;
        lab
    }

    fn unconfigured(
        installed: Option<&Scripted>,
        options: impl FnOnce(&Path) -> ManagerOptions,
    ) -> Lab {
        let dir = tempfile::tempdir().unwrap();
        if let Some(agent) = installed {
            agent.wrapper(dir.path(), "fake-cli");
        }
        let host = FakeHost::new();
        Lab {
            manager: Manager::new(host.clone(), options(dir.path())),
            host,
            dir,
            folder: tempfile::tempdir().unwrap(),
        }
    }

    fn wrapper(&self) -> std::path::PathBuf {
        self.dir.path().join("fake-cli")
    }

    async fn probed(&self) {
        eventually("the built-in's probe ended", || async {
            self.manager.cache("found").await.is_some()
        })
        .await;
    }

    fn found_ids(&self) -> Vec<String> {
        let ids = self.host.registered_ids().into_iter();
        ids.filter(|id| id.starts_with("acp-found::")).collect()
    }

    async fn live_sessions(&self) -> usize {
        let list = self.manager.list().await;
        let row = list.agents.iter().find(|r| r.agent == "found");
        row.map_or(0, |r| r.live_sessions)
    }

    async fn turn(&self, session: &str, turn: &str) {
        run_turn(&self.host, "found", self.folder.path(), session, turn).await;
    }
}

/// Starts a turn of `key` and waits for its `completed` report.
async fn run_turn(host: &FakeHost, key: &str, cwd: &Path, session: &str, turn: &str) -> Value {
    let payload = json!({
        "session_id": session,
        "turn_id": turn,
        "harness": format!("acp-{key}"),
        "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
        "user_entry_id": format!("e_{turn}_user"),
        "cwd": cwd,
    });
    let function = format!("acp-{key}::harness::turn");
    host.invoke(&function, payload).await.unwrap();
    let find = || {
        let mut reports = host.reports(session).into_iter();
        reports.find(|r| r["turn_id"] == turn && r["kind"] == "completed")
    };
    eventually(&format!("turn {turn} reported completed"), || async {
        find().is_some()
    })
    .await;
    find().unwrap()
}

#[tokio::test]
async fn a_cli_installed_after_boot_appears_at_the_next_recheck() {
    let agent = Scripted::new(says_ok());
    let lab = Lab::new(None, fast_run()).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());

    agent.wrapper(lab.dir.path(), "fake-cli");
    assert!(lab.manager.recheck().await);
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));
    lab.probed().await;
    assert_eq!(initializes(&agent), 1);
}

#[tokio::test]
async fn a_cli_removed_goes_away_at_the_next_recheck() {
    let agent = Scripted::new(says_ok());
    let lab = Lab::new(Some(&agent), fast_run()).await;
    lab.probed().await;
    assert!(!lab.found_ids().is_empty());

    std::fs::remove_file(lab.wrapper()).unwrap();
    assert!(lab.manager.recheck().await);
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
}

#[tokio::test]
async fn a_removed_cli_stays_while_it_has_a_live_process() {
    let agent = Scripted::new(says_ok());
    // Long enough for the recheck below to run while the process is up.
    let lab = Lab::new(Some(&agent), idle(1000)).await;
    lab.probed().await;
    lab.turn("s1", "t1").await;
    std::fs::remove_file(lab.wrapper()).unwrap();

    assert!(lab.manager.recheck().await);
    assert_eq!(lab.live_sessions().await, 1, "the idle stop came too soon");
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));

    eventually("the idle stop", || async { lab.live_sessions().await == 0 }).await;
    assert!(lab.manager.recheck().await);
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
}

#[tokio::test]
async fn a_recheck_probes_again_an_agent_that_is_signed_out() {
    let signed_out = json!({"answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}}});
    let s = boot(signed_out, json!({}), fast_run()).await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::SignIn));

    s.agent.rewrite(json!({}));
    assert!(s.manager.recheck().await);
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
}

#[tokio::test]
async fn a_recheck_probes_again_a_declared_agent_that_failed() {
    let s = boot(initialize_fails(), json!({}), fast_run()).await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Failed));

    s.agent.rewrite(json!({}));
    assert!(s.manager.recheck().await);
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
}

#[tokio::test]
async fn a_failed_builtin_is_probed_again_only_when_its_file_changed() {
    let agent = Scripted::new(initialize_fails());
    let lab = Lab::new(Some(&agent), fast_run()).await;
    lab.probed().await;
    assert_eq!(
        status(&lab.manager, "found").await,
        Some(ProbeStatus::Failed)
    );

    agent.rewrite(json!({}));
    let before = initializes(&agent);
    assert!(lab.manager.recheck().await);
    assert_eq!(initializes(&agent), before);
    assert_eq!(
        status(&lab.manager, "found").await,
        Some(ProbeStatus::Failed)
    );

    // An update of the CLI: the same path, another length.
    let text = std::fs::read_to_string(lab.wrapper()).unwrap();
    std::fs::write(lab.wrapper(), format!("{text}# updated\n")).unwrap();
    assert!(lab.manager.recheck().await);
    assert_eq!(
        status(&lab.manager, "found").await,
        Some(ProbeStatus::Ready)
    );
}

#[tokio::test]
async fn a_recheck_probes_again_a_command_that_was_missing() {
    let dir = tempfile::tempdir().unwrap();
    let command = dir.path().join("fake-cli");
    let entry = json!({"command": command.to_str().unwrap()});
    let s = boot(json!({}), entry, fast_run()).await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Install));

    s.agent.wrapper(dir.path(), "fake-cli");
    assert!(s.manager.recheck().await);
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
}

#[tokio::test]
async fn a_recheck_leaves_a_ready_agent_alone() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
    let before = initializes(&s.agent);
    assert!(s.manager.recheck().await);
    assert_eq!(initializes(&s.agent), before);
}

#[tokio::test]
async fn a_recheck_does_not_probe_an_agent_with_a_live_process() {
    // `fast_run` stops an idle process after 30 s: it stays up here.
    let s: Started = boot(says_ok(), json!({}), fast_run()).await;
    run_turn(&s.host, "fake", s.folder.path(), "s1", "t1").await;
    s.manager
        .update_cache("fake", |c| c.status = ProbeStatus::SignIn)
        .await;
    let before = initializes(&s.agent);

    assert!(s.manager.recheck().await);
    assert_eq!(initializes(&s.agent), before);
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
}

/// Agent `a`'s `initialize` never answers; agent `b` says "ok". Both first
/// probes have ended, `a`'s at the 2 s probe bound, `failed`.
async fn one_hangs() -> (Arc<FakeHost>, Arc<Manager>, Scripted, Scripted) {
    let (a, b) = (Scripted::new(initialize_hangs()), Scripted::new(says_ok()));
    let host = FakeHost::new();
    let manager = Manager::new(host.clone(), support::options(fast_run(), None));
    let config = json!({"agents": {"a": a.entry(), "b": b.entry()}, "auto_allow": false});
    manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("both first probes ended", || async {
        status(&manager, "a").await == Some(ProbeStatus::Failed)
            && status(&manager, "b").await == Some(ProbeStatus::Ready)
    })
    .await;
    (host, manager, a, b)
}

/// Starts a recheck and waits until it is probing `a` again.
async fn rechecking(manager: &Arc<Manager>, a: &Scripted) -> tokio::task::JoinHandle<bool> {
    let before = initializes(a);
    let recheck = {
        let manager = manager.clone();
        tokio::spawn(async move { manager.recheck().await })
    };
    eventually("the recheck probes a again", || async {
        initializes(a) > before
    })
    .await;
    recheck
}

#[tokio::test]
async fn only_one_recheck_runs_at_a_time() {
    let (_host, manager, a, _b) = one_hangs().await;
    let first = rechecking(&manager, &a).await;

    let started = Instant::now();
    assert!(!manager.recheck().await);
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{:?}",
        started.elapsed()
    );
    assert!(first.await.unwrap());
}

#[tokio::test]
async fn a_turn_is_not_delayed_by_a_recheck() {
    let (host, manager, a, _b) = one_hangs().await;
    let recheck = rechecking(&manager, &a).await;

    let started = Instant::now();
    let cwd = tempfile::tempdir().unwrap();
    let completed = run_turn(&host, "b", cwd.path(), "s1", "t1").await;
    assert_eq!(completed["status"], "completed");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(
        !recheck.is_finished(),
        "the recheck ended before the turn did"
    );
    assert!(recheck.await.unwrap());
}

#[tokio::test]
async fn the_timer_runs_rechecks_until_shutdown() {
    let agent = Scripted::new(says_ok());
    let lab = Lab::unconfigured(None, |dir| ManagerOptions {
        recheck_every: Some(Duration::from_millis(200)),
        ..options(dir, fast_run())
    });
    let raw = RawConfig::from_value(&json!({"agents": {}}));
    lab.manager.apply_config(raw).await;
    lab.manager.start_rechecks();
    lab.manager.start_rechecks();

    let started = Instant::now();
    agent.wrapper(lab.dir.path(), "fake-cli");
    eventually("a recheck registered the built-in", || async {
        lab.host.registered_ids().contains(&DESCRIBE.to_string())
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    lab.probed().await;

    lab.manager.shutdown().await;
    // The CLI is still found: a recheck after shutdown would register it again.
    for _ in 0..12 {
        assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_recheck_before_any_configuration_does_nothing() {
    let agent = Scripted::new(says_ok());
    let lab = Lab::unconfigured(Some(&agent), |dir| options(dir, fast_run()));
    assert!(lab.manager.recheck().await);
    assert!(
        lab.host.registered_ids().is_empty(),
        "{:?}",
        lab.host.registered_ids()
    );
    assert!(agent.log().is_empty());
}
