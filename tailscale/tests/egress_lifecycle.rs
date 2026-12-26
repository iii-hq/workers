//! The worker binary's own end: started against the stand-in engine over its WebSocket, with
//! one egress route whose `tailscaled` is the stand-in daemon (`tests/egress_fakes`). A worker
//! sent SIGTERM (to its process alone, as a supervisor without process groups would) stops its
//! route's daemon before it exits, within [`BOUND`] whatever it was doing; on Linux, a worker
//! killed outright takes its daemon with it.
//!
//! Every process a test started (the worker, its daemons, the CLI calls they make) is in the
//! worker's process group or names the test's own folder as a daemon's `--statedir=` or a CLI
//! call's `--socket=`, and is killed when the test ends, passed or failed.
//!
//! Unix only: it is about Unix signals, and its stand-ins are scripts.

#![cfg(unix)]

mod daemon_gone;
mod stand_in;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use stand_in::route_port;
use tailscale::config::WorkerConfig;
use tailscale::egress::config::RouteConfig;

fn fakes() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/egress_fakes")
}

/// How long a worker sent SIGTERM may take to exit: its own bound ([`tailscale::STOP_BOUND`]),
/// and room for a loaded machine.
const BOUND: Duration = tailscale::STOP_BOUND.saturating_add(Duration::from_secs(2));

/// A running worker binary, its state folder, and its route's.
struct Worker {
    child: Child,
    /// The worker's process group, its own: its pid when it was started.
    group: libc::pid_t,
    root: PathBuf,
    dir: PathBuf,
    route_port: u16,
}

impl Worker {
    /// What the worker has logged so far.
    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("worker.log")).unwrap_or_default()
    }
}

