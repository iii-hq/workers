// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use std::num::NonZeroU64;

fn mount(host: &str, kind: SealMountKind, read_only: bool) -> SealMount {
    SealMount {
        host_path: host.into(),
        guest_path: format!("/in{host}"),
        kind,
        read_only,
    }
}
fn run() -> SealRun {
    SealRun {
        vm_id: "test".into(),
        instance: NonZeroU64::MIN,
        seal_id: "a".repeat(32).try_into().unwrap(),
    }
}

#[test]
fn the_exact_placement_is_its_own_root_only() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let vms = || WorkerVms::new(dir.path().join("base"), None, vec![dir.path().into()]);
    let placed = vms()
        .with_exact_placement(File::open(&a).unwrap(), a.clone())
        .unwrap();
    assert_eq!(placed.exact_root.as_deref(), Some(a.as_path()));
    assert!(placed.project_placement.is_some());
    let other = vms().with_exact_placement(File::open(&b).unwrap(), a.clone());
    assert_eq!(
        other.err().map(|e| e.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
    // A root names an absolute path of ordinary names only.
    let relative = a.strip_prefix("/").unwrap().to_owned();
    assert!(
        vms()
            .with_exact_placement(File::open(&a).unwrap(), relative)
            .is_err()
    );
    let up = dir.path().join("b/../a");
    assert!(
        vms()
            .with_exact_placement(File::open(&a).unwrap(), up)
            .is_err()
    );
}

#[test]
fn the_run_grants_exactly_the_labels_in_order_and_read_only() {
    let labels = [PathBuf::from("/p/n0"), PathBuf::from("/p/n1")];
    let dir = |p: &str| mount(p, SealMountKind::Directory, true);
    assert!(granted_in_order(&[dir("/p/n0"), dir("/p/n1")], &labels));
    assert!(granted_in_order(&[], &[]));
    assert!(!granted_in_order(&[dir("/p/n1"), dir("/p/n0")], &labels));
    assert!(!granted_in_order(&[dir("/p/n0")], &labels));
    assert!(!granted_in_order(
        &[dir("/p/n0"), dir("/p/n1"), dir("/p/n1")],
        &labels
    ));
    assert!(!granted_in_order(
        &[
            dir("/p/n0"),
            mount("/p/n1", SealMountKind::Directory, false)
        ],
        &labels
    ));
    assert!(!granted_in_order(&[dir("/p/n0/"), dir("/p/n1")], &labels));
}

#[test]
fn more_than_one_publisher_folder_is_refused_before_any_deployment() {
    let dir = tempfile::tempdir().unwrap();
    let vms = || WorkerVms::new(dir.path().join("base"), None, vec![dir.path().into()]);
    let (_, labels) = vms().with_mounted_publishers(0).unwrap();
    assert!(labels.is_empty());
    let refused = vms().with_mounted_publishers(2).err().map(|e| e.kind());
    assert_eq!(refused, Some(io::ErrorKind::Unsupported));
}

#[tokio::test]
async fn several_folders_are_refused_and_none_is_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let vms = WorkerVms::new(dir.path().join("base"), None, vec![dir.path().into()]);
    let (process, _waiter) = Process::new();
    let mut uncertain = true;
    let none = vms
        .verify_read_folders(run(), &[], &mut uncertain, &process)
        .await
        .unwrap();
    assert!(none.is_empty() && !uncertain);
    let (a, b) = (
        mount("/p/n0", SealMountKind::Directory, true),
        mount("/p/n1", SealMountKind::Directory, true),
    );
    let mut uncertain = true;
    let two = vms
        .verify_read_folders(run(), &[&a, &b], &mut uncertain, &process)
        .await;
    assert!(matches!(two, Err(SandboxError::BoundaryUnavailable(_))));
    assert!(!uncertain);
}

#[test]
fn a_folder_without_its_lease_is_never_sent() {
    let (p, _c) = std::os::unix::net::UnixDatagram::pair().unwrap();
    let gone = VerifiedFolder {
        grant: None,
        health: None,
        guest_path: "/in".into(),
    };
    let sent = VerifiedFolder::send_all(std::slice::from_ref(&gone), &p, &run());
    assert_eq!(
        sent.err().map(|e| e.kind()),
        Some(io::ErrorKind::NotConnected)
    );
}
