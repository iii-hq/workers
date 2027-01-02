#![cfg(all(unix, feature = "test-fixtures"))]
//! The recheck: the built-ins follow the agent PATH, and the agents that are
//! not ready are probed again. Every CLI is the fake agent, declared or
//! behind a shell wrapper in a temp folder; `recheck` is called directly
//! except in the timer's test.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use acp_client::agent_path::PathSources;
use acp_client::builtin::{Builtin, Fallback};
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
    fallback: None,
    iii_cli_env: &[],
    protocol: 1,
    moves_sessions: false,
    continues_commands: false,
    account_family: None,
    asks_in: &[],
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
}

/// The payload of a turn of `key` that says "hi" in `cwd`.
fn turn_payload(key: &str, cwd: &Path, session: &str, turn: &str) -> Value {
    json!({
        "session_id": session,
        "turn_id": turn,
        "harness": format!("acp-{key}"),
        "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
        "user_entry_id": format!("e_{turn}_user"),
        "cwd": cwd,
    })
}

/// Starts a turn of `key` and waits for its `completed` report.
async fn run_turn(host: &FakeHost, key: &str, cwd: &Path, session: &str, turn: &str) -> Value {
    let payload = turn_payload(key, cwd, session, turn);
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
    let agent = Scripted::new(json!({"prompts": [{"then": "stall"}]}));
    let lab = Lab::new(Some(&agent), idle(200)).await;
    lab.probed().await;
    // A turn that never ends on its own keeps the process up, whatever the
    // machine's speed.
    let payload = turn_payload("found", lab.folder.path(), "s1", "t1");
    let started = lab.host.invoke("acp-found::harness::turn", payload);
    started.await.unwrap();
    eventually("the turn prompts", || async {
        methods(&agent).iter().any(|m| m == "session/prompt")
    })
    .await;
    std::fs::remove_file(lab.wrapper()).unwrap();

    assert!(lab.manager.recheck().await);
    assert_eq!(lab.live_sessions().await, 1);
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));

    let cancel = json!({"session_id": "s1", "turn_id": "t1"});
    let cancelled = lab.host.invoke("acp-found::harness::cancel", cancel);
    cancelled.await.unwrap();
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

/// The test row, with a fallback that runs `npx` when `fake-needs` is found.
const WITH_FALLBACK: &[Builtin] = &[Builtin {
    fallback: Some(Fallback {
        needs: "fake-needs",
        package: "@fake/agent-acp@1.0.0",
        earlier: &[],
        env: "FAKE_AGENT_EXECUTABLE",
        missing: "Install fake-cli.",
        runs_needs: false,
    }),
    ..TABLE[0]
}];

/// A manager on the fallback table, `npx` the fake agent and `fake-needs`
/// a file never run, both in the worker PATH's folder, with `{"agents": {}}` applied.
async fn through_npx(agent: &Scripted, run: RunTimings) -> Lab {
    let lab = Lab::unconfigured(None, |dir| ManagerOptions {
        builtins: WITH_FALLBACK,
        ..options(dir, run)
    });
    agent.wrapper(lab.dir.path(), "npx");
    agent.wrapper(lab.dir.path(), "fake-needs");
    let raw = RawConfig::from_value(&json!({"agents": {}}));
    lab.manager.apply_config(raw).await;
    lab
}

const MOVES: &[Builtin] = &[Builtin {
    moves_sessions: true,
    continues_commands: false,
    ..TABLE[0]
}];

