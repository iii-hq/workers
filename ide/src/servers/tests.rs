//! Real servers: this test binary, started again as a small program that
//! listens ([`listener`]), through the worker's own ways to run a command.
//! Every test ends what it started, by its number.

use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use iii_sdk::protocol::{Activation, Caller};
use serde_json::{Value, json};

use super::*;
use crate::background::{Background, Owner};
use crate::config::{EnvConfig, ShellConfig};
use crate::functions::{exec, exec_bg};
use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD, JobStatus, StoppedBy};

const LISTEN: &str = "SERVERS_TEST_LISTEN";
const REPORT: &str = "SERVERS_TEST_REPORT";
const WITH_CHILD: &str = "SERVERS_TEST_WITH_CHILD";
const STAYS: &str = "SERVERS_TEST_STAYS";
const WITH_HEIR: &str = "SERVERS_TEST_WITH_HEIR";
const REPLACES_ITSELF: &str = "SERVERS_TEST_REPLACES_ITSELF";
#[cfg(target_os = "linux")]
const HIDES: &str = "SERVERS_TEST_HIDES";
/// Stands for a password in a command line: one more test name to run.
const PASSWORD: &str = "hunter2-in-an-argument";

static ASKED_TO_END: AtomicBool = AtomicBool::new(false);

extern "C" fn asked_to_end(_: libc::c_int) {
    ASKED_TO_END.store(true, Ordering::Relaxed);
}

/// Where a listener that `report`s says that it was asked to end, with the number
/// of the one it left in its place, or 0.
fn farewell(report: &str) -> String {
    format!("{report}.ended")
}

/// The file in a listener's folder that has it close its own socket, and that it
/// then removes.
fn let_go(pid: u32) -> String {
    format!("let-go-{pid}")
}

