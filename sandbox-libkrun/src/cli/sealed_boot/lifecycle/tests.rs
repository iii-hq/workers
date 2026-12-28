// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::process::{ChildStdin, Command};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

fn run() -> SealRun {
    SealRun {
        vm_id: "inert".into(),
        instance: 1,
        seal_id: "a".repeat(32),
    }
}

// The inert child waits only on an empty pipe. The independent waiter owns and
// reaps that exact Child even if the boot owner is dropped mid-handshake.
struct Inert {
    gate_ack: bool,
    opened: Arc<AtomicBool>,
    _stop_on_drop: oneshot::Sender<()>,
    done: oneshot::Receiver<ExitStatus>,
}

#[async_trait::async_trait]
impl InstalledBackend for Inert {
    fn boundary(&self) -> SealBoundary {
        SealBoundary::Jail
    }
    async fn release(&mut self) -> io::Result<()> {
        self.opened.store(true, Ordering::SeqCst);
        if self.gate_ack {
            Ok(())
        } else {
            Err(io::Error::other("unacknowledged"))
        }
    }
    async fn wait(&mut self) -> io::Result<()> {
        match (&mut self.done).await {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(runtime::exited(status, "child failed")),
            Err(_) => Err(io::Error::other("child lost")),
        }
    }
}

struct Fixture {
    boot: JoinHandle<Result<(), control::Error>>,
    control: tokio::io::DuplexStream,
    opened: Arc<AtomicBool>,
    input: ChildStdin,
    reaped: JoinHandle<ExitStatus>,
}

fn fixture(gate_ack: bool, selected: SealBoundary) -> Fixture {
    fixture_of(Command::new("cat"), gate_ack, selected)
}

fn fixture_of(worker: Command, gate_ack: bool, selected: SealBoundary) -> Fixture {
    fixture_limited(worker, gate_ack, selected, std::future::pending())
}

fn fixture_limited(
    mut worker: Command,
    gate_ack: bool,
    selected: SealBoundary,
    over: impl Future<Output = MemoryOver> + Send + 'static,
) -> Fixture {
    let mut child = worker
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let (stop, stopped) = oneshot::channel();
    let (done, exit) = oneshot::channel();
    let reaped = tokio::spawn(async move {
        let status = tokio::select! {
            _ = stopped => { child.start_kill().unwrap(); child.wait().await.unwrap() },
            status = child.wait() => status.unwrap(),
        };
        let _ = done.send(status);
        status
    });
    let opened = Arc::new(AtomicBool::new(false));
    let backend = Inert {
        gate_ack,
        opened: opened.clone(),
        _stop_on_drop: stop,
        done: exit,
    };
    let (control, io) = tokio::io::duplex(4096);
    let boot = tokio::spawn(supervise_limited(
        io,
        run(),
        selected,
        over,
        |journal| async move {
            journal.record_refusal("example.test", 443);
            Ok(Box::new(backend) as Box<dyn InstalledBackend>)
        },
    ));
    Fixture {
        boot,
        control,
        opened,
        input,
        reaped,
    }
}

async fn status(reaped: JoinHandle<ExitStatus>) -> ExitStatus {
    tokio::time::timeout(Duration::from_secs(5), reaped)
        .await
        .expect("child teardown deadline")
        .unwrap()
}

/// P42: the memory watchdog ends a released run with a typed end record:
/// the backend is stopped (killed) first, then the last page, then the
/// record, then EOF. The boot owner's own result is the typed end.
#[tokio::test]
async fn a_memory_watchdog_end_is_a_typed_end_record() {
    let over = MemoryOver {
        footprint: 900 << 20,
        limit: 768 << 20,
    };
    let (fire, fired) = oneshot::channel();
    let f = fixture_limited(Command::new("cat"), true, SealBoundary::Jail, async move {
        fired.await.unwrap()
    });
    let pending = control::await_install(f.control, run()).await.unwrap();
    let parent = pending.release().await.unwrap();
    let (parent, page) = parent.next_page().await.unwrap();
    assert_eq!(page.next, 1);
    fire.send(over).unwrap();
    // The worker was stopped, not ended by itself.
    assert!(!status(f.reaped).await.success());
    let (parent, end) = parent.next().await.unwrap();
    assert_eq!(end, control::Next::MemoryOver(over));
    assert!(matches!(
        parent.next().await,
        Err(control::Error::Disconnected)
    ));
    assert_eq!(f.boot.await.unwrap(), Err(control::Error::MemoryOver(over)));
    drop(f.input);
}