/// The `session/load` frames and the count of `session/new` frames a
/// built-in on `table` got for the turn after its chat moved to another folder.
async fn moved_turn(table: &'static [Builtin]) -> (Vec<Value>, usize, Lab) {
    let can_load =
        json!({"result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}});
    let mut script = says_ok();
    script["answers"] = json!({"initialize": can_load});
    let agent = Scripted::new(script);
    let lab = Lab::unconfigured(Some(&agent), |dir| ManagerOptions {
        builtins: table,
        ..options(dir, fast_run())
    });
    let raw = RawConfig::from_value(&json!({"agents": {}}));
    lab.manager.apply_config(raw).await;
    lab.probed().await;
    run_turn(&lab.host, "found", lab.folder.path(), "s1", "t1").await;
    let opened = |agent: &Scripted| {
        methods(agent)
            .iter()
            .filter(|m| *m == "session/new")
            .count()
    };
    let before = opened(&agent);

    let other = tempfile::tempdir().unwrap();
    run_turn(&lab.host, "found", other.path(), "s1", "t2").await;
    let log = agent.log().into_iter();
    let loads: Vec<Value> = log.filter(|f| f["method"] == "session/load").collect();
    let there = json!(named(table, other.path()));
    assert!(loads.iter().all(|f| f["params"]["cwd"] == there));
    (loads, opened(&agent) - before, lab)
}

/// `folder` as an agent of `table` is told it.
fn named(table: &[Builtin], folder: &Path) -> PathBuf {
    match cfg!(target_os = "macos") && table[0].moves_sessions {
        true => folder.canonicalize().unwrap(),
        false => folder.to_path_buf(),
    }
}

/// Prevents: a Codex on macOS whose every command fails, because its sandbox
/// takes no folder a link leads to, or that stays in the folder a link led to
/// before.
#[cfg(unix)]
#[tokio::test]
async fn a_linked_folder_is_named_to_codex_by_its_own_path_on_macos_alone() {
    use std::os::unix::fs::symlink;
    let hello = json!({"result": {"protocolVersion": 1, "agentCapabilities": {
        "loadSession": true, "sessionCapabilities": {"additionalDirectories": {}}}}});
    for table in [MOVES, TABLE] {
        let place = tempfile::tempdir().unwrap();
        let at = |name: &str| place.path().join(name);
        for folder in ["cache", "one", "two"] {
            std::fs::create_dir(at(folder)).unwrap();
        }
        symlink(at("cache"), at("linked-cache")).unwrap();
        symlink(at("one"), at("link")).unwrap();
        let mut script = says_ok();
        script["answers"] = json!({ "initialize": hello });
        let agent = Scripted::new(script);
        let lab = Lab::unconfigured(Some(&agent), |dir| ManagerOptions {
            builtins: table,
            uploads_cache: Some(at("linked-cache")),
            ..options(dir, fast_run())
        });
        let raw = RawConfig::from_value(&json!({"agents": {}}));
        lab.manager.apply_config(raw).await;
        lab.probed().await;
        let opened = |method: &str| {
            let log = agent.log().into_iter().filter(|f| f["method"] == method);
            log.map(|frame| frame["params"].clone()).collect::<Vec<_>>()
        };
        let probes = opened("session/new").len();
        for turn in ["t1", "t2"] {
            run_turn(&lab.host, "found", &at("link"), "s1", turn).await;
        }
        // The second turn goes on in the session of the first.
        let new = opened("session/new").split_off(probes);
        assert_eq!((new.len(), opened("session/load").len()), (1, 0));
        assert_eq!(new[0]["cwd"], json!(named(table, &at("link"))));
        let uploads = named(table, &at("linked-cache/iii/acp/uploads"));
        assert_eq!(new[0]["additionalDirectories"], json!([uploads]));

        std::fs::remove_file(at("link")).unwrap();
        symlink(at("two"), at("link")).unwrap();
        let now = named(table, &at("link"));
        run_turn(&lab.host, "found", &at("link"), "s1", "t3").await;
        let again = opened("session/load");
        match now == at("link") {
            true => assert!(again.is_empty(), "{again:?}"),
            false => assert_eq!(again[0]["cwd"], json!(now)),
        }
    }
}

fn has_no_resume_notice(lab: &Lab) -> bool {
    let entries = lab.host.transcript("s1");
    entries.iter().any(|e| e["id"] == "e_t2_no_resume")
}

#[tokio::test]
async fn a_built_in_that_moves_its_sessions_keeps_the_session_in_the_chats_new_folder() {
    let (loads, opened, lab) = moved_turn(MOVES).await;
    assert_eq!((loads.len(), opened), (1, 0));
    assert!(!has_no_resume_notice(&lab));
}

#[tokio::test]
async fn a_built_in_that_does_not_move_its_sessions_starts_a_new_one() {
    let (loads, opened, lab) = moved_turn(TABLE).await;
    assert_eq!((loads.len(), opened), (0, 1));
    assert!(has_no_resume_notice(&lab));
}

fn append(file: &Path, line: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    std::fs::write(file, format!("{text}{line}\n")).unwrap();
}

#[tokio::test]
async fn a_failed_builtin_through_npx_is_probed_again_only_when_needs_changed() {
    let agent = Scripted::new(initialize_fails());
    let lab = through_npx(&agent, fast_run()).await;
    lab.probed().await;
    let entry = lab.manager.entry("found").await.unwrap();
    assert_eq!(Path::new(&entry.command), lab.dir.path().join("npx"));
    let failed = Some(ProbeStatus::Failed);
    assert_eq!(status(&lab.manager, "found").await, failed);

    agent.rewrite(json!({}));
    let before = initializes(&agent);
    assert!(lab.manager.recheck().await);
    // An update of `npx` is not the agent's.
    append(&lab.dir.path().join("npx"), "# updated");
    assert!(lab.manager.recheck().await);
    assert_eq!(initializes(&agent), before);
    assert_eq!(status(&lab.manager, "found").await, failed);

    append(&lab.dir.path().join("fake-needs"), "# updated");
    assert!(lab.manager.recheck().await);
    assert_eq!(
        status(&lab.manager, "found").await,
        Some(ProbeStatus::Ready)
    );
}

#[tokio::test]
async fn a_builtin_through_npx_follows_the_agent_path() {
    let agent = Scripted::new(says_ok());
    let lab = through_npx(&agent, fast_run()).await;
    lab.probed().await;

    // The row's own command installed later: the entry runs it instead.
    agent.wrapper(lab.dir.path(), "fake-cli");
    assert!(lab.manager.recheck().await);
    let entry = lab.manager.entry("found").await.unwrap();
    assert_eq!(Path::new(&entry.command), lab.wrapper());
    assert!(entry.args.is_empty());

    std::fs::remove_file(lab.wrapper()).unwrap();
    assert!(lab.manager.recheck().await);
    let entry = lab.manager.entry("found").await.unwrap();
    assert_eq!(entry.args, npx_args(&lab));

    std::fs::remove_file(lab.dir.path().join("fake-needs")).unwrap();
    assert!(lab.manager.recheck().await);
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
}

/// The arguments the fallback form runs `npx` with in `lab`.
fn npx_args(lab: &Lab) -> Vec<String> {
    let prefix = lab.dir.path().parent().unwrap().to_str().unwrap();
    let prefix = format!("--prefix={prefix}");
    vec![prefix, "-y".into(), "@fake/agent-acp@1.0.0".into()]
}

#[tokio::test]
async fn a_live_builtin_stays_on_its_command_while_only_npx_is_found() {
    let agent = Scripted::new(json!({"prompts": [{"then": "stall"}]}));
    let lab = through_npx(&agent, idle(200)).await;
    agent.wrapper(lab.dir.path(), "fake-cli");
    assert!(lab.manager.recheck().await);
    let adapter = lab.manager.entry("found").await.unwrap();
    assert_eq!(Path::new(&adapter.command), lab.wrapper());
    let payload = turn_payload("found", lab.folder.path(), "s1", "t1");
    lab.host
        .invoke("acp-found::harness::turn", payload)
        .await
        .unwrap();
    eventually("the turn prompts", || async {
        methods(&agent).iter().any(|m| m == "session/prompt")
    })
    .await;

    // The command gone for a moment, as mid reinstall: the live entry stays.
    std::fs::remove_file(lab.wrapper()).unwrap();
    assert!(lab.manager.recheck().await);
    assert_eq!(lab.manager.entry("found").await.unwrap(), adapter);

    let cancel = json!({"session_id": "s1", "turn_id": "t1"});
    let cancelled = lab.host.invoke("acp-found::harness::cancel", cancel);
    cancelled.await.unwrap();
    eventually("the idle stop", || async { lab.live_sessions().await == 0 }).await;
    // With no live process, the entry moves to `npx`.
    assert!(lab.manager.recheck().await);
    let npx = lab.manager.entry("found").await.unwrap();
    assert_eq!(Path::new(&npx.command), lab.dir.path().join("npx"));
    assert_eq!(npx.args, npx_args(&lab));

    // The person changed no setting: the transcript says the command changed.
    agent.rewrite(says_ok());
    run_turn(&lab.host, "found", lab.folder.path(), "s1", "t2").await;
    let entries = lab.host.transcript("s1");
    let notice = entries.iter().find(|e| e["id"] == "e_t2_no_resume");
    let message = notice.expect("the no_resume notice")["custom"]["data"]["message"].clone();
    assert_eq!(
        message,
        "Found CLI now starts with another command, so this conversation starts a new agent session that does not remember the earlier messages."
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
        .update_cache("fake", s.manager.sign_in_count("fake"), |c| {
            c.status = ProbeStatus::SignIn
        })
        .await;
    let before = initializes(&s.agent);

    assert!(s.manager.recheck().await);
    assert_eq!(initializes(&s.agent), before);
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
}

/// Agent `a`'s first probe failed and its `initialize` now never answers,
/// so a probe of it ends at the `initialize` bound; agent `b` says "ok".
async fn one_hangs(initialize: Duration) -> (Arc<FakeHost>, Arc<Manager>, Scripted, Scripted) {
    let (a, b) = (Scripted::new(initialize_fails()), Scripted::new(says_ok()));
    let host = FakeHost::new();
    let mut options = support::options(fast_run(), None);
    options.probe.initialize = initialize;
    let manager = Manager::new(host.clone(), options);
    let config = json!({"agents": {"a": a.entry(), "b": b.entry()}, "auto_allow": false});
    manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("both first probes ended", || async {
        status(&manager, "a").await == Some(ProbeStatus::Failed)
            && status(&manager, "b").await == Some(ProbeStatus::Ready)
    })
    .await;
    a.rewrite(initialize_hangs());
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
    let (_host, manager, a, _b) = one_hangs(Duration::from_secs(2)).await;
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
    // Far longer than a turn takes: the turn below ends while `a` is probed.
    let (host, manager, a, _b) = one_hangs(Duration::from_secs(30)).await;
    let recheck = rechecking(&manager, &a).await;

    let cwd = tempfile::tempdir().unwrap();
    let completed = run_turn(&host, "b", cwd.path(), "s1", "t1").await;
    assert_eq!(completed["status"], "completed");
    assert!(
        !recheck.is_finished(),
        "the recheck ended before the turn did"
    );
    // Its probe of `a` would last 30 s; the runtime's end kills it.
    recheck.abort();
}

#[tokio::test]
async fn a_turn_during_a_recheck_probe_keeps_what_it_found() {
    let s = boot(initialize_fails(), json!({}), fast_run()).await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Failed));
    s.agent.rewrite(initialize_hangs());
    let recheck = rechecking(&s.manager, &s.agent).await;

    // The recheck's process hangs; the turn's process answers.
    s.agent.rewrite(json!({}));
    run_turn(&s.host, "fake", s.folder.path(), "s1", "t1").await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
    assert!(recheck.await.unwrap());
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));
}

