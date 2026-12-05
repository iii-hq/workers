#![cfg(all(unix, feature = "test-fixtures"))]
//! Built-in agents: a known agent CLI found on the agent PATH is an agent
//! the person did not write. Every CLI here is the fake agent behind a shell
//! wrapper named like a row of a test table, in a temp folder; no test uses
//! the worker's real table or the machine's PATH.

mod support;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acp_client::agent_path::{END_MARKER, PathSources, START_MARKER};
use acp_client::builtin::{BUILTINS, Builtin, CLAUDE_ACP};
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::process::BASE_ENV;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, eventually, fake_shell, fast_run};
use tempfile::TempDir;

const TABLE: &[Builtin] = &[Builtin {
    key: "found",
    name: "Found CLI",
    command: "fake-cli",
    args: &[],
    fallback: None,
}];

const DESCRIBE: &str = "acp-found::harness::describe";

fn says_ok() -> Value {
    let ok =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    json!({"prompts": [{"updates": [ok]}]})
}

fn stalls() -> Value {
    json!({"prompts": [{"then": "stall"}]})
}

fn path_of(dirs: &[&Path]) -> String {
    let dirs: Vec<&str> = dirs.iter().map(|d| d.to_str().unwrap()).collect();
    dirs.join(":")
}

/// The test table and a worker PATH of `worker`; nothing else.
fn options(worker: String) -> ManagerOptions {
    with_paths(PathSources {
        worker: Some(worker),
        ..PathSources::default()
    })
}

fn with_paths(paths: PathSources) -> ManagerOptions {
    ManagerOptions {
        builtins: TABLE,
        paths,
        ..support::options(fast_run(), None)
    }
}

struct Lab {
    host: Arc<FakeHost>,
    manager: Arc<Manager>,
    /// The conversation's working folder.
    folder: TempDir,
}

impl Lab {
    async fn new(options: ManagerOptions, config: Value) -> Lab {
        let host = FakeHost::new();
        let lab = Lab {
            manager: Manager::new(host.clone(), options),
            host,
            folder: tempfile::tempdir().unwrap(),
        };
        lab.apply(config).await;
        lab
    }

    async fn apply(&self, config: Value) {
        let raw = RawConfig::from_value(&config);
        self.manager.apply_config(raw).await;
    }

    /// Waits for the first probe of `found` to end.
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

    async fn row(&self, key: &str) -> Value {
        let list = serde_json::to_value(self.manager.list().await).unwrap();
        let rows = list["agents"].as_array().unwrap();
        rows.iter().find(|r| r["agent"] == key).unwrap().clone()
    }

    async fn turn(&self, session: &str, turn: &str) {
        let payload = json!({
            "session_id": session,
            "turn_id": turn,
            "harness": "acp-found",
            "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
            "user_entry_id": format!("e_{turn}_user"),
            "cwd": self.folder.path(),
        });
        let answer = self.host.invoke("acp-found::harness::turn", payload).await;
        answer.unwrap();
    }

    /// The `completed` report of `turn`, once sent.
    async fn completed(&self, session: &str, turn: &str) -> Value {
        let find = || {
            let mut reports = self.host.reports(session).into_iter();
            reports.find(|r| r["turn_id"] == turn && r["kind"] == "completed")
        };
        eventually(&format!("turn {turn} reported completed"), || async {
            find().is_some()
        })
        .await;
        find().unwrap()
    }
}

/// The agent behind `fake-cli` in a new folder.
fn installed(script: Value) -> (Scripted, TempDir) {
    let agent = Scripted::new(script);
    let folder = tempfile::tempdir().unwrap();
    agent.wrapper(folder.path(), "fake-cli");
    (agent, folder)
}

fn methods(agent: &Scripted) -> Vec<String> {
    let log = agent.log().into_iter();
    log.filter_map(|f| f["method"].as_str().map(str::to_string))
        .collect()
}

