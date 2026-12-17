// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One run with folders and exact files (R7 rev 3): admission before any
//! host effect, and the order in which the run's grants end.
use super::*;
use std::sync::atomic::AtomicUsize;

/// Folder `i` under the fixture's project root.
fn folder(f: &Fixture, i: usize, read_only: bool) -> SealMount {
    SealMount {
        host_path: f.root.join(format!("notes/{i}")).to_str().unwrap().into(),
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

/// Starts `mounts` with `boundary`; never spawns. Returns the refusal and how
/// many times the boundary was selected.
async fn refused(
    vms: &WorkerVms,
    f: &Fixture,
    mounts: Vec<SealMount>,
    boundary: SealBoundary,
) -> (SandboxError, usize) {
    let mut req = f.req("mixed", None, false);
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

/// No caps (R1, R2): K folders, read-only, writable or both, with N exact
/// files, on the VM and the jail. Each run passes folder admission (rev
/// 3.3: before selection) and selects its boundary once. Rev 3.4: the host
/// folder rules admit the files; the first refusal is the write
/// reservation's control (this fixture's adapter state is not a trusted
/// directory), before any proxy or process. No grant count is refused.
#[tokio::test]
async fn mixed_admission_matrix() {
    let f = Fixture::new();
    for i in 0..40 {
        std::fs::create_dir_all(f.root.join(format!("notes/{i}"))).unwrap();
    }
    let vms = f.manager();
    let placement = |_| {
        SandboxError::SourceRejected(
            "a writable scope or a folder above it is owned by another user, \
             is writable by group or others, or is a link or special file"
                .into(),
        )
        .to_string()
    };
    // n = 1500 needs a hard RLIMIT_NOFILE of 2n + k + 256: skip it on a
    // host below that (the refusal has its own test).
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        for k in [0, 1, 3, 40] {
            for modes in [[true, true], [false, false], [true, false]] {
                for n in [2, 1500] {
                    if limit.rlim_max < (2 * n + k + 256) as u64 {
                        continue;
                    }
                    let mut mounts: Vec<_> = (0..k).map(|i| folder(&f, i, modes[i % 2])).collect();
                    mounts.extend((0..n).map(|i| file(&f, i, i % 2 == 0)));
                    let (error, selected) = refused(&vms, &f, mounts, boundary).await;
                    assert_eq!(error.to_string(), placement(n), "{k} folders, {n} files");
                    assert_eq!(selected, 1);
                }
            }
        }
    }
}

/// Rev 3.3: folder admission refuses before backend selection.
#[tokio::test]
async fn a_folder_is_admitted_before_selection() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.root.join("notes/0")).unwrap();
    let vms = f.manager();
    for (i, files) in [(1, 0), (1, 2)] {
        let mut mounts = vec![folder(&f, 0, true), folder(&f, i, false)];
        mounts.extend((0..files).map(|j| file(&f, j, true)));
        let (error, selected) = refused(&vms, &f, mounts, SealBoundary::Vm).await;
        assert!(matches!(error, SandboxError::SourceRejected(_)), "{error}");
        assert_eq!(selected, 0);
    }
}

/// Rev 3.4: on the managed route (no placement) the host folder rules admit
/// the exact files before backend selection, as the folders.
#[tokio::test]
async fn managed_exact_files_are_admitted_before_selection() {
    let f = Fixture::new();
    let mut missing = file(&f, 0, true);
    missing.host_path = f.root.join("missing").to_str().unwrap().into();
    for mounts in [vec![missing.clone()], vec![file(&f, 1, true), missing]] {
        let (error, selected) = refused(&f.manager(), &f, mounts, SealBoundary::Vm).await;
        assert!(
            !matches!(error, SandboxError::BoundaryUnavailable(_)),
            "{error}"
        );
        assert_eq!(selected, 0, "{error}");
    }
}

