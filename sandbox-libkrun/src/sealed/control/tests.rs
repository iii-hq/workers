// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use iii_network::seal::SealEvent;
use tokio::io::duplex;

fn run() -> SealRun {
    SealRun {
        vm_id: "orders-sandbox".into(),
        instance: 3,
        seal_id: "00000000000040008000000000000001".into(),
    }
}

fn installed(boundary: SealBoundary) -> Installed {
    Installed {
        network_installed: true,
        mounts_installed: true,
        boundary_hardened: true,
        boundary,
    }
}

#[tokio::test]
async fn installer_waits_for_release_and_reconciles_from_zero() {
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        let (p, c) = duplex(64);
        let child = tokio::spawn(install_and_wait(c, run(), move |journal| async move {
            for _ in 0..HISTORY + 1 {
                journal.record_refusal("example.test", 443);
            }
            Ok(installed(boundary))
        }));
        let pending = await_install(p, run()).await.unwrap();
        assert!(!child.is_finished());
        let parent = pending.release().await.unwrap();
        assert_eq!(parent.receipt(), (&run(), boundary));
        let child = child.await.unwrap().unwrap();
        let journal = child.journal.clone();
        let forward = tokio::spawn(child.forward());
        let (parent, first) = parent.next_page().await.unwrap();
        assert_eq!(
            (first.dropped, first.events[0].sequence, first.next),
            (1, 2, HISTORY as u64 + 1)
        );
        assert_eq!(first, journal.snapshot(&run(), 0).unwrap());
        journal.record_refusal("203.0.113.9", 80);
        let (parent, second) = parent.next_page().await.unwrap();
        assert_eq!(second, journal.snapshot(&run(), first.next).unwrap());
        drop(parent);
        assert_eq!(forward.await.unwrap(), Err(Error::Disconnected));
    }
}

#[tokio::test]
async fn no_receipt_before_the_installer_confirms_release() {
    let (p, c) = duplex(512);
    let (entered, opening) = tokio::sync::oneshot::channel();
    let (finish, result) = tokio::sync::oneshot::channel();
    let child = tokio::spawn(install_and_release(c, run(), |_| async move {
        Ok((installed(SealBoundary::Jail), || async move {
            entered.send(()).unwrap();
            result.await.unwrap()
        }))
    }));
    let pending = await_install(p, run()).await.unwrap();
    let receipt = tokio::spawn(pending.release());
    opening.await.unwrap();
    assert!(!receipt.is_finished());
    finish.send(Err::<(), _>(Error::Installation)).unwrap();
    assert!(matches!(child.await.unwrap(), Err(Error::Installation)));
    assert!(matches!(receipt.await.unwrap(), Err(Error::Disconnected)));
}

#[tokio::test]
async fn parent_rejects_partial_and_other_instances_before_arm() {
    for fault in 0..6 {
        let (p, mut c) = duplex(512);
        let peer = async {
            let mut r = run();
            let mut report = installed(SealBoundary::Vm);
            assert!(matches!(recv(&mut c).await.unwrap(), Frame::Begin(_)));
            match fault {
                0 => report.network_installed = false,
                1 => report.mounts_installed = false,
                2 => report.boundary_hardened = false,
                3 => r.seal_id = "f".repeat(32),
                4 => r.instance += 1,
                _ => r.vm_id.push('x'),
            }
            send(&mut c, &Frame::Installed { run: r, report })
                .await
                .unwrap();
            assert!(matches!(recv(&mut c).await, Err(Error::Disconnected)));
        };
        let (parent, ()) = tokio::join!(await_install(p, run()), peer);
        assert!(parent.is_err());
    }
}

#[tokio::test]
async fn duplicate_install_cannot_release_and_missing_release_ack_is_not_ready() {
    for duplicate in [true, false] {
        let (p, mut c) = duplex(512);
        let peer = async move {
            recv(&mut c).await.unwrap();
            let ready = Frame::Installed {
                run: run(),
                report: installed(SealBoundary::Vm),
            };
            send(&mut c, &ready).await.unwrap();
            assert!(matches!(recv(&mut c).await.unwrap(), Frame::Arm(_)));
            if duplicate {
                send(&mut c, &ready).await.unwrap();
                assert!(matches!(recv(&mut c).await, Err(Error::Disconnected)));
            } else {
                send(&mut c, &Frame::Armed(run())).await.unwrap();
                assert!(matches!(recv(&mut c).await.unwrap(), Frame::Release(_)));
                // EOF instead of Released.
            }
        };
        let (parent, ()) = tokio::join!(
            async { await_install(p, run()).await?.release().await },
            peer
        );
        assert!(parent.is_err());
    }
}