/// How the worker, and through it its stand-ins, are started.
#[derive(Default)]
struct Knobs {
    /// Passed to the worker, and from it to the stand-in daemon and CLI it starts.
    env: Vec<(&'static str, &'static str)>,
    /// Started with SIGHUP ignored, as `nohup` starts a program; else with SIGHUP at its default,
    /// whatever the test was started with.
    ignore_hangup: bool,
    /// Started with SIGCHLD ignored, which has the kernel reap its children unless it takes
    /// SIGCHLD back.
    ignore_child: bool,
    /// A second route, `office`, on this port, beside `home`.
    office: Option<u16>,
    /// The `office` route's pidfile is a FIFO: the first pass's read of it, once `home` runs, never
    /// returns, as a read from a hung filesystem would not.
    office_stuck: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        // A failed test leaves nothing it started behind: not the worker's process group (its
        // own, made for it, which outlives the worker while anything is left in it), and not a
        // process that names this test's folder as a daemon's or a CLI call's (every route's
        // daemon and CLI call, in whatever group), which names this test process and this test
        // alone.
        if self.group > 0 {
            // SAFETY: killpg(2) on the group made for the worker; ESRCH once it is empty.
            unsafe { libc::killpg(self.group, libc::SIGKILL) };
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        for pid in started_in(&self.root) {
            // SAFETY: kill(2) on a positive pid, never this process, that names this test's
            // folder as a daemon's or a CLI call's.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The processes, other than this one, with a `--statedir=` or `--socket=` argument that is
/// `root` or inside it: a route's daemon, and a CLI call (and the stand-in CLI's own wait) on its
/// socket. A process that only mentions the folder (a `tail` of its log) is not one.
fn started_in(root: &Path) -> Vec<libc::pid_t> {
    let root = root.display().to_string();
    let inside = format!("{root}/");
    let names = |arg: &str| {
        ["--statedir=", "--socket="].iter().any(|flag| {
            arg.strip_prefix(flag)
                .is_some_and(|value| value == root || value.starts_with(&inside))
        })
    };
    let own = std::process::id() as libc::pid_t;
    let mut found = Vec::new();
    #[cfg(target_os = "linux")]
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        let Ok(bytes) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if bytes
            .split(|b| *b == 0)
            .any(|arg| names(&String::from_utf8_lossy(arg)))
        {
            found.push(pid);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // `ps` joins the arguments with spaces; the test's folder has none in its name. Run
        // from a Drop, which must not panic: a `ps` that fails is only said.
        let out = match Command::new("/bin/ps")
            .args(["-ax", "-o", "pid=,command="])
            .output()
        {
            Ok(out) => out,
            Err(error) => {
                eprintln!("could not list the processes the test started: {error}");
                return found;
            }
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let (pid, command) = line.trim_start().split_once(' ').unwrap_or((line, ""));
            if let Ok(pid) = pid.parse::<libc::pid_t>()
                && command.split(' ').any(names)
            {
                found.push(pid);
            }
        }
    }
    found.retain(|pid| *pid > 0 && *pid != own);
    found
}

/// Starts the worker binary against a stand-in engine with route `home`, and waits until the
/// route's daemon runs and has written down its arguments.
async fn worker(name: &str) -> (Worker, u32) {
    worker_with(name, Knobs::default()).await
}

async fn worker_with(name: &str, knobs: Knobs) -> (Worker, u32) {
    let worker = launch(name, knobs).await;
    let pid = until("the route's daemon started", || {
        daemon_gone::pid(&worker.dir)
            .filter(|pid| worker.dir.join("tailscaled.args").exists() && daemon_gone::alive(*pid))
    })
    .await;
    (worker, pid)
}

/// Waits up to twenty seconds for `ready` to give something.
async fn until<T>(what: &str, ready: impl Fn() -> Option<T>) -> T {
    let limit = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(Instant::now() < limit, "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The `office` route's pidfile, which [`Knobs::office_stuck`] makes a FIFO.
fn stuck_file(root: &Path) -> std::ffi::CString {
    let file = root.join("r/office/tailscaled.pid");
    std::ffi::CString::new(file.to_str().unwrap()).unwrap()
}

/// Starts the worker binary against a stand-in engine with route `home`.
async fn launch(name: &str, knobs: Knobs) -> Worker {
    let root = std::env::temp_dir().join(format!("ts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home-dir")).unwrap();
    let route_port = route_port();
    let mut config = WorkerConfig {
        tailscale_binary: fakes().join("tailscale").display().to_string(),
        ..WorkerConfig::default()
    };
    config.egress.tailscaled_binary = fakes().join("tailscaled").display().to_string();
    config.egress.state_dir = root.join("r").display().to_string();
    config.egress.routes.insert(
        "home".into(),
        RouteConfig {
            exit_nodes: vec!["home".into()],
            socks5_port: route_port,
            auth_key: "secret://HOME_EGRESS_KEY".into(),
            ..RouteConfig::default()
        },
    );
    if knobs.office_stuck {
        let dir = root.join("r").join("office");
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: mkfifo(3) on a path the test owns.
        assert_eq!(
            unsafe { libc::mkfifo(stuck_file(&root).as_ptr(), 0o600) },
            0
        );
    }
    if let Some(port) = knobs.office {
        config.egress.routes.insert(
            "office".into(),
            RouteConfig {
                exit_nodes: vec!["office".into()],
                socks5_port: port,
                auth_key: "secret://HOME_EGRESS_KEY".into(),
                ..RouteConfig::default()
            },
        );
    }
    config.validate().unwrap();
    let engine: stand_in::Shared = Arc::new(Mutex::new(stand_in::Engine {
        config: Some(config.to_json()),
        ..stand_in::Engine::default()
    }));
    engine.lock().unwrap().secrets.insert(
        "HOME_EGRESS_KEY".into(),
        ("tskey-auth-home-SECRET".into(), vec!["tailscale".into()]),
    );
    let url = stand_in::socket::serve(engine).await;
    let log = std::fs::File::create(root.join("worker.log")).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tailscale"));
    command
        .arg("--url")
        .arg(&url)
        .env("III_COMPOSE_DIR", &root)
        .env("HOME", root.join("home-dir"))
        .env("RUST_LOG", "warn,tailscale=info")
        .env("NO_COLOR", "1")
        .envs(knobs.env)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    use std::os::unix::process::CommandExt;
    // A group of its own, which the test kills whole once it is done with it.
    command.process_group(0);
    let (hangup, child_exit) = (
        if knobs.ignore_hangup {
            libc::SIG_IGN
        } else {
            libc::SIG_DFL
        },
        if knobs.ignore_child {
            libc::SIG_IGN
        } else {
            libc::SIG_DFL
        },
    );
    // SAFETY: signal(2) is async-signal-safe, and the hook calls nothing else.
    unsafe {
        command.pre_exec(move || {
            libc::signal(libc::SIGHUP, hangup);
            libc::signal(libc::SIGCHLD, child_exit);
            Ok(())
        });
    }
    let child = command.spawn().unwrap();
    let group = child.id() as libc::pid_t;
    let dir = root.join("r").join("home");
    Worker {
        child,
        group,
        root,
        dir,
        route_port,
    }
}

/// Waits up to `limit` for the worker to exit.
async fn exits_within(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

fn signal(child: &Child, signal: libc::c_int) {
    // SAFETY: kill(2) on the worker's own pid (never a group), which the test has not reaped.
    assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, signal) }, 0);
}

fn assert_daemon_ports_free(dir: &Path, route_port: u16) {
    for port in daemon_gone::ports(dir) {
        daemon_gone::assert_free(port);
    }
    daemon_gone::assert_free(route_port);
}

#[tokio::test]
async fn a_worker_sent_sigterm_stops_its_route_daemon_before_it_exits() {
    let (mut worker, pid) = worker("sigterm").await;

    signal(&worker.child, libc::SIGTERM);
    let status = exits_within(&mut worker.child, Duration::from_secs(15))
        .await
        .expect("the worker exits");
    assert!(status.success(), "the worker exits cleanly: {status}");

    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the route's daemon {pid} outlived the worker"
    );
    assert!(
        !worker.dir.join("tailscaled.pid").exists(),
        "the worker stopped the daemon itself and removed its pidfile"
    );
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_worker_killed_outright_takes_its_route_daemon_with_it() {
    let (mut worker, pid) = worker("sigkill").await;

    signal(&worker.child, libc::SIGKILL);
    exits_within(&mut worker.child, Duration::from_secs(5))
        .await
        .expect("the worker is killed");

    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(2)).await,
        "the route's daemon {pid} outlived the killed worker"
    );
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

/// Sends SIGTERM and waits for the worker to exit within [`BOUND`]; returns how it exited and how
/// long that took.
async fn stopped(worker: &mut Worker) -> (std::process::ExitStatus, Duration) {
    let sent = Instant::now();
    signal(&worker.child, libc::SIGTERM);
    let status = exits_within(&mut worker.child, BOUND)
        .await
        .unwrap_or_else(|| {
            panic!(
                "the worker did not exit within {BOUND:?} of SIGTERM:\n{}",
                worker.log()
            )
        });
    (status, sent.elapsed())
}

#[tokio::test]
async fn a_shutdown_while_a_pass_starts_the_daemon_stops_it_before_it_comes_up() {
    // The daemon takes ten seconds to come up; the pass that started it is still under way.
    let mut worker = launch(
        "starting",
        Knobs {
            env: vec![("FAKE_TAILSCALED_START_DELAY", "10")],
            ..Knobs::default()
        },
    )
    .await;
    let pid = until("the route's daemon was started", || {
        daemon_gone::pid(&worker.dir).filter(|pid| daemon_gone::alive(*pid))
    })
    .await;
    assert!(!worker.dir.join("tailscaled.args").exists(), "not up yet");

    let (status, _) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the daemon {pid} the pass was starting outlived the worker"
    );
    assert!(!worker.dir.join("tailscaled.pid").exists());
    assert!(
        !worker.dir.join("tailscaled.args").exists(),
        "the daemon never came up"
    );
    daemon_gone::assert_free(worker.route_port);
}

#[tokio::test]
async fn a_shutdown_while_a_pass_waits_on_a_slow_cli_call_ends_within_the_bound() {
    // Every `status` takes thirty seconds, longer than a supervisor waits.
    let (mut worker, pid) = worker_with(
        "slow-cli",
        Knobs {
            env: vec![("FAKE_TAILSCALE_SLOW", "status:30")],
            ..Knobs::default()
        },
    )
    .await;
    until("a pass is waiting on the CLI", || {
        worker.dir.join("status.waiting").exists().then_some(())
    })
    .await;

    let (status, _) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the route's daemon {pid} outlived the worker"
    );
    assert!(!worker.dir.join("tailscaled.pid").exists());
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[tokio::test]
async fn route_daemons_that_ignore_sigterm_are_killed_and_reaped_within_the_bound() {
    // Two routes whose daemons both ignore SIGTERM: they share one grace, not one each.
    let office_port = route_port();
    let (mut worker, pid) = worker_with(
        "ignores-term",
        Knobs {
            env: vec![("FAKE_TAILSCALED_IGNORE_TERM", "1")],
            office: Some(office_port),
            ..Knobs::default()
        },
    )
    .await;
    let office = worker.root.join("r").join("office");
    let office_pid = until("the office route's daemon started", || {
        daemon_gone::pid(&office)
            .filter(|pid| office.join("tailscaled.args").exists() && daemon_gone::alive(*pid))
    })
    .await;

    let (status, took) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    let log = worker.log();
    assert!(
        took >= tailscale::egress::DAEMON_GRACE,
        "the daemons had their grace before they were killed: {took:?}"
    );
    assert!(
        took < tailscale::egress::DAEMON_GRACE * 2,
        "one grace for both daemons, not one after the other: {took:?}"
    );
    assert_eq!(
        log.matches("a route daemon ignored SIGTERM; killing it")
            .count(),
        2,
        "{log}"
    );
    assert!(
        !log.contains("was not reaped in time"),
        "the worker reaped them: {log}"
    );
    assert!(log.contains("egress routes stopped"), "{log}");
    for (pid, dir, port) in [
        (pid, &worker.dir, worker.route_port),
        (office_pid, &office, office_port),
    ] {
        assert!(
            daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
            "the route's daemon {pid} outlived the worker"
        );
        assert!(!dir.join("tailscaled.pid").exists());
        assert_daemon_ports_free(dir, port);
    }
}

/// Sends `first`, then `second` once the worker is stopping, while a daemon that ignores
/// SIGTERM holds the orderly stop; the worker must end at once with `code`, its daemon killed.
async fn a_second_signal_ends_the_worker_at_once(
    name: &str,
    first: libc::c_int,
    second: libc::c_int,
    code: i32,
) {
    // Without a parent-death signal (a debug build's test switch), so on Linux too only the
    // worker's own kill of its listed daemons can end a daemon that ignores SIGTERM.
    let (mut worker, pid) = worker_with(
        name,
        Knobs {
            env: vec![
                ("FAKE_TAILSCALED_IGNORE_TERM", "1"),
                ("III_TAILSCALE_TEST_NO_PDEATHSIG", "1"),
            ],
            ..Knobs::default()
        },
    )
    .await;
    signal(&worker.child, first);
    until("the worker began to shut down", || {
        worker
            .log()
            .contains("tailscale worker shutting down")
            .then_some(())
    })
    .await;
    let sent = Instant::now();
    signal(&worker.child, second);
    let status = exits_within(&mut worker.child, Duration::from_secs(2))
        .await
        .expect("the worker exits at once");
    assert!(sent.elapsed() < Duration::from_secs(2));
    assert_eq!(status.code(), Some(code), "{status}");
    let log = worker.log();
    assert!(
        log.contains("a second stop signal: killing the route daemons and exiting now"),
        "{log}"
    );
    assert!(
        log.contains(&format!("killed route daemon {pid} on the way out")),
        "the worker killed its daemon {pid} itself: {log}"
    );
    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the route's daemon {pid}, which ignores SIGTERM, outlived the worker"
    );
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[tokio::test]
async fn a_second_sigterm_during_shutdown_ends_the_worker_at_once() {
    a_second_signal_ends_the_worker_at_once("second-term", libc::SIGTERM, libc::SIGTERM, 143).await;
}

#[tokio::test]
async fn a_second_sigint_during_shutdown_ends_the_worker_at_once_with_130() {
    a_second_signal_ends_the_worker_at_once("second-int", libc::SIGINT, libc::SIGINT, 130).await;
}

#[tokio::test]
async fn sigint_stops_the_worker_in_order() {
    let (mut worker, pid) = worker("sigint").await;
    signal(&worker.child, libc::SIGINT);
    let status = exits_within(&mut worker.child, BOUND)
        .await
        .expect("the worker exits");
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(
        worker.log().contains("signal=\"SIGINT\""),
        "{}",
        worker.log()
    );
    assert!(daemon_gone::gone_within(pid, Duration::from_secs(1)).await);
    assert!(!worker.dir.join("tailscaled.pid").exists());
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[tokio::test]
async fn a_worker_started_with_sigchld_ignored_still_reaps_and_stops_its_daemons() {
    // Ignored SIGCHLD would have the kernel reap the daemons; the worker takes it back first.
    // The daemon ignores SIGTERM, so it is killed and reaped by the worker, by its pid.
    let (mut worker, pid) = worker_with(
        "sigchld-ignored",
        Knobs {
            env: vec![("FAKE_TAILSCALED_IGNORE_TERM", "1")],
            ignore_child: true,
            ..Knobs::default()
        },
    )
    .await;
    let (status, _) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    let log = worker.log();
    assert!(
        log.contains("a route daemon ignored SIGTERM; killing it"),
        "{log}"
    );
    assert!(
        !log.contains("could not wait for a route daemon"),
        "every wait for the daemon worked: {log}"
    );
    assert!(
        !log.contains("was not reaped in time"),
        "the worker reaped it: {log}"
    );
    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the route's daemon {pid} outlived the worker"
    );
    assert!(!worker.dir.join("tailscaled.pid").exists());
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[tokio::test]
async fn a_sighup_not_ignored_stops_the_worker_in_order() {
    let (mut worker, pid) = worker("sighup").await;
    signal(&worker.child, libc::SIGHUP);
    let status = exits_within(&mut worker.child, BOUND)
        .await
        .expect("the worker exits");
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(
        worker.log().contains("signal=\"SIGHUP\""),
        "{}",
        worker.log()
    );
    assert!(daemon_gone::gone_within(pid, Duration::from_secs(1)).await);
    assert!(!worker.dir.join("tailscaled.pid").exists());
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}

#[tokio::test]
async fn a_shutdown_while_a_pass_waits_on_a_file_that_never_answers_ends_within_the_bound() {
    // The daemon ignores SIGTERM, so stopping it takes its grace and then a kill.
    let (mut worker, pid) = worker_with(
        "stuck-pass",
        Knobs {
            env: vec![("FAKE_TAILSCALED_IGNORE_TERM", "1")],
            office: Some(route_port()),
            office_stuck: true,
            ..Knobs::default()
        },
    )
    .await;
    let path = stuck_file(&worker.root);
    // Opening the write end without blocking succeeds only once the pass opened the read end;
    // kept open, the pass's read waits on it.
    let writer = until("a pass is reading the FIFO", || {
        // SAFETY: open(2) on the FIFO's path.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK) };
        (fd >= 0).then_some(fd)
    })
    .await;

    let (status, took) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(took < BOUND, "{took:?}");
    let log = worker.log();
    assert!(
        log.contains("a route daemon ignored SIGTERM; killing it"),
        "it had its grace first: {log}"
    );
    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(1)).await,
        "the route's daemon {pid} outlived the worker"
    );
    assert_daemon_ports_free(&worker.dir, worker.route_port);
    // SAFETY: close(2) on the descriptor opened above.
    unsafe { libc::close(writer) };
}