/// P42: the watchdog also runs before the release. Over the limit there,
/// the installation is dropped (the worker is killed), it is never
/// released, and no end record goes out.
#[tokio::test]
async fn a_memory_watchdog_end_before_the_release_ends_the_start() {
    let over = MemoryOver {
        footprint: 900 << 20,
        limit: 768 << 20,
    };
    let (fire, fired) = oneshot::channel();
    let f = fixture_limited(Command::new("cat"), true, SealBoundary::Jail, async move {
        fired.await.unwrap()
    });
    let pending = control::await_install(f.control, run()).await.unwrap();
    fire.send(over).unwrap();
    assert_eq!(f.boot.await.unwrap(), Err(control::Error::MemoryOver(over)));
    assert!(!status(f.reaped).await.success());
    assert!(pending.release().await.is_err());
    assert!(!f.opened.load(Ordering::SeqCst));
    drop(f.input);
}

#[tokio::test]
async fn released_owner_forwards_its_journal_and_stops_on_either_terminal_event() {
    for worker_finishes in [true, false] {
        let f = fixture(true, SealBoundary::Jail);
        let pending = control::await_install(f.control, run()).await.unwrap();
        assert!(!f.opened.load(Ordering::SeqCst));
        let parent = pending.release().await.unwrap();
        assert!(f.opened.load(Ordering::SeqCst));
        let (parent, page) = parent.next_page().await.unwrap();
        assert_eq!((page.run, page.next, page.events.len()), (run(), 1, 1));
        if worker_finishes {
            drop(f.input);
            assert_eq!(f.boot.await.unwrap(), Ok(()));
            assert!(status(f.reaped).await.success());
            // Its own exit 0: the end record at the journal's end, then EOF.
            let (parent, end) = parent.next().await.unwrap();
            assert_eq!(end, control::Next::Ended(0));
            assert!(matches!(
                parent.next().await,
                Err(control::Error::Disconnected)
            ));
        } else {
            drop(parent);
            assert_eq!(f.boot.await.unwrap(), Err(control::Error::Disconnected));
            assert!(!status(f.reaped).await.success());
        }
    }
}

/// A worker that fails after the release is the run's end, not an
/// installation failure. Its exit code is the boot owner's exit code, after
/// its end record of that code; a kill keeps none (exit 1) and sends no record.
#[tokio::test]
async fn a_worker_failure_after_the_release_is_the_runs_end() {
    for (script, code) in [
        ("exit 3", Some(3)),
        ("exit 137", Some(137)),
        ("kill -KILL $$", None),
    ] {
        let mut worker = Command::new("sh");
        worker.args(["-c", &format!("cat >/dev/null; {script}")]);
        let f = fixture_of(worker, true, SealBoundary::Jail);
        let pending = control::await_install(f.control, run()).await.unwrap();
        let parent = pending.release().await.unwrap();
        let (parent, page) = parent.next_page().await.unwrap();
        assert_eq!(page.next, 1);
        drop(f.input);
        let parent = match code {
            Some(code) => {
                let (parent, end) = parent.next().await.unwrap();
                assert_eq!(end, control::Next::Ended(code), "{script}");
                parent
            }
            None => parent,
        };
        assert!(
            matches!(parent.next().await, Err(control::Error::Disconnected)),
            "{script}"
        );
        let ended = f.boot.await.unwrap().unwrap_err();
        let kept = std::num::NonZeroU8::new(code.unwrap_or(0));
        assert_eq!(ended, control::Error::Ended(kept), "{script}");
        assert_eq!(ended.to_string(), "sealed run ended after its release");
        let exit = super::super::exit_code(&io::Error::other(ended));
        assert_eq!(exit, code.map(i32::from), "{script}");
        assert_eq!(
            status(f.reaped).await.code(),
            code.map(i32::from),
            "{script}"
        );
    }
}

