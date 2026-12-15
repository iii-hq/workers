// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::folder_host::PinId;
use crate::sealed::handoff::packet;
use crate::wire::SealRun;
use std::io::{Read, Write};
use std::thread;
use std::time::Duration;
use uuid::Uuid;

fn attempt() -> ReadAttempt {
    let pin = PinId {
        device: 3,
        inode: 5,
        mount: 7.try_into().unwrap(),
    };
    ReadAttempt::fresh(
        SealRun {
            vm_id: "fixture".into(),
            instance: 1.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        },
        pin,
        PinId { inode: 6, ..pin },
    )
}

fn activation(control: &UnixStream) -> Activation {
    Activation {
        issuer_pid: std::process::id() as _,
        control_cookie: provenance(control).unwrap().1,
    }
}

#[test]
fn same_uid_and_same_pair_creator_do_not_authenticate_another_endpoint() {
    let (control, _server) = UnixStream::pair().unwrap();
    let (unrelated, _other) = UnixStream::pair().unwrap();
    let expected = activation(&control);
    assert!(InstalledProvider::inherited(unrelated, expected).is_err());
    assert!(
        InstalledProvider::inherited(
            control,
            Activation {
                issuer_pid: expected.issuer_pid + 1,
                ..expected
            }
        )
        .is_err()
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Reply {
    Correct,
    BackendUnavailable,
    WrongRun,
    NilLease,
    RevokedView,
    Duplicate,
    LostOwner,
}

// Test protocol peer only: no authority is created and no filesystem is opened.
fn reply(server: &mut UnixStream, mode: Reply, inspect: impl FnOnce(&ReadAttempt)) {
    server
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut header = [0; 8];
    server.read_exact(&mut header).unwrap();
    assert_eq!(&header[..4], b"FHR1");
    let n = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
    assert!((1..=4096).contains(&n));
    let mut bytes = vec![0; n];
    server.read_exact(&mut bytes).unwrap();
    let mut attempt: ReadAttempt = serde_json::from_slice(&bytes).unwrap();
    inspect(&attempt);
    if mode == Reply::WrongRun {
        attempt.run.instance = 2.try_into().unwrap();
    }
    let offer = ReadOffer {
        attempt,
        lease: if mode == Reply::NilLease {
            Uuid::nil()
        } else {
            Uuid::new_v4()
        },
        generation: 1.try_into().unwrap(),
    };
    let bytes = serde_json::to_vec(&offer).unwrap();
    server.write_all(b"FHR1").unwrap();
    server
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .unwrap();
    server.write_all(&bytes).unwrap();
    if matches!(mode, Reply::WrongRun | Reply::NilLease) {
        return;
    }
    let (mut owner, view) = UnixStream::pair().unwrap();
    let fds = [view.as_raw_fd(); 2];
    packet::send(
        server,
        b"V",
        if mode == Reply::Duplicate {
            &fds
        } else {
            &fds[..1]
        },
    )
    .unwrap();
    drop(view);
    if mode == Reply::Duplicate {
        return;
    }
    if mode == Reply::RevokedView {
        owner.shutdown(Shutdown::Both).unwrap();
    }
    let mut ack = [0];
    server.read_exact(&mut ack).unwrap();
    assert_eq!(ack, *b"A");
    if mode == Reply::LostOwner {
        return;
    }
    server.write_all(b"K").unwrap();
    if mode == Reply::Correct {
        owner.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"?");
        owner.write_all(b"note").unwrap();
    }
    // The client retains its control end through use of the view, then drops both.
    assert_eq!(server.read(&mut ack).unwrap(), 0);
    assert_eq!(owner.read(&mut ack).unwrap(), 0);
}

#[test]
fn consumes_one_activation_and_retains_both_endpoints_until_drop() {
    let (control, mut server) = UnixStream::pair().unwrap();
    let record = activation(&control);
    let provider = InstalledProvider::inherited(control, record).unwrap();
    let t = thread::spawn(move || reply(&mut server, Reply::Correct, |_| {}));
    let a = attempt();
    let mut grant = provider.claim().unwrap().obtain(a.clone()).unwrap();
    grant.offer.check_attempt(&a).unwrap();
    assert!(provider.claim().is_err());
    assert_ne!(
        fcntl(&grant.view, FcntlArg::F_GETFD).unwrap() & libc::FD_CLOEXEC,
        0
    );
    grant.view.write_all(b"?").unwrap();
    let mut note = [0; 4];
    grant.view.read_exact(&mut note).unwrap();
    assert_eq!(&note, b"note");
    drop(grant);
    t.join().unwrap();
}

#[test]
fn stale_mismatched_duplicate_or_unconfirmed_grants_never_yield_a_socket() {
    for mode in [
        Reply::WrongRun,
        Reply::NilLease,
        Reply::RevokedView,
        Reply::Duplicate,
        Reply::LostOwner,
    ] {
        let (control, mut server) = UnixStream::pair().unwrap();
        let record = activation(&control);
        let provider = InstalledProvider::inherited(control, record).unwrap();
        let t = thread::spawn(move || reply(&mut server, mode, |_| {}));
        let err = provider.claim().unwrap().obtain(attempt()).err().unwrap();
        assert!(!err.to_string().contains("fixture"));
        assert!(provider.claim().is_err());
        t.join().unwrap();
    }
}

#[test]
fn stale_generation_releases_the_received_control_and_view() {
    let (control, mut server) = UnixStream::pair().unwrap();
    let record = activation(&control);
    let endpoint = InstalledProvider::inherited(control, record).unwrap();
    let t = thread::spawn(move || reply(&mut server, Reply::BackendUnavailable, |_| {}));
    let pending = endpoint.claim().unwrap();
    let err = pending
        .obtain(attempt())
        .unwrap()
        .at_generation(2.try_into().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("stale provider generation"));
    t.join().unwrap();
}

#[tokio::test]
async fn manager_verifies_its_own_pins_and_refuses_before_backend_setup() {
    use crate::wire::{
        SealMount, SealMountKind, WorkerSeal, WorkerSource, WorkerStartSealedRequest,
    };
    use crate::worker_vm::{WorkerVms, vm_id};
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().canonicalize().unwrap();
    let folder = project.join("publisher");
    let source = project.join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let base = project.join("manager");
    let (control, mut server) = UnixStream::pair().unwrap();
    let record = activation(&control);
    let provider = InstalledProvider::inherited(control, record).unwrap();
    let expected_pin = |path: &std::path::Path| {
        let file = std::fs::File::open(path).unwrap();
        PinId::from_pin(&file).unwrap()
    };
    let expected = ReadAttempt::fresh(
        SealRun {
            vm_id: vm_id("notes"),
            ..attempt().run
        },
        expected_pin(&project),
        expected_pin(&folder),
    );
    let enrollment = Enrollment::new(provider, expected.clone(), NonZeroU64::MIN);
    let manager = WorkerVms::new(base, Some("fixture-token".into()), vec![project.clone()])
        .with_folder_provider(enrollment);
    let req = WorkerStartSealedRequest {
        auth: "fixture-token".into(),
        state_key: "notes".into(),
        worker_name: "notes".into(),
        source: WorkerSource::Local {
            host_path: source.to_str().unwrap().into(),
            run_override: Some("true".into()),
        },
        engine_url: "ws://localhost:1".into(),
        build: None,
        env: Default::default(),
        seal: WorkerSeal {
            seal_id: "a".repeat(32).try_into().unwrap(),
            network: vec![],
            mounts: vec![SealMount {
                host_path: folder.to_str().unwrap().into(),
                guest_path: "/notes".into(),
                kind: SealMountKind::Directory,
                read_only: true,
            }],
        },
    };
    let t = thread::spawn(move || {
        reply(&mut server, Reply::BackendUnavailable, |a| {
            assert!(
                a.run == expected.run
                    && a.project == expected.project
                    && a.folder == expected.folder
                    && a != &expected,
                "the adapter must mint its own challenge from the exact reserved run and live pins"
            );
        })
    });
    // No actual backend probe on a developer host. The selector is reached
    // only after the real pins, challenge and reserved generation matched.
    let err = manager
        .tracked_start(
            req,
            || {
                Err(crate::sandbox_daemon::SandboxError::BoundaryUnavailable(
                    "fixture selection refused".into(),
                ))
            },
            |_| panic!("selection refused before spawn"),
        )
        .1
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("fixture selection refused"),
        "{err}"
    );
    t.join().unwrap();
}

