#![cfg(all(unix, feature = "test-fixtures"))]
//! Built-in agents: a known agent CLI found on the agent PATH is an agent
//! the person did not write. Every CLI here is the fake agent behind a shell
//! wrapper named like a row of a test table, in a temp folder; no test uses
//! the worker's real table or the machine's PATH.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use acp_client::agent_path::{END_MARKER, PathSources, START_MARKER};
use acp_client::builtin::{
    BUILTINS, Builtin, CODEX_ACP, CODEX_ACP_MISSING, PI_ACP, PI_ACP_MISSING,
};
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
    iii_cli_env: &[],
    protocol: 1,
    moves_sessions: false,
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
async fn a_builtin_lists_its_sessions_as_a_declared_agent_does() {
    let folder = tempfile::tempdir().unwrap();
    let row = json!({"sessionId": "ses_1", "cwd": folder.path(), "title": "t", "updatedAt": "u"});
    let (_agent, dir) =
        installed(json!({"answers": {"session/list": {"result": {"sessions": [row]}}}}));
    let lab = Lab::new(options(path_of(&[dir.path()])), json!({"agents": {}})).await;
    lab.probed().await;
    let answer = lab
        .host
        .invoke("acp-found::harness::sessions", json!({}))
        .await
        .unwrap();
    let expected = json!([{"agent_session_id": "ses_1", "cwd": folder.path(), "title": "t", "updated_at": "u"}]);
    assert_eq!(answer["status"], "ok");
    assert_eq!(answer["sessions"], expected);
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
    let body = format!(": > '{}'", marker.display());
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

/// The real table's row of `key` alone.
fn row_of(key: &str) -> &'static [Builtin] {
    let at = BUILTINS.iter().position(|r| r.key == key).unwrap();
    &BUILTINS[at..=at]
}

fn codex_row() -> &'static [Builtin] {
    row_of("codex")
}

