// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One run with folders and exact files: admission before any host effect,
//! and the order in which the run's grants end.
use super::*;
use crate::folder_host::{PinId, ReadAttempt, client::Enrollment};
use crate::sealed::caps::{MAX_EXACT_FILES, MAX_FOLDERS, SEAL_MOUNT_CAPS};
use std::num::NonZeroU64;
use std::sync::atomic::AtomicUsize;

fn folder(i: usize, read_only: bool) -> SealMount {
    SealMount {
        host_path: format!("/fixture/notes/{i}"),
        guest_path: format!("/notas/{i}"),
        kind: SealMountKind::Directory,
        read_only,
    }
}
fn file(f: &Fixture, i: usize, read_only: bool) -> SealMount {
    SealMount {
        host_path: f.root.join(["a", "b"][i % 2]).to_str().unwrap().into(),
        guest_path: format!("/data/f{i}"),
        kind: SealMountKind::File,
        read_only,
    }
}
/// A provider that is never claimed: admission ends before any lease.
fn unclaimed_provider(f: &Fixture) -> Enrollment {
    let pin = |p: &Path| PinId::from_pin(&File::open(p).unwrap()).unwrap();
    let run = SealRun {
        vm_id: vm_id("mixed"),
        instance: NonZeroU64::MIN,
        seal_id: "c".repeat(32).try_into().unwrap(),
    };
    let attempt = ReadAttempt::fresh(run, pin(&f.root), pin(&f.root.join("src")));
    Enrollment::fixture(attempt, NonZeroU64::MIN, |_| Ok(())).unwrap()
}

/// Starts `mounts` with `boundary`; never spawns. Returns the refusal and how
/// many times the boundary was selected.
async fn refused(
    vms: &WorkerVms,
    f: &Fixture,
    mounts: Vec<SealMount>,
    scoped: bool,
    boundary: SealBoundary,
) -> (SandboxError, usize) {
    let mut req = f.req("mixed", None, scoped);
    req.seal.mounts = mounts;
    let selections = Arc::new(AtomicUsize::new(0));
    let counted = selections.clone();
    let error = vms
        .start_sealed_with(
            req,
            move || {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(boundary)
            },
            |_| panic!("boot descriptors created for a refused seal"),
        )
        .await
        .unwrap_err();
    assert!(vms.slot(&vm_id("mixed")).is_err());
    // No staging or reservation: at most the empty state directory.
    assert!(std::fs::read_dir(&vms.base).map_or(true, |mut d| d.next().is_none()));
    (error, selections.load(Ordering::SeqCst))
}

#[tokio::test]
async fn caps_are_checked_before_any_other_admission() {
    let f = Fixture::new();
    let vms = WorkerVms::new(
        f.root.join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    )
    .with_folder_provider(unclaimed_provider(&f));
    let files = |n| (0..n).map(|i| file(&f, i, i % 2 == 0)).collect::<Vec<_>>();
    let folders = |k| (0..k).map(|i| folder(i, true)).collect::<Vec<_>>();
    for mounts in [
        files(MAX_EXACT_FILES + 1),
        folders(MAX_FOLDERS + 1),
        [folders(MAX_FOLDERS + 1), files(1)].concat(),
        [folders(1), files(MAX_EXACT_FILES + 1)].concat(),
        // Above the caps, even a writable folder or a scoped writable
        // file is first refused by the caps.
        [vec![folder(0, false)], files(MAX_EXACT_FILES + 1)].concat(),
    ] {
        for (scoped, boundary) in [(false, SealBoundary::Vm), (true, SealBoundary::Jail)] {
            let (error, selected) = refused(&vms, &f, mounts.clone(), scoped, boundary).await;
            assert!(
                matches!(&error, SandboxError::BoundaryUnavailable(r) if r == SEAL_MOUNT_CAPS),
                "{error}"
            );
            assert_eq!(selected, 0);
        }
    }
}