async fn prompted(agent: &Scripted) {
    eventually("the turn prompts", || async {
        methods(agent).iter().any(|m| m == "session/prompt")
    })
    .await;
}

#[tokio::test]
async fn a_builtin_found_on_the_path_is_a_harness() {
    let (agent, dir) = installed(says_ok());
    let lab = Lab::new(options(path_of(&[dir.path()])), json!({"agents": {}})).await;
    lab.probed().await;

    let described = lab.host.invoke(DESCRIBE, json!({})).await.unwrap();
    assert_eq!(described["name"], "Found CLI");
    assert!(methods(&agent).contains(&"initialize".to_string()));
    let row = lab.row("found").await;
    assert_eq!(row["builtin"], true);
    assert_eq!(row["harness"], "acp-found");
    let entry = lab.manager.entry("found").await.unwrap();
    assert_eq!(Path::new(&entry.command), dir.path().join("fake-cli"));
}

#[tokio::test]
async fn a_builtin_runs_the_found_file() {
    let (agent, dir) = installed(says_ok());
    let lab = Lab::new(
        options(format!("rel:{}", dir.path().display())),
        json!({"agents": {}}),
    )
    .await;
    lab.probed().await;
    // A repository's own `fake-cli`, where the relative PATH entry points.
    let marker = lab.folder.path().join("marker");
    let rel = lab.folder.path().join("rel");
    std::fs::create_dir(&rel).unwrap();
    let body = format!("touch '{}'", marker.display());
    let own = fake_shell(&rel, &body);
    std::fs::rename(own, rel.join("fake-cli")).unwrap();

    lab.turn("s1", "t1").await;
    assert_eq!(lab.completed("s1", "t1").await["status"], "completed");
    assert!(!marker.exists(), "the conversation folder's fake-cli ran");
    // The command is the found path (pinned in the test above), and the
    // process's PATH holds no relative entry that could resolve another one.
    let path = agent.envs().last().unwrap()["PATH"].clone();
    assert_eq!(path, json!(dir.path().to_str().unwrap()));
    assert_eq!(
        methods(&agent)
            .iter()
            .filter(|m| *m == "session/prompt")
            .count(),
        1
    );
}

#[tokio::test]
async fn a_builtin_not_on_the_path_registers_nothing() {
    let agent = Scripted::new(says_ok());
    let empty = tempfile::tempdir().unwrap();
    let lab = Lab::new(options(path_of(&[empty.path()])), json!({"agents": {}})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
    assert!(agent.log().is_empty());
}

#[tokio::test]
async fn auto_detect_false_registers_no_builtin_and_starts_nothing() {
    let (agent, dir) = installed(says_ok());
    let off = json!({"agents": {}, "auto_detect": false});
    let lab = Lab::new(options(path_of(&[dir.path()])), off).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
    assert!(agent.log().is_empty());
}

#[tokio::test]
async fn the_key_rule() {
    let (agent, dir) = installed(says_ok());
    let disabled = json!({"agents": {"found": {"disabled": true}}});
    let lab = Lab::new(options(path_of(&[dir.path()])), disabled).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
    assert!(lab.manager.list().await.issues.is_empty());

    let mut mine = agent.entry();
    mine["name"] = json!("Mine");
    lab.apply(json!({"agents": {"found": mine}})).await;
    lab.probed().await;
    let described = lab.host.invoke(DESCRIBE, json!({})).await.unwrap();
    assert_eq!(described["name"], "Mine");
    assert_eq!(lab.row("found").await["builtin"], false);
}

#[tokio::test]
async fn the_command_rule() {
    let (_agent, dir) = installed(says_ok());
    let other = tempfile::tempdir().unwrap();
    let wrapper = dir.path().join("fake-cli");
    std::os::unix::fs::symlink(&wrapper, other.path().join("alias")).unwrap();
    let worker = path_of(&[dir.path(), other.path()]);
    let lab = Lab::new(
        options(worker),
        json!({"agents": {"mine": {"command": "fake-cli"}}}),
    )
    .await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());

    let by_path = json!({"command": wrapper.to_str().unwrap(), "disabled": true});
    lab.apply(json!({"agents": {"mine": by_path}})).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());

    let by_alias = json!({"command": "alias", "disabled": true});
    lab.apply(json!({"agents": {"mine": by_alias}})).await;
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
}