/// What a live chat writes when the agent sends `config_option_update`.
fn option_update() -> Value {
    json!({"sessionUpdate": "config_option_update", "configOptions": [{"id": "mode", "currentValue": "plan"}]})
}

#[tokio::test]
async fn a_recheck_probe_keeps_its_result_beside_a_live_chats_option_update() {
    let s = boot(initialize_fails(), json!({}), fast_run()).await;
    let first = s.manager.cache("fake").await.unwrap();
    assert_eq!(first.status, ProbeStatus::Failed);
    s.agent.rewrite(initialize_hangs());
    let recheck = rechecking(&s.manager, &s.agent).await;

    let update = option_update();
    s.manager
        .update_cache("fake", s.manager.sign_in_count("fake"), |c| {
            c.absorb_update(&update)
        })
        .await;
    assert!(recheck.await.unwrap());
    let cache = s.manager.cache("fake").await.unwrap();
    assert!(
        cache.probed_at_ms > first.probed_at_ms,
        "the recheck's probe was dropped"
    );
}

#[tokio::test]
async fn an_asked_probe_keeps_its_result_beside_a_turn() {
    let s = boot(initialize_fails(), json!({}), fast_run()).await;
    let first = s.manager.cache("fake").await.unwrap();
    s.agent.rewrite(initialize_hangs());
    let before = initializes(&s.agent);
    let asked = {
        let manager = s.manager.clone();
        tokio::spawn(async move { manager.probe("fake").await })
    };
    eventually("the asked probe started", || async {
        initializes(&s.agent) > before
    })
    .await;

    // A live chat's update, then a turn that opens a session: both while
    // the asked probe's process hangs.
    let update = option_update();
    s.manager
        .update_cache("fake", s.manager.sign_in_count("fake"), |c| {
            c.absorb_update(&update)
        })
        .await;
    s.agent.rewrite(json!({}));
    run_turn(&s.host, "fake", s.folder.path(), "s1", "t1").await;
    assert_eq!(status(&s.manager, "fake").await, Some(ProbeStatus::Ready));

    let row = asked.await.unwrap().unwrap();
    let cache = s.manager.cache("fake").await.unwrap();
    assert!(
        cache.probed_at_ms > first.probed_at_ms,
        "the asked probe was dropped"
    );
    assert_eq!(cache.status, ProbeStatus::Failed);
    // The answer shows what the probe found, not the turn's `ready`.
    assert_ne!(row.state, "ready");
}

