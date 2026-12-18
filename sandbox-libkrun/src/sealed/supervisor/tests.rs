// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::broadcast::error::RecvError;

fn run(instance: u64) -> SealRun {
    SealRun {
        vm_id: "orders-sandbox".into(),
        instance: instance.try_into().unwrap(),
        seal_id: "00000000000040008000000000000001"
            .to_owned()
            .try_into()
            .unwrap(),
    }
}

fn report(boundary: SealBoundary) -> control::Installed {
    control::Installed {
        network_installed: true,
        mounts_installed: true,
        boundary_hardened: true,
        boundary,
    }
}

fn request(run: &SealRun, after: u64) -> WorkerSealEventsRequest {
    WorkerSealEventsRequest {
        auth: String::new(),
        state_key: String::new(),
        run: run.clone(),
        after,
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

struct MockProcess {
    stop: oneshot::Receiver<()>,
    reaped: oneshot::Sender<Reaped>,
}

fn stopper() -> (StopAndReap, MockProcess) {
    let (stop, stopped) = oneshot::channel();
    let (finish, reaped) = oneshot::channel();
    (
        StopAndReap::new(
            move || {
                let _ = stop.send(());
            },
            reaped,
        ),
        MockProcess {
            stop: stopped,
            reaped: finish,
        },
    )
}

impl MockProcess {
    async fn finish(self) {
        self.stop.await.unwrap();
        self.reaped.send(Reaped::InOrder).unwrap();
    }
}

async fn start_live(
    run: SealRun,
    boundary: SealBoundary,
    installation_events: usize,
    bus: broadcast::Sender<WorkerSealBreach>,
) -> (
    Supervisor,
    MockProcess,
    Arc<journal::SealJournal>,
    JoinHandle<std::result::Result<(), control::Error>>,
) {
    let (p, c) = duplex(128);
    let (guard, process) = stopper();
    let (send_journal, journal) = oneshot::channel();
    let child_run = (&run).try_into().unwrap();
    let forward = tokio::spawn(async move {
        control::install_and_wait(c, child_run, |journal| async move {
            for _ in 0..installation_events {
                journal.record_refusal("install.test", 443);
            }
            send_journal.send(journal).ok();
            Ok(report(boundary))
        })
        .await?
        .forward()
        .await
    });
    let owner = Supervisor::start(p, run, boundary, deadline(), guard, bus)
        .await
        .unwrap();
    (owner, process, journal.await.unwrap(), forward)
}

async fn through(rx: &mut broadcast::Receiver<WorkerSealBreach>, run: &SealRun, seq: u64) {
    loop {
        match rx.recv().await {
            Ok(n) => {
                assert_eq!(&n.run, run);
                if n.event.sequence.get() == seq {
                    return;
                }
                assert!(n.event.sequence.get() < seq);
            }
            Err(RecvError::Lagged(_)) => (),
            Err(RecvError::Closed) => panic!("notice stream ended"),
        }
    }
}

#[tokio::test]
async fn confirms_only_exact_live_run_and_boundary_and_closes_after_reap() {
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        let r = run(1);
        let (owner, process, _, child) =
            start_live(r.clone(), boundary, 0, broadcast::channel(2).0).await;
        let actual = owner.confirm(&r, boundary).await.unwrap();
        assert_eq!((actual.run, actual.boundary), (r.clone(), boundary));
        let other = if boundary == SealBoundary::Vm {
            SealBoundary::Jail
        } else {
            SealBoundary::Vm
        };
        assert!(matches!(
            owner.confirm(&r, other).await,
            Err(Error::Mismatch)
        ));
        let mut vm = r.clone();
        vm.vm_id.push('x');
        let mut seal = r.clone();
        seal.seal_id = "f".repeat(32).try_into().unwrap();
        for stale in [run(2), vm, seal] {
            assert!(matches!(
                owner.confirm(&stale, boundary).await,
                Err(Error::Mismatch)
            ));
            assert!(matches!(
                owner.events(&request(&stale, 0)).await,
                Err(Error::Mismatch)
            ));
        }
        assert!(matches!(
            owner.events(&request(&r, 1)).await,
            Err(Error::Cursor)
        ));
        let close = tokio::spawn(owner.close());
        process.stop.await.unwrap();
        assert!(!close.is_finished());
        process.reaped.send(Reaped::InOrder).unwrap();
        close.await.unwrap().unwrap();
        assert_eq!(child.await.unwrap(), Err(control::Error::Disconnected));
    }
}

#[tokio::test]
async fn subscribes_before_install_and_distinguishes_transport_lag_child_gaps_and_eviction() {
    let r = run(3);
    let (bus, mut notices) = broadcast::channel(2);
    let mut slow = bus.subscribe();
    let (owner, process, journal, _child) = start_live(r.clone(), SealBoundary::Vm, 12, bus).await;
    through(&mut notices, &r, 12).await;
    assert!(matches!(slow.recv().await, Err(RecvError::Lagged(10))));
    let req = request(&r, 0);
    let initial = owner.events(&req).await.unwrap();
    let original = journal.snapshot(&(&r).try_into().unwrap(), 0).unwrap();
    assert_eq!(
        serde_json::to_value(initial).unwrap(),
        serde_json::to_value(original).unwrap()
    );
    // The default current-thread runtime cannot run forward() during this synchronous burst.
    // A hole appears BETWEEN retained records, not just before the adapter's first event.
    for _ in 0..40 {
        journal.record_refusal("live.test", 80);
    }
    through(&mut notices, &r, 52).await;
    for (after, dropped) in [(0, 8), (12, 8), (15, 5), (20, 0), (52, 0)] {
        let req = request(&r, after);
        let page = owner.events(&req).await.unwrap();
        page.validate_for(&req).unwrap();
        assert_eq!((page.next, page.dropped), (52, dropped));
    }
    for batch in 1..=8 {
        for _ in 0..16 {
            journal.record_refusal("live.test", 80);
        }
        through(&mut notices, &r, 52 + batch * 16).await;
    }
    let retained = owner.events(&req).await.unwrap();
    assert_eq!(
        (retained.events.len(), retained.next, retained.dropped),
        (128, 180, 52)
    );
    assert_eq!(retained.events[0].sequence.get(), 53);
    let tail = request(&r, 162);
    assert_eq!(
        serde_json::to_value(owner.events(&tail).await.unwrap()).unwrap(),
        serde_json::to_value(journal.snapshot(&(&r).try_into().unwrap(), 162).unwrap()).unwrap()
    );
    let (closed, ()) = tokio::join!(owner.close(), process.finish());
    closed.unwrap();
}

#[tokio::test]
async fn control_loss_withholds_history_even_before_reap_and_after_replacement() {
    let r = run(5);
    let (bus, mut notices) = broadcast::channel(2);
    let (lost, process, _, child) = start_live(r.clone(), SealBoundary::Vm, 1, bus.clone()).await;
    through(&mut notices, &r, 1).await;
    assert_eq!(lost.events(&request(&r, 0)).await.unwrap().next, 1);
    child.abort();
    assert!(child.await.unwrap_err().is_cancelled());
    process.stop.await.unwrap();
    assert!(matches!(
        lost.confirm(&r, SealBoundary::Vm).await,
        Err(Error::Closed)
    ));
    assert!(matches!(
        lost.events(&request(&r, 0)).await,
        Err(Error::Closed)
    ));
    // A control stream lost while live is no end in order: no final page either.
    process.reaped.send(Reaped::Lost).unwrap();
    assert!(matches!(
        lost.ending().page(&request(&r, 0), FINAL_PAGE_WAIT).await,
        Err(Error::Closed)
    ));
    let (next, process, _, _child) = start_live(run(6), SealBoundary::Vm, 0, bus).await;
    assert!(matches!(
        next.events(&request(&r, 0)).await,
        Err(Error::Mismatch)
    ));
    assert!(matches!(
        lost.events(&request(&run(6), 0)).await,
        Err(Error::Closed)
    ));
    assert_eq!(next.events(&request(&run(6), 0)).await.unwrap().next, 0);
    let (closed, ()) = tokio::join!(next.close(), process.finish());
    closed.unwrap();
    lost.close().await.unwrap();
}

#[tokio::test]
async fn wrong_boundary_or_run_never_opens_worker_gate() {
    for child_run in [run(1), run(2)] {
        let (p, c) = duplex(128);
        let (guard, process) = stopper();
        let trusted = control::install_and_wait(c, (&child_run).try_into().unwrap(), |_| async {
            Ok(report(SealBoundary::Jail))
        });
        let (start, child) = tokio::join!(
            Supervisor::start(
                p,
                run(1),
                SealBoundary::Vm,
                deadline(),
                guard,
                broadcast::channel(2).0
            ),
            trusted
        );
        assert!(start.is_err());
        assert!(child.is_err());
        process.finish().await;
    }
}

#[tokio::test(start_paused = true)]
async fn timeout_and_dropped_start_callers_still_stop_the_captured_process() {
    let (p, _silent) = duplex(128);
    let (guard, process) = stopper();
    let end = deadline();
    let start = Supervisor::start(
        p,
        run(1),
        SealBoundary::Vm,
        end,
        guard,
        broadcast::channel(2).0,
    );
    assert!(matches!(
        start.await,
        Err(Error::Control(control::Error::Timeout))
    ));
    assert_eq!(Instant::now(), end);
    process.finish().await;
    // A ready result can be in the reply channel when the caller disappears. No
    // reliance on a failed reply send to notice that abandonment.
    for released in [false, true] {
        let (p, c) = duplex(128);
        let (guard, process) = stopper();
        let (bus, mut notices) = broadcast::channel(2);
        let start = Supervisor::start(p, run(1), SealBoundary::Vm, deadline(), guard, bus);
        if released {
            let child =
                control::install_and_wait(c, (&run(1)).try_into().unwrap(), |journal| async move {
                    journal.record_refusal("install.test", 443);
                    Ok(report(SealBoundary::Vm))
                })
                .await
                .unwrap();
            let forward = tokio::spawn(child.forward());
            through(&mut notices, &run(1), 1).await; // The unread ready reply is already queued.
            drop(start);
            process.finish().await;
            assert_eq!(forward.await.unwrap(), Err(control::Error::Disconnected));
        } else {
            drop(start);
            process.finish().await;
        }
    }
}

async fn read_frame(io: &mut DuplexStream) -> serde_json::Value {
    let len = io.read_u32().await.unwrap();
    assert!(len <= 32768);
    let mut bytes = vec![0; len as usize];
    io.read_exact(&mut bytes).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn write_frame(io: &mut DuplexStream, frame: serde_json::Value) {
    let bytes = serde_json::to_vec(&frame).unwrap();
    io.write_u32(bytes.len() as u32).await.unwrap();
    io.write_all(&bytes).await.unwrap();
}

#[tokio::test]
async fn release_with_ambiguous_final_reply_is_not_a_success() {
    for cancel_caller in [false, true] {
        let (p, mut c) = duplex(128);
        let (guard, process) = stopper();
        let start = Supervisor::start(
            p,
            run(1),
            SealBoundary::Vm,
            deadline(),
            guard,
            broadcast::channel(2).0,
        );
        read_release(&mut c).await;
        if cancel_caller {
            drop(start);
            assert_eq!(c.read(&mut [0]).await.unwrap(), 0);
        } else {
            drop(c);
            assert!(matches!(
                start.await,
                Err(Error::Control(control::Error::Disconnected))
            ));
        }
        process.finish().await;
    }
}

#[tokio::test]
async fn lost_waiter_is_not_a_normal_close() {
    let (owner, process, _, _child) =
        start_live(run(7), SealBoundary::Vm, 0, broadcast::channel(2).0).await;
    drop(process.reaped);
    process.stop.await.unwrap();
    assert!(matches!(
        owner.confirm(&run(7), SealBoundary::Vm).await,
        Err(Error::Closed)
    ));
    assert!(matches!(owner.close().await, Err(Error::Unreaped)));
}

/// C4 (try-9): the boot owner's typed refusal and a lost reap are both ready
/// at the first poll. The refusal is the first cause and stays the error.
#[tokio::test]
async fn a_refusal_ready_with_a_lost_reap_stays_the_start_error() {
    let (p, c) = duplex(4096);
    let (guard, process) = stopper();
    let start = Supervisor::start(
        p,
        run(1),
        SealBoundary::Jail,
        deadline(),
        guard,
        broadcast::channel(2).0,
    );
    // On this one thread the supervisor sends Begin while the child waits;
    // the child then refuses and returns before the supervisor runs again.
    let child = control::install_and_wait(c, (&run(1)).try_into().unwrap(), |_| async {
        Err(control::StartupFailure::JailUnsupported.into())
    })
    .await;
    assert!(child.is_err());
    drop(process.reaped);
    assert!(matches!(
        start.await,
        Err(Error::Control(control::Error::Startup(
            control::StartupFailure::JailUnsupported
        )))
    ));
}

#[tokio::test]
async fn positive_exit_revokes_live_control_without_signalling_again() {
    let (owner, process, _, child) =
        start_live(run(7), SealBoundary::Vm, 0, broadcast::channel(2).0).await;
    process.reaped.send(Reaped::InOrder).unwrap();
    assert!(process.stop.await.is_err()); // Captured callback dropped without calling it.
    assert!(matches!(
        owner.events(&request(&run(7), 0)).await,
        Err(Error::Closed)
    ));
    owner.close().await.unwrap();
    assert_eq!(child.await.unwrap(), Err(control::Error::Disconnected));
}

async fn read_release(c: &mut DuplexStream) {
    use serde_json::json;
    let r = run(1);
    assert_eq!(read_frame(c).await, json!({"begin":r}));
    write_frame(
        c,
        json!({"installed":{"run":r,"report":report(SealBoundary::Vm)}}),
    )
    .await;
    assert_eq!(read_frame(c).await, json!({"arm":r}));
    write_frame(c, json!({"armed":r})).await;
    assert_eq!(read_frame(c).await, json!({"release":r}));
}

#[tokio::test]
async fn partial_frame_survives_queries_and_a_terminal_protocol_error_revokes_access() {
    use serde_json::json;
    let r = run(1);
    let (p, mut c) = duplex(128);
    let (guard, process) = stopper();
    let (bus, mut notices) = broadcast::channel(2);
    let start = Supervisor::start(p, r.clone(), SealBoundary::Vm, deadline(), guard, bus);
    read_release(&mut c).await;
    write_frame(&mut c, json!({"released":r})).await;
    let owner = start.await.unwrap();
    let bytes = serde_json::to_vec(&json!({"events":{ "run":r, "next":u64::MAX, "dropped":u64::MAX-1, "events":[{"sequence":u64::MAX-1,"at_ms":1900,"host":"example.test","port":443}] }})).unwrap();
    let len = (bytes.len() as u32).to_be_bytes();
    c.write_all(&len[..1]).await.unwrap();
    assert_eq!(owner.events(&request(&r, 0)).await.unwrap().next, 0);
    c.write_all(&len[1..]).await.unwrap();
    c.write_all(&bytes).await.unwrap();
    through(&mut notices, &r, u64::MAX - 1).await;
    for (after, loss) in [(0, u64::MAX - 1), (u64::MAX - 1, 1), (u64::MAX, 0)] {
        let req = request(&r, after);
        let page = owner.events(&req).await.unwrap();
        page.validate_for(&req).unwrap();
        assert_eq!(page.dropped, loss);
    }
    write_frame(&mut c, json!({"released":r})).await;
    process.stop.await.unwrap();
    assert!(matches!(
        owner.events(&request(&r, 0)).await,
        Err(Error::Closed)
    ));
    assert!(matches!(
        owner.confirm(&r, SealBoundary::Vm).await,
        Err(Error::Closed)
    ));
    let ending = owner.ending();
    process.reaped.send(Reaped::InOrder).unwrap();
    owner.close().await.unwrap();
    // A terminal protocol error leaves no final page, even reaped in order.
    assert!(matches!(
        ending.page(&request(&r, 0), FINAL_PAGE_WAIT).await,
        Err(Error::Closed)
    ));
}

fn events_frame(r: &SealRun, sequence: u64) -> serde_json::Value {
    serde_json::json!({"events":{"run":r,"next":sequence,"dropped":0,"events":[
        {"sequence":sequence,"at_ms":1900,"host":"example.test","port":443}
    ]}})
}

async fn released(
    r: &SealRun,
) -> (
    Supervisor,
    MockProcess,
    DuplexStream,
    broadcast::Receiver<WorkerSealBreach>,
) {
    let (p, mut c) = duplex(4096);
    let (guard, process) = stopper();
    let (bus, notices) = broadcast::channel(8);
    let start = Supervisor::start(p, r.clone(), SealBoundary::Vm, deadline(), guard, bus);
    read_release(&mut c).await;
    write_frame(&mut c, serde_json::json!({"released":r})).await;
    (start.await.unwrap(), process, c, notices)
}

/// The manager's stop does not end the reading: pages the run sends while its
/// reap is pending, and after it until EOF, all reach the final page. No page
/// is served before the reap, and none after the TTL.
#[tokio::test]
async fn teardown_reads_to_eof_before_the_final_page() {
    let r = run(1);
    let (owner, process, mut c, mut notices) = released(&r).await;
    write_frame(&mut c, events_frame(&r, 1)).await;
    through(&mut notices, &r, 1).await;
    let ending = owner.ending();
    let early = ending.page(&request(&r, 0), Duration::ZERO).await;
    assert!(matches!(early, Err(Error::Closed)));
    drop(owner); // The manager's stop.
    process.stop.await.unwrap();
    write_frame(&mut c, events_frame(&r, 2)).await;
    through(&mut notices, &r, 2).await;
    let pending = ending.page(&request(&r, 0), Duration::ZERO).await;
    assert!(
        matches!(pending, Err(Error::Closed)),
        "no page before the reap"
    );
    // A frame split across the reap: its length now, its body after.
    let bytes = serde_json::to_vec(&events_frame(&r, 3)).unwrap();
    c.write_u32(bytes.len() as u32).await.unwrap();
    process.reaped.send(Reaped::InOrder).unwrap();
    // After the reap our side ends; the run's own EOF is still read.
    assert_eq!(c.read(&mut [0]).await.unwrap(), 0);
    c.write_all(&bytes).await.unwrap();
    drop(c);
    let page = ending.page(&request(&r, 0), FINAL_PAGE_WAIT).await.unwrap();
    let sequences: Vec<_> = page.events.iter().map(|e| e.sequence.get()).collect();
    assert_eq!((sequences, page.next, page.dropped), (vec![1, 2, 3], 3, 0));
    let tail = ending.page(&request(&r, 2), Duration::ZERO).await.unwrap();
    assert_eq!(tail.events.len(), 1);
    assert!(matches!(
        ending.page(&request(&run(2), 0), Duration::ZERO).await,
        Err(Error::Mismatch)
    ));
    tokio::time::pause();
    tokio::time::advance(FINAL_PAGE_TTL).await;
    assert!(matches!(
        ending.page(&request(&r, 0), Duration::ZERO).await,
        Err(Error::Closed)
    ));
}

/// No final page unless the run was reaped in order AND its stream read to a
/// clean EOF: a run's own failure, a bad or cut frame after the stop, no EOF
/// after the reap, or an unconfirmed reap each withhold it.
#[tokio::test]
async fn a_run_not_reaped_in_order_or_not_read_to_eof_has_no_final_page() {
    for case in ["lost", "bad-frame", "cut-frame", "no-eof", "unreaped"] {
        let r = run(1);
        let (owner, process, mut c, mut notices) = released(&r).await;
        write_frame(&mut c, events_frame(&r, 1)).await;
        through(&mut notices, &r, 1).await;
        let ending = owner.ending();
        let close = tokio::spawn(owner.close());
        process.stop.await.unwrap();
        if case == "bad-frame" {
            write_frame(&mut c, serde_json::json!({"released":r})).await;
        }
        if case == "cut-frame" {
            // A page cut by the child's end: its length and half its body, then EOF.
            let bytes = serde_json::to_vec(&events_frame(&r, 2)).unwrap();
            c.write_u32(bytes.len() as u32).await.unwrap();
            c.write_all(&bytes[..bytes.len() / 2]).await.unwrap();
        }
        match case {
            "lost" => process.reaped.send(Reaped::Lost).unwrap(),
            "unreaped" => drop(process.reaped),
            _ => process.reaped.send(Reaped::InOrder).unwrap(),
        }
        // "no-eof" keeps its end open past the drain bound.
        let held = (case == "no-eof").then_some(c);
        let page = ending.page(&request(&r, 0), FINAL_PAGE_WAIT).await;
        assert!(matches!(page, Err(Error::Closed)), "{case}");
        let closed = close.await.unwrap();
        assert_eq!(closed.is_ok(), case != "unreaped", "{case}");
        drop(held);
    }
}

/// A boot owner that exits by itself with another code than 0 keeps its final
/// page only with its end record of that code, at the end of its pages, read
/// to a clean EOF. Every refusal it sent stays in the page. No record, a record
/// of another code or at another cursor, a frame after it, or an end that is
/// no own exit (a signal, a provider loss) has no final page.
#[tokio::test]
async fn an_own_exit_keeps_its_final_page_only_with_its_end_record() {
    use serde_json::json;
    let code = |code| Reaped::Exited(std::num::NonZeroU8::new(code).unwrap());
    let record =
        |r: &SealRun, code: u8, next: u64| json!({"ended":{"run":r,"code":code,"next":next}});
    for (case, reaped, kept) in [
        ("record", code(3), true),
        ("record-137", code(137), true),
        ("exit-0-record", Reaped::InOrder, true),
        ("no-record", code(3), false),
        ("other-code", code(3), false),
        ("other-cursor", code(3), false),
        ("frame-after", code(3), false),
        ("lost", Reaped::Lost, false),
    ] {
        let r = run(1);
        let (owner, process, mut c, mut notices) = released(&r).await;
        write_frame(&mut c, events_frame(&r, 1)).await;
        through(&mut notices, &r, 1).await;
        // The last page: a refusal right before the end.
        write_frame(&mut c, events_frame(&r, 2)).await;
        let ending = owner.ending();
        let recorded = match (case, reaped) {
            ("no-record", _) => None,
            ("other-code", _) => Some(record(&r, 1, 2)),
            ("other-cursor", _) => Some(record(&r, 3, 1)),
            ("exit-0-record", _) => Some(record(&r, 0, 2)),
            (_, Reaped::Exited(code)) => Some(record(&r, code.get(), 2)),
            _ => Some(record(&r, 3, 2)),
        };
        if let Some(recorded) = recorded {
            write_frame(&mut c, recorded).await;
        }
        if case == "frame-after" {
            write_frame(&mut c, events_frame(&r, 3)).await;
        }
        drop(c); // The boot owner exits.
        process.reaped.send(reaped).unwrap();
        let page = ending.page(&request(&r, 0), FINAL_PAGE_WAIT).await;
        if kept {
            let page = page.unwrap_or_else(|e| panic!("{case}: {e}"));
            let sequences: Vec<_> = page.events.iter().map(|e| e.sequence.get()).collect();
            assert_eq!(
                (sequences, page.next, page.dropped),
                (vec![1, 2], 2, 0),
                "{case}"
            );
        } else {
            assert!(matches!(page, Err(Error::Closed)), "{case}");
        }
        owner.close().await.unwrap();
    }
}
