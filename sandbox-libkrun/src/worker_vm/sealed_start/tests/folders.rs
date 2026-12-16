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
    enrolled_at(f, expected_instance, false)
}
fn enrolled_at(f: &Fixture, expected_instance: NonZeroU64, pre_spawn: bool) -> FixtureGrant {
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
        if !pre_spawn {
            host.read_exact(&mut byte)?;
            assert_eq!(&byte, b"?");
            host.write_all(b"note")?;
        }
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
#[ignore = "rev 3: the publisher lease goes; remove with `VerifiedFolder` (E)"]
async fn manager_control_selection_failure_holds_generation_until_issuer_drain() {
    for confirm in [true, false] {
        let f = Fixture::new();
        let g = enrolled_at(&f, NonZeroU64::MIN, true);
        let stop = WorkerStopRequest {
            auth: g.req.auth.clone(),
            vm_id: vm_id(&g.req.state_key),
            instance: 1,
            grace_ms: 0,
        };
        let (p, start) = g.manager.tracked_start(
            g.req,
            || Err(boot_error("fixture selection")),
            |_| panic!("must not spawn"),
        );
        tokio::time::timeout(LIMIT, g.draining)
            .await
            .unwrap()
            .unwrap();
        drop(start);
        let mut waiting = Box::pin(g.manager.stop(stop.clone()));
        assert!(futures::poll!(&mut waiting).is_pending());
        assert!(mount_claims::launch_key(&g.manager.base, &stop.vm_id, None).is_err());
        g.drained.send(confirm).unwrap();
        let first = waiting.await;
        let late = g.manager.stop(stop.clone()).await;
        assert_eq!(first.is_ok(), confirm);
        assert_eq!(p.wait().await.is_ok(), confirm);
        assert_eq!(
            mount_claims::launch_key(&g.manager.base, &stop.vm_id, None).is_ok(),
            confirm
        );
        match (first, late) {
            (Ok(a), Ok(b)) => assert_eq!(
                serde_json::to_value(a).unwrap(),
                serde_json::to_value(b).unwrap()
            ),
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            _ => panic!("stop completion changed"),
        }
    }
}

#[tokio::test]
async fn manager_control_never_polled_response_cancels_without_reserving() {
    let f = Fixture::new();
    let manager = f.manager();
    let (process, start) = manager.tracked_start(
        f.req("notes", None, false),
        || panic!("selected after cancellation"),
        |_| panic!("unexpected spawn"),
    );
    drop(start);
    process.wait().await.unwrap();
    process.wait().await.unwrap();
    assert!(!manager.base.exists());
}

#[test]
fn manager_control_wrong_project_fd_is_rejected() {
    let f = Fixture::new();
    let manager = WorkerVms::new(f.root.join("manager"), None, vec![f.root.clone()]);
    assert!(
        manager
            .with_exact_project(File::open(f.root.join("src")).unwrap())
            .is_err()
    );
}

#[tokio::test]
async fn source_pin_and_file_pin_failures_have_distinct_hints() {
    use crate::sealed::start_failure::StartCode;
    for extra_root in [true, false] {
        let f = Fixture::new();
        let other = mount_claims::fixture::area();
        let mut roots = vec![f.root.clone()];
        if extra_root {
            roots.push(other.path().into());
        }
        let manager = WorkerVms::new(f.root.join("manager"), Some(TOKEN.into()), roots);
        let (p, start) = manager.tracked_start(
            f.req("notes", Some(("absent", true)), false),
            || Ok(SealBoundary::Vm),
            |_| panic!("pin refusal must precede spawn"),
        );
        assert!(start.await.is_err());
        assert_eq!(
            p.start_hint(),
            if extra_root {
                StartCode::SourceAdmission
            } else {
                StartCode::FileGrant
            }
        );
        p.wait().await.unwrap();
    }
}

#[tokio::test]
async fn manager_control_exact_pins_used_once_and_placement_lock_retained() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let state = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap();
    mount_claims::fixture::directory(state.path().join("manager"));
    let req = f.req("notes", Some(("a", false)), false);
    std::fs::set_permissions(f.root.join("a"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let manager = WorkerVms::new(
        state.path().join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    );
    let admit = |m: &WorkerVms| {
        let mounts = &req.seal.mounts;
        m.pin_grants(
            BootFileGrants::check(mounts, MountAuthority::Project).unwrap(),
            &f.root.join("src"),
            !mounts.is_empty(),
            &Process::new().0,
        )
    };
    assert!(admit(&manager).is_err());
    let manager = manager
        .with_exact_project(File::open(&f.root).unwrap())
        .unwrap();
    let (_, Pins::Exact(set)) = admit(&manager).unwrap() else {
        panic!("expected eligible files")
    };
    assert!(admit(&manager).is_err());
    let labels = [f.root.join("a")];
    let reservation = manager
        .reserve_sealed_generation(
            &req.auth,
            &req.state_key,
            mount_claims::ReservationPins::Eligible(&set),
            &labels,
            None,
        )
        .unwrap();
    let (_, mode, fd) = set.slots().next().unwrap();
    assert_eq!(mode, iii_filesystem::GrantMode::ReadWrite);
    let (owner, _channels) =
        crate::sealed::exact_file::Owner::new([1; 32], vec![(fd.try_clone().unwrap(), mode)])
            .unwrap();
    let mut grants = LaunchGrants {
        pins: Pins::Exact(set),
        exact: Some(Arc::new(owner)),
        folders: None,
        tree: None,
    };
    assert!(grants.drain().await);
    assert!(admit(&manager).is_err());
    drop(grants);
    drop(reservation);
    assert!(admit(&manager).is_ok());
}

#[tokio::test]
async fn manager_control_cancellation_during_staging_waits_for_owner() {
    let f = Fixture::new();
    let manager = f.manager();
    let req = f.req("notes", None, false);
    let key = vm_id(&req.state_key);
    let (entered, staging) = oneshot::channel();
    let (finish, resume) = oneshot::channel();
    let (process, response) = manager.tracked_start(
        req,
        || Ok(SealBoundary::Jail),
        |_| panic!("spawned after stage cancellation"),
    );
    *process.staging_gate.lock().unwrap() = Some((entered, resume));
    staging.await.unwrap();
    drop(response);
    let mut wait = Box::pin(process.wait());
    assert!(futures::poll!(&mut wait).is_pending());
    assert!(mount_claims::launch_key(&manager.base, &key, None).is_err());
    finish.send(()).unwrap();
    wait.await.unwrap();
    assert!(mount_claims::launch_key(&manager.base, &key, None).is_ok());
    assert!(!manager.base.read_dir().unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .as_encoded_bytes()
            .starts_with(b".sealed-stage-")
    }));
}