#[tokio::test]
async fn an_apply_whose_detection_outlasts_shutdown_registers_nothing() {
    let agent = Scripted::new(says_ok());
    let (held, started) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    let hook = {
        let (held, started) = (held.clone(), started.clone());
        move || {
            started.store(true, Ordering::SeqCst);
            while held.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let lab = Lab::unconfigured(Some(&agent), |dir| ManagerOptions {
        detect_timeout: Some(Duration::from_secs(30)),
        detect_hook: Some(Arc::new(hook)),
        ..options(dir, fast_run())
    });
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release(held.clone());
    let apply = {
        let manager = lab.manager.clone();
        let raw = RawConfig::from_value(&json!({"agents": {}}));
        tokio::spawn(async move { manager.apply_config(raw).await })
    };
    eventually("the detection started", || async {
        started.load(Ordering::SeqCst)
    })
    .await;

    // Shutdown does not wait for the held detection.
    tokio::time::timeout(Duration::from_secs(5), lab.manager.shutdown())
        .await
        .expect("shutdown waited for the detection");
    held.store(false, Ordering::SeqCst);
    apply.await.unwrap();
    assert!(
        lab.host.registered_ids().is_empty(),
        "{:?}",
        lab.host.registered_ids()
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(agent.log().is_empty(), "a CLI was started after shutdown");
}

#[tokio::test]
async fn a_recheck_probes_a_builtin_found_again_once() {
    let signed_out = json!({"answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}}});
    let agent = Scripted::new(signed_out);
    let lab = Lab::new(Some(&agent), fast_run()).await;
    lab.probed().await;
    assert_eq!(
        status(&lab.manager, "found").await,
        Some(ProbeStatus::SignIn)
    );
    std::fs::remove_file(lab.wrapper()).unwrap();
    assert!(lab.manager.recheck().await);
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());

    // Installed again at the same path: its stored `sign_in` probe is loaded.
    agent.wrapper(lab.dir.path(), "fake-cli");
    let before = initializes(&agent);
    assert!(lab.manager.recheck().await);
    eventually("the found CLI was probed", || async {
        initializes(&agent) > before
    })
    .await;
    // A second probe would start at once after the first, which is short.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(initializes(&agent), before + 1);
}

#[tokio::test]
async fn a_detection_that_does_not_return_keeps_every_builtin() {
    let agent = Scripted::new(says_ok());
    let held = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let hook = {
        let (held, calls) = (held.clone(), calls.clone());
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            // What a stat on a dead network mount does.
            while held.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let lab = Lab::unconfigured(Some(&agent), |dir| ManagerOptions {
        detect_timeout: Some(Duration::from_millis(200)),
        detect_hook: Some(Arc::new(hook)),
        ..options(dir, fast_run())
    });
    let raw = RawConfig::from_value(&json!({"agents": {}}));
    lab.manager.apply_config(raw).await;
    lab.probed().await;

    held.store(true, Ordering::SeqCst);
    // Lets the detection go even when an assert fails: the runtime waits
    // for its blocking threads when the test ends.
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release(held.clone());
    let before = calls.load(Ordering::SeqCst);
    assert!(lab.manager.recheck().await);
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));
    eventually("the held detection started", || async {
        calls.load(Ordering::SeqCst) == before + 1
    })
    .await;
    // The held one has not returned: no second one starts.
    assert!(lab.manager.recheck().await);
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));
    assert_eq!(calls.load(Ordering::SeqCst), before + 1);

    held.store(false, Ordering::SeqCst);
    std::fs::remove_file(lab.wrapper()).unwrap();
    eventually("a detection that returns removes the CLI", || async {
        lab.manager.recheck().await;
        lab.found_ids().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_shell_read_that_ends_after_shutdown_registers_nothing() {
    use acp_client::agent_path::{END_MARKER, START_MARKER};
    let agent = Scripted::new(says_ok());
    let (shell_dir, cli_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    agent.wrapper(cli_dir.path(), "fake-cli");
    let gate = shell_dir.path().join("gate");
    let body = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done\necho {START_MARKER}\necho '{}'\necho {END_MARKER}",
        gate.display(),
        cli_dir.path().display()
    );
    let shell = support::fake_shell(shell_dir.path(), &body);
    let lab = Lab::unconfigured(None, |dir| {
        let mut options = options(dir, fast_run());
        options.paths.shell = Some(shell);
        options.paths.shell_timeout = Duration::from_secs(30);
        options
    });
    let raw = RawConfig::from_value(&json!({"agents": {}}));
    lab.manager.apply_config(raw).await;
    assert!(lab.found_ids().is_empty());

    lab.manager.shutdown().await;
    std::fs::write(&gate, "").unwrap();
    let cli = cli_dir.path().to_str().unwrap().to_string();
    eventually("the shell read returned", || async {
        lab.manager
            .agent_path()
            .is_some_and(|p| p.split(':').any(|e| e == cli))
    })
    .await;
    lab.manager.start_rechecks();
    assert!(lab.manager.recheck().await);
    // A re-apply the read started would register the CLI it found.
    for _ in 0..12 {
        assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(agent.log().is_empty(), "a CLI was started after shutdown");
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
    // A timer started after shutdown would run rechecks too.
    lab.manager.start_rechecks();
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