/// Not a test of its own: with the variables above it is the server of the
/// others. It listens, writes its number and its port to a file, and waits to
/// be ended.
#[test]
fn listener() {
    let (Ok(address), Ok(report)) = (std::env::var(LISTEN), std::env::var(REPORT)) else {
        return;
    };
    let on_end = if std::env::var(STAYS).is_ok() {
        libc::SIG_IGN
    } else {
        asked_to_end as *const () as libc::sighandler_t
    };
    // SAFETY: only this process's own handling of SIGTERM changes, and the
    // handler does nothing but store a flag.
    unsafe { libc::signal(libc::SIGTERM, on_end) };
    #[cfg(target_os = "linux")]
    if std::env::var(HIDES).is_ok() {
        let no: libc::c_ulong = 0;
        // SAFETY: it changes who may look into this process, and nothing else.
        assert_eq!(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, no) }, 0);
    }
    let Ok(socket) = std::net::TcpListener::bind(&address) else {
        std::fs::write(&report, "taken").unwrap();
        std::process::exit(1);
    };
    let port = socket.local_addr().unwrap().port();
    let mut sleep = Command::new("sleep");
    sleep.arg("120");
    let with_heir = std::env::var(WITH_HEIR).is_ok();
    if with_heir {
        // In another group, with the socket as its input.
        let socket = OwnedFd::from(socket.try_clone().unwrap());
        sleep.stdin(Stdio::from(socket)).process_group(0);
    }
    let child =
        (with_heir || std::env::var(WITH_CHILD).is_ok()).then(|| sleep.spawn().unwrap().id());
    drop(sleep);
    let half = format!("{report}.half");
    let pid = std::process::id();
    std::fs::write(&half, format!("{pid} {port} {}", child.unwrap_or(0))).unwrap();
    std::fs::rename(&half, &report).unwrap();
    let mut socket = Some(socket);
    for _ in 0..12_000 {
        if ASKED_TO_END.load(Ordering::Relaxed) {
            let next = socket
                .filter(|_| std::env::var(REPLACES_ITSELF).is_ok())
                .map(|socket| {
                    let mut next = Command::new("sleep");
                    next.arg("120").stdin(Stdio::from(OwnedFd::from(socket)));
                    next.spawn().unwrap().id()
                });
            std::fs::write(farewell(&report), next.unwrap_or(0).to_string()).unwrap();
            break;
        }
        if socket.is_some() && Path::new(&let_go(pid)).exists() {
            socket = None;
            std::fs::remove_file(let_go(pid)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::process::exit(0);
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Running {
    pid: u32,
    port: u16,
    child: u32,
}

/// What the tests share: one at a time, since another test ends every job
/// there is, and a folder for what the listeners report.
struct Bench {
    servers: Servers,
    folder: tempfile::TempDir,
    _one_at_a_time: [tokio::sync::MutexGuard<'static, ()>; 2],
}

fn listener_command() -> (String, Vec<String>) {
    let program = std::env::current_exe().unwrap();
    let args = ["--exact", "servers::tests::listener", PASSWORD];
    (
        program.to_string_lossy().into_owned(),
        args.map(str::to_string).to_vec(),
    )
}

fn config() -> Arc<ShellConfig> {
    let mut config = ShellConfig {
        env: EnvConfig::inherit_all(),
        ..ShellConfig::default()
    };
    config.fs.allow_unjailed = true;
    config.compile_denylist().unwrap();
    Arc::new(config)
}

fn no_engine() -> IIIClient {
    IIIClient::new("ws://stub-not-connected:0")
}

impl Bench {
    async fn new() -> Self {
        let one_at_a_time = [
            GAUGE_TEST_GUARD.lock().await,
            HOST_SWEEP_TEST_GUARD.lock().await,
        ];
        Self {
            servers: Servers::new(None, None),
            folder: tempfile::tempdir().unwrap(),
            _one_at_a_time: one_at_a_time,
        }
    }

    fn report(&self) -> PathBuf {
        self.folder.path().join(uuid::Uuid::new_v4().to_string())
    }

    /// A background job of chat `session` that listens at `address`.
    async fn job(&self, session: &str, address: &str, more: &[&str]) -> (String, String) {
        self.job_of(json!({ "session_id": session }), address, more)
            .await
    }

    /// [`Self::job`], with `who` as the fields that say whose it is.
    async fn job_of(&self, who: Value, address: &str, more: &[&str]) -> (String, String) {
        let report = self.report();
        let (command, args) = listener_command();
        let mut env = json!({ LISTEN: address, REPORT: report });
        for key in more {
            env[*key] = json!("1");
        }
        let mut request = who;
        request["command"] = json!(command);
        request["args"] = json!(args);
        request["env"] = env;
        request["cwd"] = json!(self.folder.path());
        let started = exec_bg::handle(
            config(),
            no_engine(),
            serde_json::from_value(request).unwrap(),
        )
        .await
        .unwrap();
        (started.job_id, written(&report).await)
    }

    /// A job of chat `a` that starts two servers in its one group; `before` is
    /// what its shell runs for the second one first.
    async fn pair(&self, before: &str) -> (String, Running, Running) {
        let (first, second) = (self.report(), self.report());
        let script =
            format!(r#"({before} export {REPORT}="$SECOND"; exec "$0" "$@") & exec "$0" "$@""#);
        let env = json!({ LISTEN: "127.0.0.1:0", REPORT: first, "SECOND": second });
        let job = self.shell_job(&script, env).await;
        let first = running(&written(&first).await);
        (job, first, running(&written(&second).await))
    }

    /// A job of chat `a` in which a shell runs `script`; `"$0" "$@"` is the
    /// listener there.
    async fn shell_job(&self, script: &str, env: Value) -> String {
        let (program, more) = listener_command();
        let mut args = vec!["-c".to_string(), script.to_string(), program];
        args.extend(more);
        let request = json!({ "command": "sh", "args": args, "session_id": "a", "env": env });
        let started = exec_bg::handle(
            config(),
            no_engine(),
            serde_json::from_value(request).unwrap(),
        );
        started.await.unwrap().job_id
    }

    async fn listed(&self, all: bool) -> Vec<Server> {
        let answer = self.servers.list(ListRequest { all }).await;
        assert!(answer.supported, "ports can be read on Linux and macOS");
        answer.servers
    }

    async fn at(&self, port: u16) -> Option<Server> {
        self.listed(true)
            .await
            .into_iter()
            .find(|it| it.port == port)
    }

    /// The person's click.
    async fn click(&self, id: &str, asked: bool) -> Result<StopState, String> {
        let request = json!({ "id": id, "asked": asked });
        let stopped = self.servers.stop(serde_json::from_value(request).unwrap());
        stopped
            .await
            .map(|response| response.state)
            .map_err(|error| error.code.to_string())
    }

    /// The harness's call of `shell::servers::stop-own` with `metadata`.
    async fn stop_own(&self, id: &str, metadata: Option<Value>) -> Result<StopState, String> {
        self.stop_own_in(id, call_with(metadata, None)).await
    }

    async fn stop_own_in(
        &self,
        id: &str,
        call: iii_sdk::InvocationCtx,
    ) -> Result<StopState, String> {
        // What the caller writes itself never counts.
        let request = json!({ "id": id, "session_id": "a", "__harness_session": "a",
            "__harness_agent_call": true });
        iii_sdk::scope(
            call,
            self.servers
                .stop_own(serde_json::from_value(request).unwrap()),
        )
        .await
        .map(|response| response.state)
        .map_err(|error| error.code.to_string())
    }
}

/// The engine these tests have, asked who is called `name`. `decoy` is connected
/// and has functions, `slow` gets no answer.
pub(super) fn worker_info(name: &str) -> Result<Value, Error> {
    let function = match name {
        "harness" => "harness::send",
        "decoy" => "decoy::send",
        "slow" => return Err(Error::Timeout),
        _ => {
            return Err(Error::Remote {
                code: "NOT_FOUND".to_string(),
                message: format!("Worker '{name}' is not connected."),
                stacktrace: None,
            });
        }
    };
    Ok(json!({ "worker": { "id": connection(name), "name": name },
        "functions": [{ "function_id": function, "namespace": "default" }] }))
}

fn connection(name: &str) -> String {
    format!("connection-of-{name}")
}

/// A caller as the engine names it.
fn caller(id: Option<&str>, name: Option<&str>) -> Option<Caller> {
    Some(Caller {
        worker_id: id.map(connection),
        worker_name: name.map(str::to_string),
        ..Caller::default()
    })
}

/// A call by the harness.
fn call_with(metadata: Option<Value>, baggage: Option<&str>) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: STOP_OWN_FN.to_string(),
        invocation_id: "invocation".to_string(),
        caller: caller(Some("harness"), Some("harness")),
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage: baggage.map(str::to_string),
    }
}

/// As the harness's turn loop calls for chat `session`.
fn own_turn(session: &str) -> Option<Value> {
    Some(json!({ "__harness_session": session, "__harness_agent_call": true }))
}

async fn written(report: &Path) -> String {
    for _ in 0..1_000 {
        if let Ok(text) = std::fs::read_to_string(report)
            && !text.is_empty()
        {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the listener did not report");
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1_000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("not in time: {what}");
}

fn running(report: &str) -> Running {
    let numbers: Vec<u32> = report
        .split(' ')
        .map(|number| number.parse().expect("it listens"))
        .collect();
    Running {
        pid: numbers[0],
        port: numbers[1] as u16,
        child: numbers[2],
    }
}

/// Not ended, or ended and not waited for yet.
fn runs(pid: u32) -> bool {
    iii_processes::process_group(pid)
        .is_some_and(|group| iii_processes::group_members(group).contains(&pid))
}

/// Ends one process this file started, whatever a test found out about it.
fn end_now(pid: u32) {
    // SAFETY: a process this test started and has just seen running.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

/// One started by hand, outside iii, in a group of its own or in this one.
fn by_hand(bench: &Bench, own_group: bool) -> (Child, PathBuf) {
    let report = bench.report();
    let (program, args) = listener_command();
    let mut command = Command::new(program);
    command
        .args(args)
        .env(LISTEN, "127.0.0.1:0")
        .env(REPORT, &report)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // These tests may run from a chat themselves.
    for key in [
        "III_STARTED_FROM_SESSION",
        "III_SESSION_ID",
        "III_WORKER_NAME",
    ] {
        command.env_remove(key);
    }
    if own_group {
        command.process_group(0);
    }
    (command.spawn().unwrap(), report)
}

async fn finished(job_id: &str) -> jobs::JobRecord {
    for _ in 0..1_500 {
        let handle = jobs::get(job_id).await.expect("the job is kept");
        let handle = handle.lock().await;
        if handle.finalized {
            return handle.record.clone();
        }
        drop(handle);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{job_id} did not finish");
}

#[tokio::test]
async fn each_chat_has_its_own_server_and_no_argument_is_shown() {
    let bench = Bench::new().await;
    let (job_a, a) = bench.job("a", "127.0.0.1:0", &[]).await;
    let (job_b, b) = bench.job("b", "0.0.0.0:0", &[]).await;
    let (a, b) = (running(&a), running(&b));
    // The port is taken: the one that wanted it has none, and the first keeps
    // its own.
    let (job_c, c) = bench.job("b", &format!("127.0.0.1:{}", a.port), &[]).await;
    assert_eq!(c, "taken");

    let servers = bench.listed(false).await;
    let at = |port: u16| {
        let mut found = servers.iter().filter(|it| it.port == port);
        let server = found.next().expect("it is listed");
        assert!(found.next().is_none(), "one server on {port}");
        server
    };
    let (server_a, server_b) = (at(a.port), at(b.port));
    assert_eq!(server_a.session_id.as_deref(), Some("a"));
    assert_eq!(server_b.session_id.as_deref(), Some("b"));
    assert_eq!(server_a.job_id.as_deref(), Some(job_a.as_str()));
    assert_eq!(server_a.from, Some(StartedBy::Agent));
    assert_eq!(server_a.host, "127.0.0.1");
    assert_eq!(server_b.host, "0.0.0.0");
    assert!(server_a.can_stop && !server_a.ask_first);
    assert!(server_a.also_ends.is_empty());
    assert!(server_a.started_at_ms.is_some());
    let folder = PathBuf::from(server_a.folder.as_ref().unwrap());
    assert_eq!(
        folder.canonicalize().unwrap(),
        bench.folder.path().canonicalize().unwrap()
    );
    // The harness finds a job's server by the group both name.
    let of_job = jobs::get(&job_a).await.expect("the job is there");
    let of_job = of_job.lock().await.group_key();
    assert!(of_job.is_some());
    assert_eq!(of_job, server_a.group);
    let answer = serde_json::to_string(&bench.listed(true).await).unwrap();
    assert!(!answer.contains(PASSWORD), "an argument is shown");

    // An agent's own list has no other chat's id, nor its job.
    let seen = iii_sdk::scope(
        call_with(None, Some("iii.session.id=a")),
        bench.servers.list(ListRequest { all: false }),
    )
    .await
    .servers;
    let chat_at = |port: u16| {
        let server = seen.iter().find(|it| it.port == port).unwrap();
        (server.session_id.as_deref(), server.job_id.is_some())
    };
    assert_eq!(chat_at(a.port), (Some("a"), true));
    assert_eq!(chat_at(b.port), (None, false));

    for (job, server) in [(job_a, server_a), (job_b, server_b)] {
        assert_eq!(bench.click(&server.id, false).await, Ok(StopState::Stopped));
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
    finished(&job_c).await;
    jobs::JOBS.map.lock().await.remove(&job_c);
}

/// `npm run dev &`: the command has ended, the server has not.
#[tokio::test]
async fn a_server_stays_with_its_chat_after_its_command_and_ends_once() {
    let bench = Bench::new().await;
    let report = bench.report();
    let (program, args) = listener_command();
    let mut line = vec![
        "-c".to_string(),
        r#""$0" "$@" >/dev/null 2>&1 &"#.to_string(),
        program,
    ];
    line.extend(args);
    let request = json!({ "command": "sh", "args": line, "session_id": "a",
        "env": { LISTEN: "127.0.0.1:0", REPORT: report } });
    let ran = exec::handle(
        config(),
        no_engine(),
        serde_json::from_value(request).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(ran.exit_code, Some(0));
    let server = running(&written(&report).await);

    let found = bench.at(server.port).await.expect("it is listed");
    assert_eq!(found.session_id.as_deref(), Some("a"));
    assert_eq!((found.job_id.as_deref(), found.can_stop), (None, true));

    // Two devices press Stop.
    let (one, two) = tokio::join!(bench.click(&found.id, false), bench.click(&found.id, false));
    let mut states = [one.unwrap(), two.unwrap()];
    states.sort_by_key(|state| *state == StopState::Gone);
    assert_eq!(states, [StopState::Stopped, StopState::Gone]);
    assert!(!runs(server.pid));
    assert!(bench.at(server.port).await.is_none());
}

/// The same as a background job: it runs on while the server holds its output.
#[tokio::test]
async fn a_server_whose_jobs_command_has_ended_is_asked_to_end_first() {
    let bench = Bench::new().await;
    let (report, go) = (bench.report(), bench.report());
    let job = bench
        .shell_job(
            r#""$0" "$@" & while [ ! -e "$GO" ]; do sleep 0.05; done"#,
            json!({ LISTEN: "127.0.0.1:0", REPORT: report, "GO": go }),
        )
        .await;
    let server = running(&written(&report).await);
    let found = bench.at(server.port).await.unwrap();
    assert_eq!(found.job_id.as_deref(), Some(job.as_str()));

    let handle = jobs::get(&job).await.unwrap();
    let command = handle.lock().await.host_pid.unwrap();
    std::fs::write(&go, "").unwrap();
    until("the command has ended", || {
        !iii_processes::is_running(command)
    })
    .await;
    assert_eq!(bench.click(&found.id, false).await, Ok(StopState::Stopped));
    assert!(!runs(server.pid));
    let asked = farewell(&report.to_string_lossy());
    assert!(Path::new(&asked).exists(), "it was ended without a word");
    let record = finished(&job).await;
    assert_eq!(record.stopped_by, Some(StoppedBy::User));
    assert!(record.note().is_some(), "its agent isn't told");
    jobs::JOBS.map.lock().await.remove(&job);
}

/// `npm run dev &` as an agent's background job: the job is over for the agent, and
/// the server it left is still the job's, here as in the Chat.
#[tokio::test]
async fn a_server_that_a_finished_job_left_is_stopped_as_in_the_chat() {
    let bench = Bench::new().await;
    let report = bench.report();
    let job = bench
        .shell_job(
            r#""$0" "$@" >/dev/null 2>&1 &"#,
            json!({ LISTEN: "127.0.0.1:0", REPORT: report }),
        )
        .await;
    let server = running(&written(&report).await);
    let record = finished(&job).await;
    assert_eq!(
        (record.status, record.stopped_by),
        (JobStatus::Finished, None)
    );

    let found = bench.at(server.port).await.unwrap();
    assert_eq!(found.session_id.as_deref(), Some("a"));
    assert_eq!(found.job_id.as_deref(), Some(job.as_str()));
    assert_eq!(bench.click(&found.id, false).await, Ok(StopState::Stopped));
    assert!(!runs(server.pid));

    let handle = jobs::get(&job).await.unwrap();
    for _ in 0..1_000 {
        if handle.lock().await.ended_at_ms().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    jobs::JOBS.map.lock().await.remove(&job);
    let handle = handle.lock().await;
    assert!(handle.ended_at_ms().is_some(), "nothing of it runs");
    assert_eq!(handle.record.status, JobStatus::Finished);
    assert_eq!(handle.record.stopped_by, Some(StoppedBy::User));
    assert_eq!(handle.record.note(), Some(jobs::LEFT_STOPPED_BY_USER_NOTE));
}

/// A program opened the port, handed it to one in another group and lives on
/// without it.
#[tokio::test]
async fn one_that_gave_its_port_away_is_not_stopped_for_it() {
    let bench = Bench::new().await;
    // While somebody observes, the last reading's owners are remembered.
    bench.servers.observe_for_test(true);
    let (job, server) = bench.job("a", "127.0.0.1:0", &[WITH_HEIR]).await;
    let server = running(&server);
    let before = bench.at(server.port).await.unwrap();
    let let_go = bench.folder.path().join(let_go(server.pid));
    std::fs::write(&let_go, "").unwrap();
    until("the socket is closed", || !let_go.exists()).await;

    assert_eq!(bench.click(&before.id, false).await, Ok(StopState::Gone));
    assert!(runs(server.pid) && runs(server.child));
    let heir = bench.at(server.port).await.unwrap();
    assert_ne!(heir.id, before.id);
    assert_eq!(bench.click(&heir.id, false).await, Ok(StopState::Stopped));
    assert!(runs(server.pid) && !runs(server.child));

    end_now(server.pid);
    finished(&job).await;
    jobs::JOBS.map.lock().await.remove(&job);
}

/// A program of this user that doesn't let itself be looked into, as `sshd`'s
/// with a forwarded port: the port is taken, by nobody knows whom.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_port_whose_program_hides_is_shown_and_cant_be_stopped() {
    // SAFETY: getuid has no preconditions and cannot fail.
    if unsafe { libc::getuid() } == 0 {
        eprintln!("[skip] root may look into every program");
        return;
    }
    let bench = Bench::new().await;
    let (job, server) = bench.job("a", "127.0.0.1:0", &[HIDES]).await;
    let server = running(&server);
    let found = bench.at(server.port).await;
    let refused = bench.click(&format!("port-{}", server.port), true).await;
    let still = runs(server.pid);
    end_now(server.pid);
    finished(&job).await;
    jobs::JOBS.map.lock().await.remove(&job);

    let found = found.expect("the port is taken");
    assert_eq!((&found.name, &found.session_id), (&None, &None));
    assert!(!found.can_stop && found.why_not.is_some());
    assert_eq!(refused, Err("cannot_stop".to_string()));
    assert!(still);
}

#[tokio::test]
async fn stop_ends_one_server_with_what_it_started_and_says_who_asked() {
    let bench = Bench::new().await;
    let (first_job, first) = bench.job("a", "127.0.0.1:0", &[WITH_CHILD]).await;
    let (second_job, second) = bench.job("a", "127.0.0.1:0", &[WITH_CHILD]).await;
    let (first, second) = (running(&first), running(&second));
    assert!(runs(first.child) && runs(second.child));

    let id = bench.at(first.port).await.unwrap().id;
    assert_eq!(bench.click(&id, false).await, Ok(StopState::Stopped));
    assert!(!runs(first.pid) && !runs(first.child));
    assert!(
        runs(second.pid) && runs(second.child),
        "the other one stays"
    );
    let record = finished(&first_job).await;
    assert_eq!(record.status, JobStatus::Killed);
    assert_eq!(record.stopped_by, Some(StoppedBy::User));

    // By its own agent: no person did, and it has nothing to be told.
    let id = bench.at(second.port).await.unwrap().id;
    assert_eq!(
        bench.stop_own(&id, own_turn("a")).await,
        Ok(StopState::Stopped)
    );
    assert!(!runs(second.pid) && !runs(second.child));
    let record = finished(&second_job).await;
    assert_eq!(record.status, JobStatus::Killed);
    assert_eq!(record.stopped_by, Some(StoppedBy::Agent));
    assert_eq!(record.note(), None);
    for job in [first_job, second_job] {
        jobs::JOBS.map.lock().await.remove(&job);
    }
}

/// One command, two servers in one group: a signal can't tell them apart, so
/// the button says both, and an agent needs both to be its chat's.
#[tokio::test]
async fn servers_that_end_together_say_so_and_are_all_asked_about() {
    let bench = Bench::new().await;
    for (before, ask_first, own) in [
        ("", false, Ok(StopState::Stopped)),
        (
            "export III_STARTED_FROM_SESSION=b;",
            true,
            Err("not_this_chat".to_string()),
        ),
        (
            "unset III_STARTED_FROM_SESSION III_SESSION_ID;",
            true,
            Err("not_this_chat".to_string()),
        ),
    ] {
        let (job, first, second) = bench.pair(before).await;
        let found = bench.at(first.port).await.unwrap();
        let other = bench.at(second.port).await.unwrap();
        assert_eq!(found.session_id.as_deref(), Some("a"));
        assert_eq!(found.also_ends, [second.port]);
        assert_eq!(other.also_ends, [first.port]);
        assert_eq!((found.ask_first, other.ask_first), (ask_first, ask_first));

        assert_eq!(bench.stop_own(&found.id, own_turn("a")).await, own);
        if own.is_err() {
            assert!(runs(first.pid) && runs(second.pid), "{before}");
            if ask_first {
                let refused = bench.click(&found.id, false).await;
                assert_eq!(refused, Err("ask_first".to_string()));
                assert!(runs(first.pid) && runs(second.pid));
            }
            let stopped = bench.click(&found.id, ask_first).await;
            assert_eq!(stopped, Ok(StopState::Stopped));
        }
        assert!(!runs(first.pid) && !runs(second.pid), "{before}");
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
}

/// A server's group can have something that listens on nothing.
#[tokio::test]
async fn an_agent_doesnt_end_what_others_have_in_its_servers_group() {
    let bench = Bench::new().await;
    let not_this_chat = || Err("not_this_chat".to_string());
    for (before, ask_first, own) in [
        ("", false, Ok(StopState::Stopped)),
        ("export III_STARTED_FROM_SESSION=b;", true, not_this_chat()),
        (
            "unset III_STARTED_FROM_SESSION III_SESSION_ID;",
            false,
            not_this_chat(),
        ),
    ] {
        let (report, beside) = (bench.report(), bench.report());
        // The other one says its number once it is what it stays.
        let script = format!(
            r#"({before} exec sh -c 'echo $$ > "$BESIDE.half"; mv "$BESIDE.half" "$BESIDE"; while :; do sleep 1; done') & exec "$0" "$@""#
        );
        let env = json!({ LISTEN: "127.0.0.1:0", REPORT: report, "BESIDE": beside });
        let job = bench.shell_job(&script, env).await;
        let server = running(&written(&report).await);
        let beside: u32 = written(&beside).await.trim().parse().unwrap();

        let found = bench.at(server.port).await.unwrap();
        let by_agent = bench.stop_own(&found.id, own_turn("a")).await;
        let still = (runs(server.pid), runs(beside));
        let unasked = match &own {
            Ok(_) => None,
            Err(_) => Some(bench.click(&found.id, false).await),
        };
        let asked = match ask_first {
            true => Some(bench.click(&found.id, true).await),
            false => None,
        };
        let left = runs(server.pid) || runs(beside);
        for pid in [server.pid, beside].into_iter().filter(|pid| runs(*pid)) {
            end_now(pid);
        }
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);

        assert_eq!(found.session_id.as_deref(), Some("a"), "{before}");
        assert_eq!(found.ask_first, ask_first, "{before}");
        assert_eq!(by_agent, own, "{before}");
        let stays = own.is_err();
        assert_eq!(still, (stays, stays), "{before}");
        let expected = match ask_first {
            true => Err("ask_first".to_string()),
            false => Ok(StopState::Stopped),
        };
        assert_eq!(unasked, stays.then_some(expected), "{before}");
        assert_eq!(asked, ask_first.then_some(Ok(StopState::Stopped)));
        assert!(!left, "{before}");
    }
}

/// A page starts a project's script for a person: it is shown with the chat, and
/// isn't the chat's own. A chat that makes the call itself is believed first.
#[tokio::test]
async fn a_page_says_which_chat_it_starts_a_command_for() {
    let bench = Bench::new().await;
    for (who, chat, from, owner) in [
        (
            json!({ "started_for": " a " }),
            Some("a"),
            Some(StartedBy::Script),
            None,
        ),
        (
            json!({ "started_for": "b", "session_id": "a" }),
            Some("a"),
            Some(StartedBy::Agent),
            Some("a"),
        ),
        (json!({ "started_for": " " }), None, None, None),
    ] {
        let (job, server) = bench.job_of(who.clone(), "127.0.0.1:0", &[]).await;
        let server = bench.at(running(&server).port).await.unwrap();
        let running = jobs::running_on_host().await;
        let running = running.iter().find(|it| it.id == job).unwrap();
        let stopped = bench.click(&server.id, true).await;
        let record = finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
        // Also a job nobody owns, whose task hears of no stop.
        assert_eq!(record.status, JobStatus::Killed, "{who}");
        assert_eq!(record.stopped_by, Some(StoppedBy::User), "{who}");
        assert_eq!(server.session_id.as_deref(), chat, "{who}");
        assert_eq!(server.from, from, "{who}");
        assert_eq!(server.job_id.as_deref(), Some(job.as_str()), "{who}");
        assert_eq!(running.session_id.as_deref(), owner, "{who}");
        let by_page = chat.filter(|_| owner.is_none());
        assert_eq!(running.origin.started_for.as_deref(), by_page, "{who}");
        assert_eq!(stopped, Ok(StopState::Stopped), "{who}");
    }
}

/// An agent may observe, and the event is the same for everybody.
#[tokio::test]
async fn no_event_says_which_chat_a_server_belongs_to() {
    const CHAT: &str = "chat-that-stays-unnamed";
    let bench = Bench::new().await;
    let (first_job, first) = bench.job(CHAT, "127.0.0.1:0", &[]).await;
    bench.servers.observe_for_test(true);
    bench.servers.send_current("page", false).await;
    bench.servers.send_current("other", true).await;
    let at_first = bench.servers.sent().len();
    let (second_job, second) = bench.job(CHAT, "127.0.0.1:0", &[]).await;
    assert!(bench.servers.look().await);

    let events = bench.servers.sent();
    let (current, later) = events.split_at(at_first);
    assert_eq!(current.len(), 2);
    assert!(!later.is_empty(), "a new server is a change");
    let has = |events: &[(Value, ServersAnswer)], report: &str| {
        let port = running(report).port;
        events.iter().all(|(_, answer)| {
            // Still there, also without `all`: the chat decides that inside.
            let mut servers = answer.servers.iter();
            servers.any(|it| it.port == port && it.from == Some(StartedBy::Agent))
        })
    };
    assert!(has(current, &first) && has(later, &first) && has(later, &second));
    let text = serde_json::to_string(&events).unwrap();
    for hidden in [CHAT, &first_job, &second_job, "session_id", "job_id"] {
        assert!(!text.contains(hidden), "{hidden} is in an event");
    }
    // Who may know it asks.
    let listed = bench.at(running(&first).port).await.unwrap();
    assert_eq!(listed.session_id.as_deref(), Some(CHAT));

    for (job, server) in [(first_job, first), (second_job, second)] {
        let id = bench.at(running(&server).port).await.unwrap().id;
        assert_eq!(bench.click(&id, false).await, Ok(StopState::Stopped));
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
}

/// A server that doesn't listen to SIGTERM is ended after three seconds, by the
/// job's task, which leaves it half a second in a test.
#[tokio::test]
async fn one_that_doesnt_want_to_end_is_ended() {
    let bench = Bench::new().await;
    let (job, server) = bench.job("a", "127.0.0.1:0", &[STAYS]).await;
    let server = running(&server);
    let id = bench.at(server.port).await.unwrap().id;
    let started = std::time::Instant::now();
    assert_eq!(bench.click(&id, false).await, Ok(StopState::Stopped));
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert!(!runs(server.pid));
    assert_eq!(finished(&job).await.stopped_by, Some(StoppedBy::User));
    jobs::JOBS.map.lock().await.remove(&job);
}

/// One that starts another in its place when it is asked to end, and goes: the
/// port is still taken, so it isn't stopped before that one has ended too.
#[tokio::test]
async fn one_that_replaces_itself_is_ended_with_its_replacement() {
    let bench = Bench::new().await;
    let report = bench.report();
    let job = bench
        .shell_job(
            r#"exec "$0" "$@""#,
            json!({ LISTEN: "127.0.0.1:0", REPORT: report, REPLACES_ITSELF: "1" }),
        )
        .await;
    let server = running(&written(&report).await);
    let id = bench.at(server.port).await.unwrap().id;
    let stopped = bench.click(&id, false).await;
    let next = written(Path::new(&farewell(&report.to_string_lossy()))).await;
    let next: u32 = next.parse().unwrap();
    let still = runs(next);
    if still {
        end_now(next);
    }
    let record = finished(&job).await;
    jobs::JOBS.map.lock().await.remove(&job);

    assert_ne!(next, 0, "it left one in its place");
    assert_eq!(stopped, Ok(StopState::Stopped));
    assert!(!still, "the replacement still has the port");
    assert_eq!(record.stopped_by, Some(StoppedBy::User));
}

/// A job's command has ended, its output is still collected, and its number is
/// another program's by now.
#[tokio::test]
async fn a_server_that_got_a_jobs_number_is_not_the_jobs() {
    let bench = Bench::new().await;
    let (mut hand, report) = by_hand(&bench, true);
    let server = running(&written(&report).await);
    let start = iii_processes::start_token(server.pid).unwrap();
    let job = "job-whose-number-was-given-away";
    let owner = Owner {
        session_id: "a".to_string(),
        ..Owner::default()
    };
    let owned = Background::new(owner, job, true, jobs::now_ms(), &["sh".to_string()]);
    let handle = jobs::JobHandle {
        record: jobs::JobRecord {
            id: job.to_string(),
            argv: vec!["sh".to_string()],
            started_at_ms: jobs::now_ms(),
            finished_at_ms: None,
            status: JobStatus::Running,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            stopped_by: None,
        },
        finalized: false,
        child: None,
        host_pid: Some(server.pid),
        background: Some(owned),
        origin: jobs::Origin {
            start: Some(start - 1),
            started_for: None,
        },
    };
    let reserved = jobs::try_reserve_and_insert(handle, usize::MAX).await;

    let found = bench.at(server.port).await.unwrap();
    // One who read the list before still names the job.
    let credited = jobs::running_in_group(job, server.pid).await.is_some();
    let stopped = bench.click(&found.id, true).await;
    if runs(server.pid) {
        end_now(server.pid);
    }
    hand.wait().unwrap();
    let handle = jobs::JOBS.map.lock().await.remove(job).unwrap();
    drop(reserved);

    assert_eq!(found.job_id, None);
    assert!(!credited);
    assert_eq!(stopped, Ok(StopState::Stopped));
    assert_eq!(handle.lock().await.record.stopped_by, None);
}

/// The first answer to a new observer, and a change: both wait for a round in
/// which they can be sent, and what is shown moves on meanwhile.
#[tokio::test]
async fn an_answer_that_couldnt_be_sent_is_sent_later() {
    let bench = Bench::new().await;
    let servers = &bench.servers;
    let (first_job, first) = bench.job("a", "127.0.0.1:0", &[]).await;
    let (second_job, second) = bench.job("a", "127.0.0.1:0", &[]).await;
    let (first, second) = (running(&first), running(&second));
    // What the observer `page` got last, which of the two is in it.
    let has = || {
        let of_page = [json!({ "for_observer": "page" }), json!({ "all": false })];
        let sent = servers.sent();
        let mut calls = sent.iter().rev();
        let (_, answer) = calls.find(|(metadata, _)| of_page.contains(metadata))?;
        let at = |port: u16| answer.servers.iter().any(|it| it.port == port);
        Some((at(first.port), at(second.port)))
    };

    servers.observe_for_test(true);
    servers.cant_send_for_test(true);
    servers.send_current("page", false).await;
    let nothing_yet = has();
    servers.cant_send_for_test(false);
    servers.look().await;
    let at_first = has();

    servers.cant_send_for_test(true);
    end_now(first.pid);
    until("the first one has ended", || !runs(first.pid)).await;
    // Missing twice, and nobody could be told.
    servers.look().await;
    servers.look().await;
    let untold = has();
    servers.cant_send_for_test(false);
    servers.look().await;
    let in_the_end = has();

    end_now(second.pid);
    for job in [first_job, second_job] {
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
    assert_eq!(nothing_yet, None);
    assert_eq!(at_first, Some((true, true)));
    assert_eq!(untold, Some((true, true)));
    assert_eq!(in_the_end, Some((false, true)));
}

/// Somebody who came in between may have got the change by itself.
#[tokio::test]
async fn after_a_failed_answer_the_one_before_it_is_sent_again() {
    let bench = Bench::new().await;
    let servers = &bench.servers;
    let (stays_job, stays) = bench.job("a", "127.0.0.1:0", &[]).await;
    let stays = running(&stays);
    // Every answer sent to all. This machine may have servers of other chats, so
    // their number says nothing.
    let for_all = || -> Vec<Vec<Server>> {
        let sent = servers.sent().into_iter();
        let calls = sent.filter(|(to, _)| *to == json!({ "all": false }));
        calls.map(|(_, answer)| answer.servers).collect()
    };
    let last_has = |calls: &[Vec<Server>], port: u16| {
        let last = calls.last().expect("an answer was sent");
        last.iter().any(|it| it.port == port)
    };
    servers.observe_for_test(true);
    servers.look().await;
    let before = for_all();

    servers.cant_send_for_test(true);
    let (goes_job, goes) = bench.job("a", "127.0.0.1:0", &[]).await;
    let goes = running(&goes);
    servers.look().await;
    end_now(goes.pid);
    until("the other one has ended", || !runs(goes.pid)).await;
    // Missing twice: now it is as it was.
    servers.look().await;
    servers.look().await;
    servers.cant_send_for_test(false);
    servers.look().await;
    let after = for_all();
    servers.look().await;
    let once = for_all();

    end_now(stays.pid);
    for job in [stays_job, goes_job] {
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
    assert!(last_has(&before, stays.port));
    assert!(after.len() > before.len(), "it is sent again");
    assert!(last_has(&after, stays.port) && !last_has(&after, goes.port));
    // Once: whatever came after it says something else.
    let mut later = once[after.len() - 1..].windows(2);
    assert!(later.all(|two| two[0] != two[1]));
}

/// The mark that names the chat counts in the harness's own call, and in no other.
#[tokio::test]
async fn only_the_harness_says_whose_turn_it_is() {
    let bench = Bench::new().await;
    let (job, server) = bench.job("a", "127.0.0.1:0", &[]).await;
    let server = running(&server);
    let id = bench.at(server.port).await.unwrap().id;
    let mut refused = Vec::new();
    for (who, by) in [
        ("another worker", caller(Some("decoy"), Some("decoy"))),
        // Its name in another namespace, or one that has left.
        ("the name alone", caller(Some("decoy"), Some("harness"))),
        ("nobody there", caller(Some("gone"), Some("gone"))),
        ("without a connection", caller(None, Some("harness"))),
        ("without a name", caller(Some("harness"), None)),
        ("an engine that doesn't say", None),
        ("no answer", caller(Some("harness"), Some("slow"))),
    ] {
        let call = iii_sdk::InvocationCtx {
            caller: by,
            ..call_with(own_turn("a"), None)
        };
        refused.push((who, bench.stop_own_in(&id, call).await));
    }
    let observed = iii_sdk::InvocationCtx {
        activation: Some(Activation {
            observer_id: "observer".to_string(),
            activation_id: None,
        }),
        ..call_with(own_turn("a"), None)
    };
    refused.push(("an observer", bench.stop_own_in(&id, observed).await));
    let still = runs(server.pid);
    let stopped = bench.stop_own(&id, own_turn("a")).await;
    if runs(server.pid) {
        end_now(server.pid);
    }
    finished(&job).await;
    jobs::JOBS.map.lock().await.remove(&job);

    for (who, result) in refused {
        let code = match who {
            "no answer" => "caller_unknown",
            _ => "no_chat",
        };
        assert_eq!(result, Err(code.to_string()), "{who}");
    }
    assert!(still);
    assert_eq!(stopped, Ok(StopState::Stopped));
}

/// Which chat an agent calls from is the harness's word, in the metadata of
/// the call. Every refusal leaves the server running.
#[tokio::test]
async fn an_agent_stops_what_its_own_chat_started_and_nothing_else() {
    let bench = Bench::new().await;
    let (job_a, a) = bench.job("a", "127.0.0.1:0", &[]).await;
    let (job_b, b) = bench.job("b", "127.0.0.1:0", &[]).await;
    let (a, b) = (running(&a), running(&b));
    let (mut hand, report) = by_hand(&bench, true);
    let hand_made = running(&written(&report).await);

    let own = bench.at(a.port).await.unwrap().id;
    let other = bench.at(b.port).await.unwrap().id;
    let unmarked = bench.at(hand_made.port).await.unwrap().id;
    // A call for the chat, but not its agent's own; and an agent's of no chat.
    for metadata in [
        None,
        Some(json!({ "__harness_session": "a" })),
        Some(json!({ "__harness_session": "a", "__harness_agent_call": "true" })),
        Some(json!({ "__harness_agent_call": true })),
        Some(json!({ "__harness_session": "", "__harness_agent_call": true })),
    ] {
        let refused = bench.stop_own(&own, metadata).await;
        assert_eq!(refused, Err("no_chat".to_string()));
    }
    for id in [&other, &unmarked] {
        let refused = bench.stop_own(id, own_turn("a")).await;
        assert_eq!(refused, Err("not_this_chat".to_string()));
    }

    // The person's function is closed to a call that comes from a chat, also
    // where an older harness lets it through.
    let scoped = json!({ "id": own, "asked": true,
        "fs_scope": { "root": "/", "grants": [], "boundary": "workspace" } });
    let refused = bench.servers.stop(serde_json::from_value(scoped).unwrap());
    assert_eq!(refused.await.unwrap_err().code, "not_for_agents");
    let refused = iii_sdk::scope(
        call_with(Some(json!({ "__harness_session": "a" })), None),
        bench.click(&own, true),
    );
    assert_eq!(refused.await, Err("not_for_agents".to_string()));
    for pid in [a.pid, b.pid, hand_made.pid] {
        assert!(runs(pid));
    }

    assert_eq!(
        bench.stop_own(&own, own_turn("a")).await,
        Ok(StopState::Stopped)
    );
    assert_eq!(bench.click(&other, false).await, Ok(StopState::Stopped));
    end_now(hand_made.pid);
    hand.wait().unwrap();
    for job in [job_a, job_b] {
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
}

#[tokio::test]
async fn one_started_outside_iii_is_stopped_only_after_a_question() {
    let bench = Bench::new().await;
    let (mut hand, report) = by_hand(&bench, true);
    let server = running(&written(&report).await);
    let of_chats = bench.listed(false).await;
    assert!(of_chats.iter().all(|it| it.port != server.port));
    let found = bench.at(server.port).await.unwrap();
    assert!(found.can_stop && found.ask_first);
    assert_eq!((&found.session_id, found.from), (&None, None));

    let refused = bench.click(&found.id, false).await;
    assert_eq!(refused, Err("ask_first".to_string()));
    assert!(runs(server.pid));
    assert_eq!(bench.click(&found.id, true).await, Ok(StopState::Stopped));
    assert!(!runs(server.pid));
    hand.wait().unwrap();
}

/// This test's own group stands for iii's: a signal to it would end them both.
#[tokio::test]
async fn one_in_a_group_with_iii_is_left_alone() {
    let bench = Bench::new().await;
    let (mut hand, report) = by_hand(&bench, false);
    let server = running(&written(&report).await);
    let found = bench.at(server.port).await.unwrap();
    let refused = bench.click(&found.id, true).await;
    let still = runs(server.pid);
    end_now(server.pid);
    hand.wait().unwrap();
    assert!(!found.can_stop && !found.ask_first);
    assert!(found.why_not.unwrap().contains("iii"));
    assert_eq!(refused, Err("cannot_stop".to_string()));
    assert!(still);
}

/// The program that had this number before is not this one.
#[tokio::test]
async fn an_older_program_with_the_same_number_is_gone() {
    let bench = Bench::new().await;
    let (job, server) = bench.job("a", "127.0.0.1:0", &[]).await;
    let server = running(&server);
    let start = iii_processes::start_token(server.pid).unwrap();
    let id = bench.at(server.port).await.unwrap().id;
    assert_eq!(id, rows::server_id(server.pid, start, server.port));
    let older = rows::server_id(server.pid, start - 1, server.port);
    assert_eq!(bench.click(&older, true).await, Ok(StopState::Gone));
    assert!(runs(server.pid));
    assert_eq!(bench.click(&id, false).await, Ok(StopState::Stopped));
    finished(&job).await;
    jobs::JOBS.map.lock().await.remove(&job);
}

/// Two on one port, on two addresses: Stop takes the right one.
#[tokio::test]
async fn two_servers_share_a_port_on_two_addresses() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("[skip] this machine has no IPv6");
        return;
    }
    let bench = Bench::new().await;
    let (job_a, a) = bench.job("a", "127.0.0.1:0", &[]).await;
    let a = running(&a);
    let (job_b, b) = bench.job("b", &format!("[::1]:{}", a.port), &[]).await;
    let b = running(&b);
    let mut both = bench.listed(false).await;
    both.retain(|it| it.port == a.port);
    assert_eq!(both.len(), 2, "{both:?}");
    let of_b = both
        .iter()
        .find(|it| it.session_id.as_deref() == Some("b"))
        .unwrap();
    assert_eq!(of_b.host, "::1");
    assert_eq!(bench.click(&of_b.id, false).await, Ok(StopState::Stopped));
    assert!(runs(a.pid) && !runs(b.pid));
    let left = bench.at(a.port).await.unwrap();
    assert_eq!(bench.click(&left.id, false).await, Ok(StopState::Stopped));
    for job in [job_a, job_b] {
        finished(&job).await;
        jobs::JOBS.map.lock().await.remove(&job);
    }
}

#[test]
fn the_answer_on_the_wire() {
    let server = Server {
        id: "1-2-5173".into(),
        port: 5173,
        host: "127.0.0.1".into(),
        url: "http://localhost:5173".into(),
        name: Some("vite".into()),
        folder: None,
        started_at_ms: None,
        session_id: None,
        from: None,
        job_id: None,
        group: None,
        can_stop: true,
        also_ends: Vec::new(),
        ask_first: false,
        why_not: None,
    };
    let short = json!({ "id": "1-2-5173", "port": 5173, "host": "127.0.0.1",
        "url": "http://localhost:5173", "name": "vite", "can_stop": true });
    assert_eq!(serde_json::to_value(&server).unwrap(), short);
    let full = Server {
        from: Some(StartedBy::Script),
        also_ends: vec![5174],
        ask_first: true,
        ..server
    };
    let value = serde_json::to_value(&full).unwrap();
    assert_eq!(
        (&value["from"], &value["ask_first"]),
        (&json!("script"), &json!(true))
    );
    assert_eq!(value["also_ends"], json!([5174]));
    assert_eq!(serde_json::from_value::<Server>(value).unwrap(), full);
    // What the harness adds is no input of a caller's.
    let schema = serde_json::to_value(schemars::schema_for!(StopRequest)).unwrap();
    assert!(schema["properties"].get("fs_scope").is_none());
    assert!(serde_json::from_value::<ListRequest>(json!({ "_caller_worker_id": "w" })).is_ok());
}