#[tokio::test]
async fn a_worker_started_with_sighup_ignored_keeps_running_on_sighup() {
    let (mut worker, pid) = worker_with(
        "nohup",
        Knobs {
            ignore_hangup: true,
            ..Knobs::default()
        },
    )
    .await;
    signal(&worker.child, libc::SIGHUP);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        worker.child.try_wait().unwrap().is_none(),
        "SIGHUP stayed ignored: {}",
        worker.log()
    );
    assert!(daemon_gone::alive(pid));

    let (status, _) = stopped(&mut worker).await;
    assert!(status.success(), "the worker exits cleanly: {status}");
    assert!(daemon_gone::gone_within(pid, Duration::from_secs(1)).await);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_worker_killed_outright_takes_a_daemon_that_ignores_sigterm_with_it() {
    let (mut worker, pid) = worker_with(
        "sigkill-ignores-term",
        Knobs {
            env: vec![("FAKE_TAILSCALED_IGNORE_TERM", "1")],
            ..Knobs::default()
        },
    )
    .await;

    signal(&worker.child, libc::SIGKILL);
    exits_within(&mut worker.child, Duration::from_secs(5))
        .await
        .expect("the worker is killed");

    assert!(
        daemon_gone::gone_within(pid, Duration::from_secs(2)).await,
        "the route's daemon {pid}, which ignores SIGTERM, outlived the killed worker"
    );
    assert_daemon_ports_free(&worker.dir, worker.route_port);
}