#[tokio::test]
async fn a_builtin_gets_its_folder_first_and_no_env_of_its_own() {
    let (agent, dir) = installed(says_ok());
    let worker = tempfile::tempdir().unwrap();
    let lab = Lab::new(
        options(path_of(&[worker.path(), dir.path()])),
        json!({"agents": {}}),
    )
    .await;
    lab.probed().await;

    let env = agent.envs()[0].clone();
    let env = env.as_object().unwrap();
    assert_eq!(env["PATH"], path_of(&[dir.path(), worker.path()]));
    let wrapper = ["FAKE_ACP_SCRIPT", "FAKE_ACP_LOG", "FAKE_ACP_ENV"];
    // `/bin/sh` sets these itself; it is bash on some machines.
    let shell = ["PWD", "SHLVL", "_", "OLDPWD"];
    for name in env.keys() {
        let name = name.as_str();
        let allowed = BASE_ENV.contains(&name)
            || name == "III_URL"
            || wrapper.contains(&name)
            || shell.contains(&name);
        assert!(allowed, "the built-in got {name}");
    }
}

/// A built-in in the middle of a turn that never ends on its own.
async fn running() -> (Lab, Scripted, TempDir) {
    let (agent, dir) = installed(stalls());
    let lab = Lab::new(options(path_of(&[dir.path()])), json!({"agents": {}})).await;
    lab.probed().await;
    lab.turn("s1", "t1").await;
    prompted(&agent).await;
    (lab, agent, dir)
}

async fn fails_with(lab: &Lab, reason: &str) {
    let completed = lab.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["reason"], reason);
    assert!(lab.found_ids().is_empty(), "{:?}", lab.found_ids());
}

#[tokio::test]
async fn turning_auto_detect_off_fails_a_running_turn_with_the_reason() {
    let (lab, _agent, _dir) = running().await;
    lab.apply(json!({"agents": {}, "auto_detect": false})).await;
    let reason = "Found CLI was turned off in the acp-client settings (`auto_detect`).";
    fails_with(&lab, reason).await;
}

#[tokio::test]
async fn declaring_its_command_under_another_key_fails_a_running_turn_with_the_reason() {
    let (lab, _agent, _dir) = running().await;
    let mine = json!({"command": "fake-cli", "disabled": true});
    lab.apply(json!({"agents": {"mine": mine}})).await;
    let reason = "Found CLI was removed: the acp-client settings run its command under another agent id, or it is no longer installed.";
    fails_with(&lab, reason).await;
}

#[tokio::test]
async fn disabling_its_key_fails_a_running_turn_with_the_disabled_text() {
    let (lab, _agent, _dir) = running().await;
    lab.apply(json!({"agents": {"found": {"disabled": true}}}))
        .await;
    fails_with(&lab, "Found CLI was disabled in the acp-client settings.").await;
}

#[tokio::test]
async fn a_reload_while_the_cli_is_missing_keeps_an_agent_with_a_live_process() {
    let (_agent, dir) = installed(says_ok());
    let lab = Lab::new(options(path_of(&[dir.path()])), json!({"agents": {}})).await;
    lab.probed().await;
    // `fast_run` stops an idle process after 30 s: it stays up here.
    lab.turn("s1", "t1").await;
    assert_eq!(lab.completed("s1", "t1").await["status"], "completed");
    std::fs::remove_file(dir.path().join("fake-cli")).unwrap();

    lab.apply(json!({"agents": {}, "iii_cli": false})).await;
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));
    assert_eq!(lab.row("found").await["live_sessions"], 1);
}

