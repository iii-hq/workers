// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Authenticated socketpair and inert boot only: not evidence of a kernel mount.
use super::*;
use crate::folder_host::{PinId, ReadAttempt, ReadOffer, client::Enrollment};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::num::NonZeroU64;
use std::os::{fd::AsRawFd, unix::net::UnixStream as Stream};
use tokio::sync::oneshot;

struct FixtureGrant {
    manager: Arc<WorkerVms>,
    req: WorkerStartSealedRequest,
    interrupt: Stream,
    draining: oneshot::Receiver<()>,
    drained: std::sync::mpsc::Sender<bool>,
}

fn enrolled(f: &Fixture, expected_instance: NonZeroU64) -> FixtureGrant {
    let path = f.root.join("publisher");
    std::fs::create_dir(&path).unwrap();
    let mut req = f.req("notes", Some(("publisher", true)), true);
    req.seal.mounts[0].kind = SealMountKind::Directory;
    req.seal.mounts[0].guest_path = "/notas".into();
    let pin = |p: &Path| PinId::from_pin(&File::open(p).unwrap()).unwrap();
    let binding = ReadAttempt::fresh(
        SealRun {
            vm_id: vm_id(&req.state_key),
            instance: expected_instance,
            seal_id: req.seal.seal_id.clone(),
        },
        pin(&f.root),
        pin(&path),
    );
    let (mut host, view) = Stream::pair().unwrap();
    let interrupt = host.try_clone().unwrap();
    let (drain, draining) = oneshot::channel();
    let (drained, finish) = std::sync::mpsc::channel();
    let provider = Enrollment::fixture(binding.clone(), NonZeroU64::MIN, move |mut ctrl| {
        ctrl.set_read_timeout(Some(LIMIT))?;
        host.set_read_timeout(Some(LIMIT))?;
        let mut header = [0; 8];
        ctrl.read_exact(&mut header)?;
        assert_eq!(&header[..4], b"FHR1");
        let n = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
        assert!((1..=4096).contains(&n));
        let mut body = vec![0; n];
        ctrl.read_exact(&mut body)?;
        let attempt: ReadAttempt = serde_json::from_slice(&body)?;
        assert!(
            attempt.run == binding.run
                && attempt.project == binding.project
                && attempt.folder == binding.folder
                && attempt != binding
        );
        let offer = ReadOffer {
            attempt,
            lease: uuid::Uuid::new_v4(),
            generation: NonZeroU64::MIN,
        };
        ctrl.write_all(&frame(&offer))?;
        handoff::packet::send(&ctrl, b"V", &[view.as_raw_fd()])?;
        drop(view);
        let mut byte = [0];
        ctrl.read_exact(&mut byte)?;
        assert_eq!(&byte, b"A");
        ctrl.write_all(b"K")?;
        host.read_exact(&mut byte)?;
        assert_eq!(&byte, b"?");
        host.write_all(b"note")?;
        assert_eq!(ctrl.read(&mut byte)?, 0);
        assert_eq!(host.read(&mut byte)?, 0);
        let _ = drain.send(());
        if finish.recv_timeout(LIMIT) == Ok(true) {
            Ok(())
        } else {
            Err(io::Error::other("fixture issuer did not confirm drain"))
        }
    })
    .unwrap();
    let manager = WorkerVms::new(
        f.root.join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    )
    .with_folder_provider(provider);
    FixtureGrant {
        manager: Arc::new(manager),
        req,
        interrupt,
        draining,
        drained,
    }
}