#[tokio::test]
async fn child_rejects_wrong_begin_and_wrong_release() {
    for stale_begin in [true, false] {
        let (mut p, c) = duplex(512);
        let mut stale = run();
        stale.instance += 1;
        let parent = async move {
            send(
                &mut p,
                &Frame::Begin(if stale_begin { stale.clone() } else { run() }),
            )
            .await
            .unwrap();
            if !stale_begin {
                assert!(matches!(
                    recv(&mut p).await.unwrap(),
                    Frame::Installed { .. }
                ));
                send(&mut p, &Frame::Arm(run())).await.unwrap();
                assert!(matches!(recv(&mut p).await.unwrap(), Frame::Armed(_)));
                send(&mut p, &Frame::Release(stale)).await.unwrap();
            }
            assert!(matches!(recv(&mut p).await, Err(Error::Disconnected)));
        };
        let (_, child) = tokio::join!(
            parent,
            install_and_wait(c, run(), |_| async {
                assert!(!stale_begin);
                Ok(installed(SealBoundary::Jail))
            })
        );
        assert!(matches!(child, Err(Error::Protocol)));
    }
}

#[tokio::test(start_paused = true)]
async fn startup_has_one_deadline_and_pending_drop_aborts_the_child() {
    let (p, _silent) = duplex(512);
    assert!(matches!(await_install(p, run()).await, Err(Error::Timeout)));
    for expire in [true, false] {
        let (p, c) = duplex(512);
        let child = tokio::spawn(install_and_wait(c, run(), |_| async {
            Ok(installed(SealBoundary::Vm))
        }));
        let pending = await_install(p, run()).await.unwrap();
        if expire {
            tokio::time::advance(START_LIMIT).await;
            assert!(matches!(pending.release().await, Err(Error::Timeout)));
        } else {
            drop(pending);
        }
        assert!(child.await.unwrap().is_err());
    }
}

#[tokio::test]
async fn parent_cancellation_during_install_drops_install_future() {
    let (mut p, c) = duplex(512);
    let (started, installing) = tokio::sync::oneshot::channel();
    let child = tokio::spawn(install_and_wait(c, run(), |_| async move {
        started.send(()).unwrap();
        std::future::pending().await
    }));
    send(&mut p, &Frame::Begin(run())).await.unwrap();
    installing.await.unwrap();
    drop(p);
    assert!(matches!(child.await.unwrap(), Err(Error::Disconnected)));
}

#[tokio::test]
async fn rejects_bad_lengths_truncation_and_invalid_reports_without_echo() {
    let valid = serde_json::to_value(Frame::Installed {
        run: run(),
        report: installed(SealBoundary::Vm),
    })
    .unwrap();
    let mut unknown = valid.clone();
    unknown["installed"]["report"]["extra"] = "not-for-diagnostics".into();
    let mut missing = valid.clone();
    missing["installed"]["report"]
        .as_object_mut()
        .unwrap()
        .remove("mounts_installed");
    let mut boundary = valid;
    boundary["installed"]["report"]["boundary"] = "unreported".into();
    for (len, bytes) in [
        (0, vec![]),
        ((FRAME_LIMIT + 1) as u32, vec![]),
        (4, vec![b'{']),
        (1, vec![0xff]),
    ]
    .into_iter()
    .chain([unknown, missing, boundary].map(|v| {
        let b = serde_json::to_vec(&v).unwrap();
        (b.len() as u32, b)
    })) {
        let (p, mut c) = duplex(512);
        let peer = async move {
            recv(&mut c).await.unwrap();
            c.write_u32(len).await.unwrap();
            c.write_all(&bytes).await.unwrap();
        };
        let (result, _) = tokio::join!(await_install(p, run()), peer);
        assert!(matches!(result, Err(Error::Protocol | Error::Disconnected)));
    }
}

#[tokio::test]
async fn pages_preserve_explicit_loss_and_reject_unaccounted_or_stale_slots() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/worker_seal.json")).unwrap();
    let sample: SealEventPage = serde_json::from_value(fixture["events_response"].clone()).unwrap();
    for fault in 0..10 {
        let mut page = sample.clone();
        let mut after = 0;
        match fault {
            1 => page.dropped = 0,
            2 => page.run.instance += 1,
            3 => {
                page.events.push(page.events[0].clone());
                page.dropped = 0;
            }
            4 => page.events[0].port = 0,
            5 => page.events[0].host = "not a host".into(),
            6 => page.events[0].sequence = 0,
            7 => after = 2,
            8 => {
                page.events.clear();
                page.next = u64::MAX;
                page.dropped = u64::MAX;
            }
            9 => {
                after = u64::MAX - 3;
                page.events[0] = SealEvent {
                    sequence: u64::MAX - 1,
                    ..page.events[0].clone()
                };
                page.next = u64::MAX;
                page.dropped = 2;
            }
            _ => (),
        }
        let (p, mut c) = duplex(512);
        let parent = Parent {
            io: p,
            run: run(),
            boundary: SealBoundary::Vm,
            next: after,
            ended: false,
        };
        send(&mut c, &Frame::Events(page.clone())).await.unwrap();
        let result = parent.next_page().await;
        if matches!(fault, 0 | 8 | 9) {
            let (parent, received) = result.unwrap();
            assert_eq!(received, page);
            assert_eq!(parent.next, page.next);
        } else {
            assert!(matches!(result, Err(Error::Protocol)));
        }
    }
}