fn executable(file: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn codex_and_npx_give_codex_through_npx() {
    let agent = Scripted::new(says_ok());
    let (npx_dir, codex_dir, inner) = (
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
    // A fake `codex`, never run.
    executable(&codex_dir.path().join("codex"), "exit 1");

    let worker = path_of(&[codex_dir.path(), npx_dir.path()]);
    let options = ManagerOptions {
        builtins: codex_row(),
        ..options(worker)
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    eventually("Codex's probe ended", || async {
        lab.manager.cache("codex").await.is_some()
    })
    .await;

    let row = lab.row("codex").await;
    assert_eq!(row["state"], "ready", "{row}");
    assert_eq!(row["harness"], "acp-codex");
    assert_eq!(row["builtin"], true);
    let entry = lab.manager.entry("codex").await.unwrap();
    assert_eq!(Path::new(&entry.command), npx);
    // npm takes the folder above `npx`'s as the project, never the working folder.
    let prefix = format!("--prefix={}", npx_dir.path().parent().unwrap().display());
    assert_eq!(entry.args, [prefix.as_str(), "-y", CODEX_ACP]);
    let args = std::fs::read_to_string(&args_file).unwrap();
    assert_eq!(
        args,
        format!("{prefix}\n-y\n@agentclientprotocol/codex-acp@2.13.0\n")
    );
    let command = format!("{} {prefix} -y {CODEX_ACP}", npx.display());
    assert_eq!(row["command"], command);
    // `npx`'s folder comes first, so the `node` beside it is found.
    let env = agent.envs()[0].clone();
    assert_eq!(env["PATH"], path_of(&[npx_dir.path(), codex_dir.path()]));
}

#[tokio::test]
async fn pi_and_npx_give_pi_through_npx() {
    let agent = Scripted::new(says_ok());
    let (npx_dir, pi_dir, inner) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let wrapper = agent.wrapper(inner.path(), "agent");
    let npx = npx_dir.path().join("npx");
    executable(&npx, &format!("exec '{}' \"$@\"", wrapper.display()));
    executable(&pi_dir.path().join("pi"), "exit 1");

    let options = ManagerOptions {
        builtins: row_of("pi"),
        ..options(path_of(&[pi_dir.path(), npx_dir.path()]))
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    eventually("pi's probe ended", || async {
        lab.manager.cache("pi").await.is_some()
    })
    .await;

    let row = lab.row("pi").await;
    assert_eq!(row["state"], "ready", "{row}");
    assert_eq!(row["harness"], "acp-pi");
    let entry = lab.manager.entry("pi").await.unwrap();
    assert_eq!(Path::new(&entry.command), npx);
    let prefix = format!("--prefix={}", npx_dir.path().parent().unwrap().display());
    assert_eq!(entry.args, [prefix.as_str(), "-y", PI_ACP]);
    assert_eq!(PI_ACP, "pi-acp@0.0.36");
    // The adapter is told which `pi` to run: the file found, by its path.
    let pi = pi_dir.path().join("pi");
    assert_eq!(entry.env["PI_ACP_PI_COMMAND"], pi.to_str().unwrap());
    let env = agent.envs()[0].clone();
    assert_eq!(env["PI_ACP_PI_COMMAND"], pi.to_str().unwrap());
    assert_eq!(env["PATH"], path_of(&[npx_dir.path(), pi_dir.path()]));
}

#[tokio::test]
async fn pi_without_its_adapter_or_npx_says_how_to_install_the_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    // No command in the mark: the agent PATH holds `pi` alone.
    executable(&dir.path().join("pi"), &format!(": > '{}'", mark.display()));
    let options = ManagerOptions {
        builtins: row_of("pi"),
        ..options(path_of(&[dir.path()]))
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    eventually("pi's probe ended", || async {
        lab.manager.cache("pi").await.is_some()
    })
    .await;

    let row = lab.row("pi").await;
    assert_eq!(row["state"], "soon", "{row}");
    assert_eq!(row["detail"], PI_ACP_MISSING, "{row}");
    assert_eq!(row["command"], "pi-acp");
    // A sign-in and a sign-out start nothing either.
    let refused = lab.manager.sign_in_start("pi", None).await.unwrap_err();
    assert_eq!(refused, PI_ACP_MISSING);
    let refused = lab.manager.sign_out("pi").await.unwrap_err();
    assert_eq!(refused, PI_ACP_MISSING);
    assert!(!mark.exists(), "pi was run");
}

/// Codex's row with only a fake `codex` on the agent PATH, which leaves a
/// mark when run, once its first probe ended; neither the adapter nor `npx`
/// is installed. The fake agent is installed by no one yet.
async fn codex_alone() -> (Lab, Scripted, TempDir, PathBuf) {
    let agent = Scripted::new(says_ok());
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let body = format!(": > '{}'", mark.display());
    executable(&dir.path().join("codex"), &body);
    let options = ManagerOptions {
        builtins: codex_row(),
        ..options(path_of(&[dir.path()]))
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    eventually("Codex's probe ended", || async {
        lab.manager.cache("codex").await.is_some()
    })
    .await;
    (lab, agent, dir, mark)
}

fn ids_of(lab: &Lab, key: &str) -> Vec<String> {
    let prefix = format!("acp-{key}::");
    let ids = lab.host.registered_ids().into_iter();
    ids.filter(|id| id.starts_with(&prefix)).collect()
}

#[tokio::test]
async fn codex_without_its_adapter_or_npx_says_how_to_install_the_adapter_and_starts_nothing() {
    let (lab, agent, dir, mark) = codex_alone().await;

    let row = lab.row("codex").await;
    assert_eq!(row["state"], "soon", "{row}");
    assert_eq!(row["detail"], CODEX_ACP_MISSING, "{row}");
    assert_eq!(row["builtin"], true);
    assert_eq!(row["command"], "codex-acp");
    let describe = "acp-codex::harness::describe";
    let described = lab.host.invoke(describe, json!({})).await.unwrap();
    assert_eq!(described["state"], "soon");
    assert_eq!(described["detail"], CODEX_ACP_MISSING);

    // A turn sent to it ends with the same detail.
    let payload = json!({
        "session_id": "s1",
        "turn_id": "t1",
        "harness": "acp-codex",
        "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
        "user_entry_id": "e_t1_user",
        "cwd": lab.folder.path(),
    });
    let turn = lab.host.invoke("acp-codex::harness::turn", payload);
    turn.await.unwrap();
    let completed = lab.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["reason"], CODEX_ACP_MISSING);
    // So does a list of its sessions, and it starts nothing either.
    let listed = lab
        .host
        .invoke("acp-codex::harness::sessions", json!({}))
        .await
        .unwrap();
    assert_eq!(
        listed,
        json!({"status": "failed", "message": CODEX_ACP_MISSING})
    );

    // Rechecks start nothing either.
    for _ in 0..3 {
        assert!(lab.manager.recheck().await);
    }
    assert_eq!(lab.row("codex").await["detail"], CODEX_ACP_MISSING);
    assert!(!mark.exists(), "codex was run");
    assert!(agent.log().is_empty());
    let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(files.len(), 1, "{files:?}");

    // `codex` removed: the built-in goes away.
    std::fs::remove_file(dir.path().join("codex")).unwrap();
    assert!(lab.manager.recheck().await);
    assert!(
        ids_of(&lab, "codex").is_empty(),
        "{:?}",
        ids_of(&lab, "codex")
    );
}

#[tokio::test]
async fn the_adapter_installed_later_makes_codex_ready_at_the_next_recheck() {
    let (lab, agent, dir, mark) = codex_alone().await;
    let adapter = agent.wrapper(dir.path(), "codex-acp");
    assert!(lab.manager.recheck().await);
    eventually("Codex is ready", || async {
        lab.row("codex").await["state"] == "ready"
    })
    .await;
    let entry = lab.manager.entry("codex").await.unwrap();
    assert_eq!(Path::new(&entry.command), adapter);
    assert!(methods(&agent).contains(&"initialize".to_string()));
    assert!(!mark.exists(), "codex was run");
}

/// Codex without its adapter runs the bare `codex-acp`, as an entry of the
/// person's may: swapping one for the other is a new agent.
#[tokio::test]
async fn an_own_bare_adapter_entry_and_codex_without_it_keep_no_state_of_the_other() {
    let dir = tempfile::tempdir().unwrap();
    executable(&dir.path().join("codex"), "exit 1");
    let options = ManagerOptions {
        builtins: codex_row(),
        ..options(path_of(&[dir.path()]))
    };
    let own = json!({"agents": {"codex": {"command": "codex-acp", "args": []}}});
    let lab = Lab::new(options, own).await;
    eventually("the own entry's probe ended", || async {
        lab.manager.cache("codex").await.is_some()
    })
    .await;
    let row = lab.row("codex").await;
    assert_eq!(row["builtin"], false, "{row}");
    assert_ne!(row["detail"], CODEX_ACP_MISSING, "{row}");

    lab.apply(json!({"agents": {}})).await;
    eventually("the built-in says what is missing", || async {
        let row = lab.row("codex").await;
        row["builtin"] == true && row["detail"] == CODEX_ACP_MISSING
    })
    .await;
}

/// Claude Code's ACP adapter, installed and working, under the key `claude`
/// and under others: never started, never a harness, each entry an issue.
#[tokio::test]
async fn the_claude_code_adapter_is_refused_under_any_key_and_never_started() {
    let agent = Scripted::new(says_ok());
    let dir = tempfile::tempdir().unwrap();
    for name in ["claude-agent-acp", "claude-code-acp", "npx", "claude"] {
        agent.wrapper(dir.path(), name);
    }
    agent.wrapper(dir.path(), "fake-cli");
    let config = json!({"agents": {
        "claude": {"name": "Claude Code", "command": "claude-agent-acp", "args": []},
        "cc": {"command": "npx", "args": ["-y", "@agentclientprotocol/claude-agent-acp@0.114.0"]},
        "old": {"command": "claude-code-acp", "disabled": true},
        "wrapped": {"command": "fake-cli", "env": {"CLAUDE_CODE_EXECUTABLE": "/usr/bin/claude"}},
    }});
    let options = ManagerOptions {
        builtins: BUILTINS,
        ..options(path_of(&[dir.path()]))
    };
    let lab = Lab::new(options, config).await;
    assert!(lab.manager.recheck().await);
    for key in ["claude", "cc", "old", "wrapped"] {
        assert!(
            ids_of(&lab, key).is_empty(),
            "{key}: {:?}",
            ids_of(&lab, key)
        );
    }
    let list = serde_json::to_value(lab.manager.list().await).unwrap();
    assert_eq!(list["agents"], json!([]), "{list}");
    let issues: Vec<&str> = list["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        issues,
        ["agents.cc", "agents.claude", "agents.old", "agents.wrapped"]
    );
    for issue in list["issues"].as_array().unwrap() {
        let message = issue["message"].as_str().unwrap();
        assert!(message.contains("Claude Code's ACP adapter"), "{message}");
        assert!(message.contains("`claude-code` Chat harness"), "{message}");
    }
    assert!(agent.log().is_empty(), "{:?}", agent.log());

    // The old way to turn the built-in off still loads, with nothing to turn off.
    lab.apply(json!({"agents": {"claude": {"disabled": true}}}))
        .await;
    let list = serde_json::to_value(lab.manager.list().await).unwrap();
    assert_eq!(list["issues"], json!([]), "{list}");
    assert!(ids_of(&lab, "claude").is_empty());
    assert!(agent.log().is_empty(), "{:?}", agent.log());
}

#[tokio::test]
async fn codex_gets_the_engine_address_in_its_shell_while_it_is_told_about_iii() {
    let at = BUILTINS.iter().position(|r| r.key == "codex").unwrap();
    // The engine address is filled in, so Codex's shell gets `III_URL` under any environment policy.
    let shell = r#"{"shell_environment_policy":{"set":{"III_URL":"ws://127.0.0.1:1"}}}"#;
    for (config, wanted) in [
        (json!({"agents": {}}), Some(shell)),
        (json!({"agents": {}, "iii_cli": false}), None),
        // An own entry is not the built-in: its `env` is all it gets.
        (
            json!({"agents": {"codex": {"command": "codex-acp", "env": {"CODEX_CONFIG": "{}"}}}}),
            Some("{}"),
        ),
    ] {
        let (agent, dir) = (Scripted::new(says_ok()), tempfile::tempdir().unwrap());
        agent.wrapper(dir.path(), "codex-acp");
        let options = ManagerOptions {
            builtins: &BUILTINS[at..=at],
            engine_url: Some("ws://127.0.0.1:1".into()),
            ..options(path_of(&[dir.path()]))
        };
        let lab = Lab::new(options, config.clone()).await;
        eventually("Codex's probe ended", || async {
            lab.manager.cache("codex").await.is_some()
        })
        .await;
        let env = agent.envs()[0].clone();
        assert_eq!(env["CODEX_CONFIG"].as_str(), wanted, "{config}");
    }
}

#[tokio::test]
async fn an_own_entry_with_the_builtins_command_does_not_reuse_its_process() {
    const WITH_ENV: &[Builtin] = &[Builtin {
        iii_cli_env: &[("FOUND_CONFIG", "{III_URL}")],
        ..TABLE[0]
    }];
    let ok =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    let (agent, dir) = installed(json!({"prompts": [{"updates": [ok]}, {"updates": [ok]}]}));
    let options = ManagerOptions {
        builtins: WITH_ENV,
        engine_url: Some("ws://127.0.0.1:1".into()),
        ..options(path_of(&[dir.path()]))
    };
    let lab = Lab::new(options, json!({"agents": {}})).await;
    lab.probed().await;
    lab.turn("s1", "t1").await;
    lab.completed("s1", "t1").await;
    assert!(agent.envs().last().unwrap()["FOUND_CONFIG"].is_string());

    // The same command, args and env: only the built-in identity changes.
    let builtin = lab.manager.entry("found").await.unwrap();
    let own = json!({"agents": {"found": {"command": builtin.command}}});
    lab.apply(own).await;
    let entry = lab.manager.entry("found").await.unwrap();
    assert!(!entry.builtin);
    assert_eq!(entry.fingerprint(), builtin.fingerprint());
    // The changed entry is probed again: the built-in's probe, its turn, this probe.
    eventually("the own entry is probed", || async {
        agent.envs().len() == 3
    })
    .await;
    lab.probed().await;
    let started = agent.envs().len();
    lab.turn("s1", "t2").await;
    lab.completed("s1", "t2").await;
    let envs = agent.envs();
    assert_eq!(
        envs.len(),
        started + 1,
        "the turn reused the built-in's process"
    );
    assert!(envs.last().unwrap().get("FOUND_CONFIG").is_none());
}

#[test]
fn the_default_options_detect_nothing() {
    let options = ManagerOptions::default();
    assert!(options.builtins.is_empty());
    assert!(options.paths.shell.is_none());
    assert!(options.paths.home.is_none());
    assert!(options.paths.well_known.is_empty());
}