#[tokio::test]
async fn a_cli_only_on_the_shell_path_appears_after_the_boot_read() {
    let (_agent, dir) = installed(says_ok());
    let worker = tempfile::tempdir().unwrap();
    let shell_dir = tempfile::tempdir().unwrap();
    let prints = format!(
        "echo {START_MARKER}\necho '{}'\necho {END_MARKER}",
        dir.path().display()
    );
    let paths = PathSources {
        worker: Some(path_of(&[worker.path()])),
        shell: Some(fake_shell(shell_dir.path(), &prints)),
        ..PathSources::default()
    };
    let started = Instant::now();
    let lab = Lab::new(with_paths(paths), json!({"agents": {}})).await;
    eventually("the built-in is registered", || async {
        lab.host.registered_ids().contains(&DESCRIBE.to_string())
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn detection_writes_no_configuration() {
    let (_agent, dir) = installed(says_ok());
    let lab = Lab::new(options(path_of(&[dir.path()])), json!({"agents": {}})).await;
    lab.probed().await;
    assert!(lab.host.registered_ids().contains(&DESCRIBE.to_string()));
    let calls = lab.host.calls();
    let written: Vec<&String> = calls
        .iter()
        .map(|(id, _)| id)
        .filter(|id| id.starts_with("configuration::"))
        .collect();
    assert!(written.is_empty(), "{written:?}");
}

/// The real table's Claude Code row alone.
fn claude_row() -> &'static [Builtin] {
    let at = BUILTINS.iter().position(|r| r.key == "claude").unwrap();
    &BUILTINS[at..=at]
}

fn executable(file: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn claude_and_npx_give_claude_code_through_npx() {
    let agent = Scripted::new(says_ok());
    let (npx_dir, claude_dir, inner) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    // A fake `npx` that writes down its arguments and runs the fake agent.
    let wrapper = agent.wrapper(inner.path(), "agent");
    let args_file = inner.path().join("npx-args");
    let npx = npx_dir.path().join("npx");
    let body = format!(
        "printf '%s\\n' \"$@\" > '{}'\nexec '{}' \"$@\"",
        args_file.display(),
        wrapper.display()
    );
    executable(&npx, &body);
    // A fake `claude`, never run.
    executable(&claude_dir.path().join("claude"), "exit 1");

    let worker = path_of(&[claude_dir.path(), npx_dir.path()]);
    let options = ManagerOptions {
        builtins: claude_row(),
        ..options(worker)
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    eventually("Claude Code's probe ended", || async {
        lab.manager.cache("claude").await.is_some()
    })
    .await;

    let row = lab.row("claude").await;
    assert_eq!(row["state"], "ready", "{row}");
    assert_eq!(row["harness"], "acp-claude");
    assert_eq!(row["builtin"], true);
    let entry = lab.manager.entry("claude").await.unwrap();
    assert_eq!(Path::new(&entry.command), npx);
    // npm takes the folder above `npx`'s as the project, never the working folder.
    let prefix = format!("--prefix={}", npx_dir.path().parent().unwrap().display());
    assert_eq!(entry.args, [prefix.as_str(), "-y", CLAUDE_ACP]);
    let args = std::fs::read_to_string(&args_file).unwrap();
    assert_eq!(
        args,
        format!("{prefix}\n-y\n@agentclientprotocol/claude-agent-acp@0.114.0\n")
    );
    let command = format!("{} {prefix} -y {CLAUDE_ACP}", npx.display());
    assert_eq!(row["command"], command);
    // `npx`'s folder comes first, so the `node` beside it is found.
    let env = agent.envs()[0].clone();
    assert_eq!(env["PATH"], path_of(&[npx_dir.path(), claude_dir.path()]));
}

#[test]
fn the_default_options_detect_nothing() {
    let options = ManagerOptions::default();
    assert!(options.builtins.is_empty());
    assert!(options.paths.shell.is_none());
    assert!(options.paths.home.is_none());
    assert!(options.paths.well_known.is_empty());
}