/// Folders alone, read-only and writable, reach the boot child with one
/// stream. The unit tests' `start_folder_proxy` runs the fake proxy; staging
/// uses the isolated synthetic artifact.
#[tokio::test]
async fn folders_alone_start_one_proxy_and_reach_the_boot_child() {
    if !isolated("mixed::folders_alone_start_one_proxy_and_reach_the_boot_child") {
        return;
    }
    let f = Fixture::new();
    let vms = f.manager();
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        let dirs: Vec<_> = (0..3)
            .map(|i| {
                let dir = f.root.join(format!("folder{i}"));
                std::fs::create_dir_all(&dir).unwrap();
                dir
            })
            .collect();
        let mut req = f.req("mixed", None, false);
        req.seal.mounts = dirs
            .iter()
            .enumerate()
            .map(|(i, dir)| SealMount {
                host_path: dir.to_str().unwrap().into(),
                guest_path: format!("/notas/{i}"),
                kind: SealMountKind::Directory,
                read_only: i != 1,
            })
            .collect();
        let reached = Arc::new(AtomicUsize::new(0));
        let counted = reached.clone();
        let error = vms
            .start_sealed_with(
                req,
                move || Ok(boundary),
                move |_| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Err(io::Error::other("no boot child in this test"))
                },
            )
            .await
            .unwrap_err();
        assert_eq!(reached.load(Ordering::SeqCst), 1, "{error}");
    }
}

#[test]
fn every_directory_is_a_folder_in_its_own_mode() {
    let f = Fixture::new();
    let mounts = [
        folder(&f, 0, true),
        file(&f, 0, true),
        folder(&f, 1, false),
        file(&f, 1, false),
    ];
    let (folders, files) = admitted_mounts(&mounts);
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
    let slots = folder_slots(&folders);
    assert_eq!(
        slots
            .iter()
            .map(|s| (s.guest_path.as_str(), s.read_only))
            .collect::<Vec<_>>(),
        [("/notas/0", true), ("/notas/1", false)]
    );
    // The jail and the VM both take the exact files of a mix; the jail
    // never takes a raw directory as a file grant.
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        assert!(takes_files(boundary, &files).is_ok());
        assert!(takes_files(boundary, &[]).is_ok());
    }
    let refused = takes_files(SealBoundary::Jail, &mounts).unwrap_err();
    assert!(
        matches!(&refused, SandboxError::BoundaryUnavailable(r) if r == EXACT_FILES_NEED_VM),
        "{refused}"
    );
}

/// The ordered end (the jail, after the drain witness): the exact owner,
/// then the folder proxy. Both are attempted; drained only if both are.
#[tokio::test]
async fn the_owner_drains_before_the_proxy_and_both_are_attempted() {
    for (owner_drains, proxy_drains) in [(true, true), (false, true), (true, false), (false, false)]
    {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut owner = LoggedGrant::new("owner", owner_drains, &log);
        let mut proxy = LoggedGrant::new("proxy", proxy_drains, &log);
        let drained = drain_in_order(&mut owner, &mut proxy).await;
        assert_eq!(drained, owner_drains && proxy_drains);
        assert_eq!(*log.lock().unwrap(), ["drain owner", "drain proxy"]);
    }
}

/// A drained owner is released, so a retained set never drains it twice;
/// an absent grant counts as drained.
#[tokio::test]
async fn a_drained_owner_is_released_and_an_absent_grant_is_drained() {
    let (owner, _channels) = crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
    let mut exact = Some(Arc::new(owner));
    let mut folders: Option<proxy::FolderProxy> = None;
    assert!(drain_in_order(&mut exact, &mut folders).await);
    assert!(exact.is_none());
    assert!(drain_in_order(&mut exact, &mut folders).await);
}

/// Provider loss, escalation or a VM stop: the owner and the proxy end at
/// once, before any wait.
#[test]
fn an_unordered_end_reaches_every_grant() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut owner = LoggedGrant::new("owner", true, &log);
    let mut proxy = LoggedGrant::new("proxy", true, &log);
    invalidate_all(&mut owner, &mut proxy);
    assert_eq!(*log.lock().unwrap(), ["end owner", "end proxy"]);
    let mut none: Option<Arc<crate::sealed::exact_file::Owner>> = None;
    let mut folders: Option<proxy::FolderProxy> = None;
    invalidate_all(&mut none, &mut folders);
}