/// The backend's own end (exit 0, or the workload's code): the refusals not
/// sent yet go out as the last page, then the end record at the journal's end,
/// then EOF. Any other end, or a journal that lost a record, sends no record,
/// and the workload's code stays the result.
#[tokio::test]
async fn a_backends_own_end_sends_its_last_page_then_its_end_record() {
    fn ended(code: u8) -> Result<()> {
        Err(Error::Ended(std::num::NonZeroU8::new(code)))
    }
    type Case = (fn() -> Result<()>, bool, Option<u8>, fn() -> Result<()>);
    let cases: [Case; 6] = [
        (|| Ok(()), true, Some(0), || Ok(())),
        (|| ended(3), true, Some(3), || ended(3)),
        (|| ended(137), true, Some(137), || ended(137)),
        // A signal (no code) or a backend failure: no record.
        (|| ended(0), true, None, || ended(0)),
        (|| Err(Error::Journal), true, None, || Err(Error::Journal)),
        // The journal lost a record at the end: no record; exit 0 becomes 1.
        (|| Ok(()), false, None, || ended(0)),
    ];
    for (end, whole, record, result) in cases {
        let (p, c) = duplex(4096);
        let child = tokio::spawn(install_and_wait(c, run(), |journal| async move {
            journal.record_refusal("example.test", 443);
            Ok(installed(SealBoundary::Vm))
        }));
        let parent = await_install(p, run()).await.unwrap();
        let parent = parent.release().await.unwrap();
        let child = child.await.unwrap().unwrap();
        let journal = child.journal.clone();
        let (send_end, wait_end) = tokio::sync::oneshot::channel();
        let forward = tokio::spawn(child.forward_until(async move { wait_end.await.unwrap() }));
        let (parent, live) = parent.next().await.unwrap();
        assert!(matches!(live, Next::Page(ref page) if page.next == 1));
        // A refusal the forwarder has not sent when the backend's end comes.
        journal.record_refusal("late.test", 80);
        if !whole {
            journal.record_refusal("not a host", 443);
        }
        send_end.send(end()).unwrap();
        let mut parent = parent;
        if let Some(code) = record {
            let (next, last) = parent.next().await.unwrap();
            let Next::Page(last) = last else {
                panic!("the last page first: {last:?}")
            };
            assert_eq!((last.next, last.events.len()), (2, 1));
            assert_eq!(last.events[0].host, "late.test");
            let (next, read) = next.next().await.unwrap();
            assert_eq!(read, Next::Ended(code));
            parent = next;
        }
        assert!(
            matches!(parent.next().await, Err(Error::Disconnected)),
            "{record:?}"
        );
        assert_eq!(forward.await.unwrap(), result(), "{record:?}");
    }
}

/// A health check due at the same poll as the backend's own end does not win:
/// a journal that lost a record sends no end record, and the workload's own
/// code stays the result (not `Journal`, which exits 1). Without the end, the
/// same poll fails on the health check: it is due.
#[tokio::test(start_paused = true)]
async fn an_end_already_signalled_wins_over_a_due_health_check() {
    for signalled in [false, true] {
        let (p, c) = duplex(4096);
        let child = tokio::spawn(install_and_wait(c, run(), |journal| async move {
            journal.record_refusal("example.test", 443);
            Ok(installed(SealBoundary::Vm))
        }));
        let parent = await_install(p, run()).await.unwrap();
        let parent = parent.release().await.unwrap();
        let child = child.await.unwrap().unwrap();
        let journal = child.journal.clone();
        let (send_end, wait_end) = tokio::sync::oneshot::channel();
        // Not a task: it runs only when polled here.
        let mut forward =
            std::pin::pin!(child.forward_until(async move { wait_end.await.unwrap() }));
        assert!(futures::poll!(forward.as_mut()).is_pending());
        let (parent, live) = parent.next().await.unwrap();
        assert!(matches!(live, Next::Page(ref page) if page.next == 1));
        // Before the next poll: the journal loses a record (no notice), a health
        // check falls due, and the backend ends with code 3.
        journal.record_refusal("not a host", 443);
        tokio::time::advance(Duration::from_secs(1)).await;
        let want = if signalled {
            let code = std::num::NonZeroU8::new(3);
            send_end.send(Err(Error::Ended(code))).unwrap();
            Error::Ended(code)
        } else {
            Error::Journal
        };
        assert_eq!(forward.await, Err(want), "{signalled}");
        assert!(matches!(parent.next().await, Err(Error::Disconnected)));
    }
}