#[tokio::test]
#[ignore = "rev 3: the publisher lease goes; remove with `VerifiedFolder` (E)"]
async fn manager_control_unconfirmed_admission_never_releases_marker() {
    let f = Fixture::new();
    let folder = f.root.join("publisher");
    std::fs::create_dir(&folder).unwrap();
    let mut req = f.req("notes", Some(("publisher", true)), false);
    req.seal.mounts[0].kind = SealMountKind::Directory;
    let key = vm_id(&req.state_key);
    let pin = |p: &Path| PinId::from_pin(&File::open(p).unwrap()).unwrap();
    let binding = ReadAttempt::fresh(
        SealRun {
            vm_id: key.clone(),
            instance: NonZeroU64::MIN,
            seal_id: req.seal.seal_id.clone(),
        },
        pin(&f.root),
        pin(&folder),
    );
    let (entered, admission) = oneshot::channel();
    let provider = Enrollment::fixture(binding, NonZeroU64::MIN, move |mut ctrl| {
        ctrl.set_read_timeout(Some(LIMIT))?;
        ctrl.read_exact(&mut [0; 1])?;
        let _ = entered.send(());
        std::io::copy(&mut ctrl, &mut std::io::sink())?;
        Ok(())
    })
    .unwrap();
    let manager = WorkerVms::new(
        f.root.join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    )
    .with_folder_provider(provider);
    let (process, response) = manager.tracked_start(
        req,
        || panic!("selected without admission"),
        |_| panic!("unexpected spawn"),
    );
    admission.await.unwrap();
    drop(response);
    let first = tokio::time::timeout(LIMIT, process.wait())
        .await
        .unwrap()
        .unwrap_err();
    assert!(first.to_string().contains("preparation-unconfirmed"));
    assert_eq!(
        first.to_string(),
        process.wait().await.unwrap_err().to_string()
    );
    assert!(mount_claims::launch_key(&manager.base, &key, None).is_err());
}

#[tokio::test]
#[ignore = "rev 3: the publisher lease goes; remove with `VerifiedFolder` (E)"]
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
#[ignore = "rev 3: the publisher lease goes; remove with `VerifiedFolder` (E)"]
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
#[ignore = "rev 3: the publisher lease goes; remove with `VerifiedFolder` (E)"]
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
            let mut service = tokio::spawn(async move { manager.private_folder_exchange(req, parent, output, || Ok(SealBoundary::Jail), move |ends| {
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