#[tokio::test]
async fn failed_gate_ack_after_install_is_not_a_receipt_and_reaps_owner() {
    let f = fixture(false, SealBoundary::Jail);
    let pending = control::await_install(f.control, run()).await.unwrap();
    assert_eq!(pending.boundary(), SealBoundary::Jail);
    let reason = control::StartupFailure::ReleaseUnconfirmed;
    assert!(matches!(pending.release().await, Err(control::Error::Startup(r)) if r == reason));
    assert!(f.opened.load(Ordering::SeqCst));
    assert_eq!(f.boot.await.unwrap(), Err(reason.into()));
    assert!(!status(f.reaped).await.success());
}

#[tokio::test]
async fn wrong_backend_is_dropped_without_sending_installed() {
    let f = fixture(true, SealBoundary::Vm);
    assert!(control::await_install(f.control, run()).await.is_err());
    assert!(!f.opened.load(Ordering::SeqCst));
    assert_eq!(f.boot.await.unwrap(), Err(control::Error::Installation));
    assert!(!status(f.reaped).await.success());
}

#[tokio::test]
async fn cancellation_reaps_suspended_and_released_owners() {
    for release in [false, true] {
        let f = fixture(true, SealBoundary::Jail);
        let pending = control::await_install(f.control, run()).await.unwrap();
        if release {
            let _parent = pending.release().await.unwrap();
            f.boot.abort();
            assert!(f.boot.await.unwrap_err().is_cancelled());
        } else {
            f.boot.abort();
            assert!(f.boot.await.unwrap_err().is_cancelled());
            drop(pending);
        }
        assert!(!status(f.reaped).await.success());
    }
}

#[tokio::test]
async fn installer_errors_are_redacted_and_propagated_without_a_receipt() {
    use control::StartupFailure::*;
    for (kind, expected) in [
        (io::ErrorKind::Unsupported, Unsupported),
        (io::ErrorKind::HostUnreachable, Network),
        (io::ErrorKind::InvalidData, Preparation),
    ] {
        let (parent, boot) = tokio::io::duplex(64);
        let boot = supervise(boot, run(), SealBoundary::Vm, |_| async {
            Err(super::super::backend_failure(io::Error::new(
                kind,
                "private resolver/path/auth detail",
            )))
        });
        let (reply, exit) = tokio::join!(control::await_install(parent, run()), boot);
        assert!(matches!(reply, Err(control::Error::Startup(r)) if r == expected));
        assert_eq!(exit, Err(expected.into()));
    }
}

#[tokio::test]
async fn the_jail_refusal_of_exact_files_stays_typed() {
    use control::StartupFailure::{Destination, ExactFilesNeedVm, GroupsDrop};
    let destination = Destination {
        index: 3,
        fault: iii_network::seal::DestinationFault::OnlyIpv6,
    };
    for typed in [ExactFilesNeedVm, GroupsDrop, destination] {
        let (parent, boot) = tokio::io::duplex(64);
        // An Unsupported error, but not the generic JailUnsupported.
        let boot = supervise(boot, run(), SealBoundary::Jail, |_| async move {
            Err(super::super::backend_failure(io::Error::new(
                io::ErrorKind::Unsupported,
                typed,
            )))
        });
        let (reply, exit) = tokio::join!(control::await_install(parent, run()), boot);
        assert!(
            matches!(reply, Err(control::Error::Startup(r)) if r == typed),
            "{typed:?}"
        );
        assert_eq!(exit, Err(typed.into()));
    }
}