#[test]
fn provisioned_owner_serves_live_note_then_owner_loss_closes_the_view() {
    use crate::folder_host::store::Owner;
    let tmp = tempfile::tempdir().unwrap();
    let owner = Owner::provision(&std::fs::File::open(tmp.path()).unwrap()).unwrap();
    let generation = owner.generation().unwrap();
    let (attempt, control, record, task) = owner.issue(attempt().run, generation).unwrap();
    let endpoint = InstalledProvider::inherited(control, record).unwrap();
    // This is the issuer-owned logical namespace, not a claim about a host mount.
    let grant = endpoint
        .claim()
        .unwrap()
        .obtain(attempt)
        .unwrap()
        .at_generation(owner.generation().unwrap())
        .unwrap();
    let publisher = owner.publisher();
    let node = publisher.create(b"note").unwrap();
    let mut socket = grant.view();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    for value in [b"June", b"July"] {
        publisher.write(node, 0, value).unwrap();
        // Existing read-only wire: lookup a name, then read the returned synthetic node.
        socket.write_all(b"\x02\x04note").unwrap();
        let mut entry = [0; 17];
        socket.read_exact(&mut entry).unwrap();
        assert_eq!(entry[0], 0);
        let mut read = vec![4];
        read.extend_from_slice(&entry[1..9]);
        read.extend_from_slice(&0u64.to_be_bytes());
        read.extend_from_slice(&4u32.to_be_bytes());
        socket.write_all(&read).unwrap();
        let mut data = [0; 9];
        socket.read_exact(&mut data).unwrap();
        assert_eq!(&data[..5], &[0, 0, 0, 0, 4]);
        assert_eq!(&data[5..], value);
    }
    drop(owner);
    assert_eq!(socket.read(&mut [0]).unwrap(), 0);
    drop(grant);
    task.join().unwrap().unwrap();
}