/// 0, 1 or K folders with 0 or N files, on the VM and the jail. The fixture
/// has no exact placement, so every set with files ends at the exact-file
/// admission, after the boundary check for a run without folders and before
/// any selection for a run with them. Directories without a provider, or
/// with one writable folder, keep today's refusals.
#[tokio::test]
async fn mixed_admission_matrix() {
    let f = Fixture::new();
    let plain = f.manager();
    let provided = WorkerVms::new(
        f.root.join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    )
    .with_folder_provider(unclaimed_provider(&f));
    let placement =
        || SandboxError::SourceRejected(MountError::IneligiblePlacement.to_string()).to_string();
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        for k in [0, 1, 3, MAX_FOLDERS] {
            for n in [0, 2, MAX_EXACT_FILES] {
                if k + n == 0 {
                    continue;
                }
                let mut mounts: Vec<_> = (0..k).map(|i| folder(i, true)).collect();
                mounts.extend((0..n).map(|i| file(&f, i, i % 2 == 0)));
                // Without a provider no directory is a folder.
                if k > 0 {
                    let (error, selected) =
                        refused(&plain, &f, mounts.clone(), false, boundary).await;
                    let SandboxError::BoundaryUnavailable(reason) = &error else {
                        panic!("{error}")
                    };
                    assert_eq!(
                        reason,
                        &MountError::DirectoryAuthorityUnavailable.to_string()
                    );
                    assert_eq!(selected, 0);
                    // One writable folder among K: S305, or a scope refusal.
                    let mut writable = mounts.clone();
                    writable[k - 1].read_only = false;
                    for scoped in [false, true] {
                        let (error, selected) =
                            refused(&provided, &f, writable.clone(), scoped, boundary).await;
                        match (scoped, &error) {
                            (true, SandboxError::ScopeRefused(_)) => (),
                            (false, SandboxError::BoundaryUnavailable(r))
                                if r == &MountError::WritableDirectory.to_string() => {}
                            _ => panic!("{error}"),
                        }
                        assert_eq!(selected, 0);
                    }
                }
                if n == 0 {
                    continue; // Folders alone go on to the leases (folders.rs).
                }
                let (error, selected) = refused(&provided, &f, mounts, false, boundary).await;
                assert_eq!(error.to_string(), placement(), "{k} folders, {n} files");
                // With folders, the boundary is selected after every lease.
                assert_eq!(selected, usize::from(k == 0));
            }
        }
    }
}

#[test]
fn folders_are_every_directory_only_when_all_are_read_only_and_leased() {
    let f = Fixture::new();
    let mounts = [
        folder(0, true),
        file(&f, 0, true),
        folder(1, true),
        file(&f, 1, false),
    ];
    let (folders, files) = admitted_mounts(&mounts, true);
    assert_eq!(
        folders
            .iter()
            .map(|m| m.guest_path.as_str())
            .collect::<Vec<_>>(),
        ["/notas/0", "/notas/1"]
    );
    assert_eq!(
        files
            .iter()
            .map(|m| m.guest_path.as_str())
            .collect::<Vec<_>>(),
        ["/data/f0", "/data/f1"]
    );
    // Without a provider, or with one writable folder, every mount stays a
    // file grant: the file-grant check refuses the directories.
    let mut writable = mounts.clone();
    writable[2].read_only = false;
    for (set, provider) in [(&mounts, false), (&writable, true)] {
        let (folders, files) = admitted_mounts(set, provider);
        assert!(folders.is_empty());
        assert_eq!(files.len(), 4);
    }
    // The jail and the VM both take the exact files of a mix.
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        assert!(takes_files(boundary, &files).is_ok());
        assert!(takes_files(boundary, &[]).is_ok());
    }
    let refused = takes_files(SealBoundary::Jail, &mounts).unwrap_err();
    assert!(
        matches!(&refused, SandboxError::BoundaryUnavailable(r) if r == EXACT_FILES_NEED_VM),
        "{refused}"
    );
    assert!(takes_files(SealBoundary::Vm, &mounts).is_ok());
}

#[tokio::test]
async fn the_owner_drains_before_the_folders_in_index_order_and_every_step_runs() {
    // (the owner drains, the folder that does not, expected outcome)
    for (owner_drains, stuck) in [
        (true, None),
        (false, None),
        (true, Some(1)),
        (false, Some(0)),
    ] {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut owner = Some(LoggedGrant::new("owner", owner_drains, &log));
        let mut folders: Vec<_> = (0..3)
            .map(|i| LoggedGrant::new(i.to_string(), stuck != Some(i), &log))
            .collect();
        let drained = drain_in_order(&mut owner, &mut folders).await;
        assert_eq!(drained, owner_drains && stuck.is_none());
        assert_eq!(
            *log.lock().unwrap(),
            ["drain owner", "drain 0", "drain 1", "drain 2"]
        );
        // A drained owner is released; an undrained one stays for retention.
        assert_eq!(owner.is_some(), !owner_drains);
    }
    // Folders alone, or the owner alone.
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut none: Option<LoggedGrant> = None;
    let mut folders = vec![LoggedGrant::new("0", true, &log)];
    assert!(drain_in_order(&mut none, &mut folders).await);
    let mut owner = Some(LoggedGrant::new("owner", true, &log));
    assert!(drain_in_order(&mut owner, &mut Vec::<LoggedGrant>::new()).await);
    assert_eq!(*log.lock().unwrap(), ["drain 0", "drain owner"]);
}

/// Provider loss in one of K folders, escalation or a VM stop: every
/// folder and the owner end at once.
#[test]
fn an_unordered_end_reaches_every_grant() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let owner = LoggedGrant::new("owner", true, &log);
    let folders: Vec<_> = (0..MAX_FOLDERS)
        .map(|i| LoggedGrant::new(i.to_string(), true, &log))
        .collect();
    invalidate_all(Some(&owner), &folders);
    let mut expected = vec!["end owner".to_string()];
    expected.extend((0..MAX_FOLDERS).map(|i| format!("end {i}")));
    assert_eq!(*log.lock().unwrap(), expected);
    log.lock().unwrap().clear();
    invalidate_all(None::<&LoggedGrant>, &folders[..1]);
    assert_eq!(*log.lock().unwrap(), ["end 0"]);
}