/// A parent that is gone at the backend's end gets no record: the boot owner keeps the
/// workload's code, and an exit 0 becomes 1, so its manager holds no final page.
#[tokio::test]
async fn an_end_record_that_cannot_be_sent_keeps_no_end_in_order() {
    for (ended, after, want) in [
        (Ok(()), 0, Error::Ended(None)),
        (Ok(()), 1, Error::Ended(None)),
        (
            Err(Error::Ended(std::num::NonZeroU8::new(3))),
            0,
            Error::Ended(std::num::NonZeroU8::new(3)),
        ),
        (
            Err(Error::Ended(std::num::NonZeroU8::new(3))),
            1,
            Error::Ended(std::num::NonZeroU8::new(3)),
        ),
    ] {
        let (p, c) = duplex(4096);
        let child = tokio::spawn(install_and_wait(c, run(), |journal| async move {
            journal.record_refusal("example.test", 443);
            Ok(installed(SealBoundary::Vm))
        }));
        let parent = await_install(p, run()).await.unwrap();
        drop(parent.release().await.unwrap());
        let Released {
            mut io,
            run,
            journal,
        } = child.await.unwrap().unwrap();
        // `after` 0: the last page fails; 1: no page, the record fails.
        let result = events::finish(&mut io, &run, &journal, after, ended).await;
        assert_eq!(result, Err(want), "{after}");
    }
}

/// Only EOF ends the stream cleanly: any other read error is no clean end.
#[tokio::test]
async fn only_eof_is_a_clean_end_of_the_stream() {
    struct Failing(std::io::ErrorKind);
    impl tokio::io::AsyncRead for Failing {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            _: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(self.0.into()))
        }
    }
    for (kind, want) in [
        (std::io::ErrorKind::ConnectionReset, Error::Protocol),
        (std::io::ErrorKind::Other, Error::Protocol),
    ] {
        let parent = Parent {
            io: Failing(kind),
            run: run(),
            boundary: SealBoundary::Vm,
            next: 0,
            ended: true,
        };
        assert_eq!(parent.next().await.err(), Some(want), "{kind:?}");
    }
    let (p, c) = duplex(64);
    drop(c);
    let parent = Parent {
        io: p,
        run: run(),
        boundary: SealBoundary::Vm,
        next: 0,
        ended: true,
    };
    assert_eq!(parent.next().await.err(), Some(Error::Disconnected));
}

/// The parent takes one end record, of its run, at its cursor; after it, only EOF.
#[tokio::test]
async fn the_parent_takes_one_end_record_at_its_cursor_then_only_eof() {
    let other = SealRun {
        instance: 4,
        ..run()
    };
    let page = SealEventPage {
        run: run(),
        events: Vec::new(),
        next: 3,
        dropped: 1,
    };
    let record = |run: &SealRun, next| Frame::Ended {
        run: run.clone(),
        code: 3,
        next,
    };
    for (case, frames, ok) in [
        ("at the cursor", vec![record(&run(), 2)], true),
        ("before the cursor", vec![record(&run(), 1)], false),
        ("past the cursor", vec![record(&run(), 3)], false),
        ("another run", vec![record(&other, 2)], false),
        (
            "a page after it",
            vec![record(&run(), 2), Frame::Events(page)],
            false,
        ),
        (
            "a second one",
            vec![record(&run(), 2), record(&run(), 2)],
            false,
        ),
    ] {
        let (p, mut c) = duplex(4096);
        let parent = Parent {
            io: p,
            run: run(),
            boundary: SealBoundary::Jail,
            next: 2,
            ended: false,
        };
        let count = frames.len();
        for frame in &frames {
            send(&mut c, frame).await.unwrap();
        }
        drop(c);
        let mut parent = Some(parent);
        let mut result = Ok(());
        for _ in 0..count {
            match parent.take().unwrap().next().await {
                Ok((next, read)) => {
                    assert_eq!(read, Next::Ended(3), "{case}");
                    parent = Some(next);
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        if ok {
            assert_eq!(result, Ok(()), "{case}");
            let eof = parent.unwrap().next().await;
            assert!(matches!(eof, Err(Error::Disconnected)), "{case}");
        } else {
            assert_eq!(result, Err(Error::Protocol), "{case}");
        }
    }
}