fn frame(value: &impl serde::Serialize) -> Vec<u8> {
    let bytes = serde_json::to_vec(value).unwrap();
    [
        b"FHR1".as_slice(),
        &(bytes.len() as u32).to_be_bytes(),
        &bytes,
    ]
    .concat()
}
async fn response<T: serde::de::DeserializeOwned>(s: &mut UnixStream) -> io::Result<T> {
    let mut magic = [0; 4];
    s.read_exact(&mut magic).await?;
    assert_eq!(&magic, b"FHR1");
    let n = s.read_u32().await? as usize;
    assert!((1..=4096).contains(&n));
    let mut body = vec![0; n];
    s.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

#[tokio::test]
async fn wrong_reserved_run_never_selects_or_spawns() {
    let f = Fixture::new();
    let g = enrolled(&f, 2.try_into().unwrap());
    let error = g
        .manager
        .start_sealed_with(
            g.req,
            || panic!("unproven run selected"),
            |_| panic!("unproven run spawned"),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, SandboxError::BoundaryUnavailable(_)));
    assert!(g.manager.slot(&vm_id("notes")).is_err());
}

#[tokio::test]
async fn loss_or_cancellation_at_release_never_publishes() {
    if !isolated("folders::loss_or_cancellation_at_release_never_publishes") {
        return;
    }
    for cancel in [false, true] {
        tokio::time::timeout(LIMIT, async {
            let f = Fixture::new();
            let g = enrolled(&f, NonZeroU64::MIN);
            let gate = f.listener("gate");
            let mut start = launch(&g.manager, &g.req, &gate);
            let mut peer = gate_while(&gate, &[2], &mut start, SandboxError::code).await;
            let vm = booted("notes", g.manager.slot(&vm_id("notes")).unwrap()).unwrap();
            let mut ended = vm.ended.subscribe();
            if cancel {
                start.abort();
            } else {
                g.interrupt.shutdown(Shutdown::Both).unwrap();
                let _ = peer.write_u8(b'R').await;
            }
            g.draining.await.unwrap();
            assert!(!vm.sealed.as_ref().unwrap().ready());
            assert!(ended.borrow().is_none());
            g.drained.send(true).unwrap();
            if cancel {
                assert!(start.await.unwrap_err().is_cancelled());
            } else {
                assert!(start.await.unwrap().is_err());
            }
            ended.wait_for(Option::is_some).await.unwrap();
            assert!(vm.reaped.load(Ordering::SeqCst));
        })
        .await
        .unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Stop,
    WrongRun,
    WrongAuth,
    Malformed,
    LostAdmin,
    LostProvider,
    LostDelivery,
    FailedDrain,
    MissingUnmount,
    CancelExchange,
    RejectWrite,
}

#[tokio::test]
async fn private_fhr1_receipts_require_the_exact_live_run_and_two_confirmed_exits() {
    if !isolated(
        "folders::private_fhr1_receipts_require_the_exact_live_run_and_two_confirmed_exits",
    ) {
        return;
    }
    for case in [
        Case::Stop,
        Case::WrongRun,
        Case::WrongAuth,
        Case::Malformed,
        Case::LostAdmin,
        Case::LostProvider,
        Case::LostDelivery,
        Case::FailedDrain,
        Case::MissingUnmount,
        Case::CancelExchange,
        Case::RejectWrite,
    ] {
        tokio::time::timeout(LIMIT, async {
            let f = Fixture::new();
            let g = enrolled(&f, NonZeroU64::MIN);
            let gate = f.listener("gate");
            let name = f.tmp.path().join("gate");
            let (mut admin, parent) = UnixStream::pair().unwrap();
            let (mut delivery, output) = UnixStream::pair().unwrap();
            let manager = g.manager.clone();
            let req = g.req.clone();
            let mut service = tokio::spawn(async move { manager.private_folder_exchange(req, parent, output, || Ok(SealBoundary::Jail), |ends| {
                let mut cmd = inert_command(ends, &name)?;
                if case == Case::MissingUnmount { cmd.env("PRIVATE_TEST_WITHHOLD_DRAIN", "1"); }
                Ok(cmd)
            }).await });
            let mut peer = gate_while(&gate, &[2], &mut service, io::Error::kind).await;
            assert!(matches!(delivery.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
            peer.write_u8(b'R').await.unwrap();
            let started: WorkerStartSealedResponse = response(&mut delivery).await.unwrap();
            assert_eq!(started.run.instance, NonZeroU64::MIN);
            assert_eq!(started.run.seal_id, g.req.seal.seal_id);
            let vm = booted("notes", g.manager.lookup(&started.run.vm_id, started.run.instance.get()).unwrap()).unwrap();
            let events = query(&g.req, &started.run);
            assert!(g.manager.seal_events(events.clone()).await.is_ok());
            if case == Case::CancelExchange {
                let mut ended = vm.ended.subscribe();
                service.abort();
                assert!(service.await.unwrap_err().is_cancelled());
                g.draining.await.unwrap();
                assert!(ended.borrow().is_none());
                g.drained.send(true).unwrap();
                ended.wait_for(Option::is_some).await.unwrap();
                assert!(vm.reaped.load(Ordering::SeqCst));
                assert!(g.manager.seal_events(events).await.is_err());
                assert_eq!(delivery.read(&mut [0]).await.unwrap(), 0);
                return;
            }
            let mut request = WorkerStopRequest { auth: g.req.auth.clone(), vm_id: started.run.vm_id.clone(), instance: started.run.instance.get(), grace_ms: 0 };
            match case {
                Case::LostAdmin => admin.shutdown().await.unwrap(),
                Case::LostDelivery => delivery.shutdown().await.unwrap(),
                Case::LostProvider => { g.interrupt.shutdown(Shutdown::Both).unwrap(); assert!(g.manager.seal_events(events.clone()).await.is_err()); }
                Case::Malformed => admin.write_all(b"FHR1\0\0\0\x02{}").await.unwrap(),
                _ => {
                    if case == Case::RejectWrite {
                        let sock = delivery.into_std().unwrap();
                        sock.shutdown(Shutdown::Read).unwrap();
                        delivery = UnixStream::from_std(sock).unwrap();
                    }
                    if case == Case::WrongRun { request.instance += 1; }
                    if case == Case::WrongAuth { request.auth = "unrelated".into(); }
                    admin.write_all(&frame(&request)).await.unwrap();
                }
            }
            g.draining.await.unwrap();
            assert!(vm.ended.borrow().is_none());
            assert!(!service.is_finished());
            if case != Case::RejectWrite {
                assert!(matches!(delivery.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
            }
            if case == Case::LostProvider {
                let first = g.manager.stop(request.clone());
                let second = g.manager.stop(request.clone());
                tokio::pin!(first, second);
                assert!(futures::poll!(&mut first).is_pending());
                assert!(futures::poll!(&mut second).is_pending());
                g.drained.send(true).unwrap();
                let error = first.await.unwrap_err().to_string();
                assert!(error.contains("sealed-stop/provider-lost"));
                assert_eq!(second.await.unwrap_err().to_string(), error);
                assert!(vm.ended.borrow().is_some());
                assert_eq!(g.manager.stop(request).await.unwrap_err().to_string(), error);
            } else {
                g.drained.send(case != Case::FailedDrain).unwrap();
            }
            let result = service.await.unwrap();
            assert_eq!(result.is_ok(), case == Case::Stop, "{case:?}: {result:?}");
            if case == Case::Stop {
                let status: WorkerStatus = response(&mut delivery).await.unwrap();
                assert_eq!(status.vm_id, started.run.vm_id);
                assert_eq!(status.instance, started.run.instance.get());
                assert!(matches!(status.state, State::Stopped) && (status.signal.is_some() || status.exit_code.is_some()));
            }
            assert_eq!(delivery.read(&mut [0]).await.unwrap(), 0, "{case:?}: extra receipt");
            assert!(vm.reaped.load(Ordering::SeqCst));
            assert_eq!(vm.ended.borrow().is_none(), matches!(case, Case::FailedDrain | Case::MissingUnmount));
            assert!(g.manager.seal_events(events).await.is_err());
        }).await.unwrap_or_else(|_| panic!("{case:?} timed out"));
    }
}
