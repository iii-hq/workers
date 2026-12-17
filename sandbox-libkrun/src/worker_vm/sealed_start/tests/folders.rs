// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The private manager's exact-file admission and its preparation lifecycle.
use super::*;
use tokio::sync::oneshot;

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
        // Rev 3.4: the managed route admits the files before selection, so
        // the source case has an existing file.
        let file = if extra_root { "a" } else { "absent" };
        let (p, start) = manager.tracked_start(
            f.req("notes", Some((file, true)), false),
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

/// `III_SANDBOX_PROJECT_ROOT`: Compose sends the project and its package
/// cache (two or more roots). The source is in the package root; the exact
/// file is in the project root.
#[tokio::test]
async fn the_project_root_admits_mounts_among_many_roots() {
    let f = Fixture::new();
    let cache = mount_claims::fixture::area();
    let packages = cache.path().canonicalize().unwrap();
    let pkg = packages.join("pkg");
    std::fs::create_dir(&pkg).unwrap();
    std::fs::copy(
        f.root.join("src/iii.worker.yaml"),
        pkg.join("iii.worker.yaml"),
    )
    .unwrap();
    std::fs::write(packages.join("p"), b"package file").unwrap();
    let state = mount_claims::fixture::area();
    let roots = vec![f.root.clone(), packages.clone()];
    let manager = |project: Option<PathBuf>| {
        WorkerVms::new(
            state.path().join("manager"),
            Some(TOKEN.into()),
            roots.clone(),
        )
        .with_project_root(project)
    };
    let file = |path: PathBuf| SealMount {
        host_path: path.to_str().unwrap().into(),
        guest_path: "/grant".into(),
        kind: SealMountKind::File,
        read_only: true,
    };
    let process = Process::new().0;
    let admit = async |m: &WorkerVms, grant: PathBuf| {
        let mounts = [file(grant)];
        m.pin_grants(
            BootFileGrants::check(&mounts, MountAuthority::Project).unwrap(),
            &pkg,
            true,
            None,
            &process,
        )
        .await
        .map(|(_, pins)| matches!(pins, Pins::Exact(_)))
    };
    let refused = |result: Result<bool, SandboxError>, why: &str| match result {
        Err(SandboxError::SourceRejected(m)) => assert!(m.contains(why), "{m}"),
        other => panic!(
            "expected S501 ({why}), got {:?}",
            other.map_err(|e| e.to_string())
        ),
    };
    let with_project = manager(Some(f.root.clone()));
    assert!(admit(&with_project, f.root.join("a")).await.unwrap());
    refused(
        admit(&with_project, packages.join("p")).await,
        "III_SANDBOX_PROJECT_ROOT when it is set",
    );
    refused(
        admit(&manager(Some(f.root.join("src"))), f.root.join("a")).await,
        "III_SANDBOX_PROJECT_ROOT is not a host root",
    );
    // Unset: two roots and a mount are refused, as before.
    refused(
        admit(&manager(None), f.root.join("a")).await,
        "not a child of the trusted project root",
    );
}

/// B3: a sealed Compose package with read-only and writable folders and an
/// exact file. The proxy hides `.iii/workers` and the package by identity.
#[tokio::test]
async fn a_package_source_takes_folders_and_files() {
    use std::os::unix::fs::MetadataExt;
    let f = Fixture::new();
    let workers = f.root.join(".iii/workers");
    let pkg = workers.join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::copy(
        f.root.join("src/iii.worker.yaml"),
        pkg.join("iii.worker.yaml"),
    )
    .unwrap();
    for dir in ["ro", "rw"] {
        std::fs::create_dir(f.root.join(dir)).unwrap();
    }
    let state = mount_claims::fixture::area();
    let manager = WorkerVms::new(
        state.path().join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    );
    let folder = |name: &str, read_only| SealMount {
        host_path: f.root.join(name).to_str().unwrap().into(),
        guest_path: format!("/{}", name.replace('/', "-")),
        kind: SealMountKind::Directory,
        read_only,
    };
    // A link in `.iii/workers` is no package: its target is not reserved.
    std::os::unix::fs::symlink(f.root.join("ro"), workers.join("linked")).unwrap();
    let (ro, rw) = (folder("ro", true), folder("rw", false));
    let (admitted, reserved) = manager.admit_folders(&[&ro, &rw]).unwrap();
    assert_eq!(admitted.len(), 2);
    let id = |path: &Path| {
        let m = std::fs::metadata(path).unwrap();
        (m.dev(), m.ino())
    };
    assert!(reserved.contains(&id(&workers)) && reserved.contains(&id(&pkg)));
    assert!(!reserved.contains(&id(&f.root.join("ro"))));
    assert!(
        manager
            .admit_folders(&[&folder(".iii/workers/pkg", true)])
            .is_err()
    );
    // The packages are under `.iii`: a writable project root still passes.
    let whole = SealMount {
        host_path: f.root.to_str().unwrap().into(),
        guest_path: "/project".into(),
        kind: SealMountKind::Directory,
        read_only: false,
    };
    assert!(manager.admit_folders(&[&whole]).is_ok());
    let process = Process::new().0;
    let mounts = [SealMount {
        host_path: f.root.join("a").to_str().unwrap().into(),
        guest_path: "/grant".into(),
        kind: SealMountKind::File,
        read_only: true,
    }];
    let (source, pins) = manager
        .pin_grants(
            BootFileGrants::check(&mounts, MountAuthority::Project).unwrap(),
            &pkg,
            true,
            None,
            &process,
        )
        .await
        .unwrap();
    assert!(matches!(pins, Pins::Exact(_)));
    assert_eq!(source.package_state().unwrap().len(), 2);
    // The package as pinned: added to what the proxy hides.
    let package = source.package_ids().unwrap();
    assert_eq!(package, [id(&workers), id(&pkg)]);
    let mut run = manager.admit_run_folders(&[&ro, &rw], 1).unwrap();
    outside_package(Some(&mut run), &pins, &package).unwrap();
    assert!(package.iter().all(|p| run.reserved().contains(p)));
}

/// B3: the overlap check is by identity, not by name. A grant whose folder,
/// or a folder above it, has the identity of the pinned package (a bind
/// mount of it, simulated here by taking `rw` as the package) is refused.
#[tokio::test]
async fn a_grant_inside_the_pinned_package_is_refused_by_identity() {
    use std::os::unix::fs::MetadataExt;
    let f = Fixture::new();
    std::fs::create_dir_all(f.root.join("rw/sub")).unwrap();
    std::fs::write(f.root.join("rw/file"), b"x").unwrap();
    let state = mount_claims::fixture::area();
    let manager = WorkerVms::new(
        state.path().join("manager"),
        Some(TOKEN.into()),
        vec![f.root.clone()],
    );
    let id = |path: &Path| {
        let m = std::fs::metadata(path).unwrap();
        (m.dev(), m.ino())
    };
    let package = [id(&f.root.join("rw"))];
    let sub = SealMount {
        host_path: f.root.join("rw/sub").to_str().unwrap().into(),
        guest_path: "/sub".into(),
        kind: SealMountKind::Directory,
        read_only: true,
    };
    let file = SealMount {
        host_path: f.root.join("rw/file").to_str().unwrap().into(),
        guest_path: "/file".into(),
        kind: SealMountKind::File,
        read_only: true,
    };
    let process = Process::new().0;
    let (_, pins) = manager
        .pin_grants(
            BootFileGrants::check(std::slice::from_ref(&file), MountAuthority::Project).unwrap(),
            &f.root.join("src"),
            true,
            None,
            &process,
        )
        .await
        .unwrap();
    let refused = |r: Result<(), SandboxError>, what: &str| match r {
        Err(SandboxError::SourceRejected(m)) => assert!(m.contains(what), "{m}"),
        other => panic!(
            "expected a refusal, got {:?}",
            other.map_err(|e| e.to_string())
        ),
    };
    let mut run = manager.admit_run_folders(&[&sub], 1).unwrap();
    refused(
        outside_package(Some(&mut run), &pins, &package),
        "is or is inside the worker's package",
    );
    refused(
        outside_package(None, &pins, &package),
        "an exact file grant is inside the worker's package",
    );
    // Another identity: both pass.
    let other = [id(&f.root.join("src"))];
    let mut run = manager.admit_run_folders(&[&sub], 1).unwrap();
    outside_package(Some(&mut run), &pins, &other).unwrap();
}

/// Runs the test `name` of this module alone in a fresh copy of this test
/// binary, with the same environment. `true` in that copy.
///
/// The placement lock is a flock, held by its open file description. Every
/// child that another test of this process forks gets a copy of the
/// description, and the lock stays held until that child's exec. Under load
/// that window outlived the drop.
fn alone(name: &str) -> bool {
    crate::cli::test_support::alone(&format!("{}::{name}", module_path!()))
}

#[tokio::test]
async fn manager_control_exact_pins_used_once_and_placement_lock_retained() {
    if !alone("manager_control_exact_pins_used_once_and_placement_lock_retained") {
        return;
    }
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
    let source = f.root.join("src");
    let process = Process::new().0;
    let admit = async |m: &WorkerVms| {
        let mounts = &req.seal.mounts;
        m.pin_grants(
            BootFileGrants::check(mounts, MountAuthority::Project).unwrap(),
            &source,
            !mounts.is_empty(),
            None,
            &process,
        )
        .await
    };
    // Rev 3.4: with no placement, the host folder rules admit the file.
    let (_, Pins::Exact(host)) = admit(&manager).await.unwrap() else {
        panic!("expected host files")
    };
    assert!(host.is_host());
    drop(host);
    let manager = manager
        .with_exact_project(File::open(&f.root).unwrap())
        .unwrap();
    let (_, Pins::Exact(set)) = admit(&manager).await.unwrap() else {
        panic!("expected eligible files")
    };
    assert!(admit(&manager).await.is_err());
    let labels = [f.root.join("a")];
    let reservation = manager
        .reserve_sealed_generation(
            &req.auth,
            &req.state_key,
            mount_claims::ReservationPins::Eligible(&set),
            &labels,
            &[],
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
    assert!(admit(&manager).await.is_err());
    drop(grants);
    drop(reservation);
    // The drop releases the lock at once: no other test forks in this process.
    assert!(admit(&manager).await.is_ok());
}

/// Round 4: the placement route holds the adapter's own home (`with_home`),
/// not `$HOME` now. A home on the placement's device is refused; `new`
/// holds no home, so a `$HOME` there changes nothing.
#[tokio::test]
async fn the_placement_route_holds_the_home_of_the_adapter() {
    if !alone("the_placement_route_holds_the_home_of_the_adapter") {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    std::fs::set_permissions(f.root.join("a"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let private = |dir: &str| {
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)
            .unwrap()
    };
    let (state, shm) = (private("/tmp"), private("/dev/shm"));
    let base = state.path().join("manager");
    mount_claims::fixture::directory(&base);
    let on_placement = shm.path().canonicalize().unwrap();
    let process = Process::new().0;
    let admit = async |home: Option<&Path>| {
        let mut manager = WorkerVms::new(base.clone(), Some(TOKEN.into()), vec![f.root.clone()]);
        if let Some(home) = home {
            manager = manager.with_home(home.to_path_buf());
        }
        let manager = manager
            .with_exact_project(File::open(&f.root).unwrap())
            .unwrap();
        let req = f.req("notes", Some(("a", false)), false);
        let mounts = &req.seal.mounts;
        manager
            .pin_grants(
                BootFileGrants::check(mounts, MountAuthority::Project).unwrap(),
                &f.root.join("src"),
                true,
                None,
                &process,
            )
            .await
            .map(drop)
    };
    let env = crate::cli::test_support::TempHome::new();
    let refused = admit(Some(&on_placement)).await.unwrap_err();
    assert_eq!(refused.code().as_str(), "S501", "{refused}");
    // SAFETY: `TempHome` holds TEST_HOME_LOCK and restores HOME on drop.
    unsafe { std::env::set_var("HOME", &on_placement) };
    admit(Some(state.path())).await.unwrap();
    admit(None).await.unwrap();
    drop(env);
}

/// Review C14: the build directory records of earlier sessions (Compose
/// mints a token per session) still reserve their folders, and never fail
/// the start: with such records (a folder gone, or under a file) a file
/// outside them is admitted. Round 2: an unproven record that holds the
/// placement, or is it, refuses by identity; one on the placement's device
/// apart from it does not, and a proven one there does. Each refusal names
/// the VM. A name that is a FIFO or a link holds no file: no wait, no
/// refusal. A record that cannot be read names no folder: S216.
#[tokio::test]
async fn records_of_earlier_sessions_reserve_their_folders() {
    if !alone("records_of_earlier_sessions_reserve_their_folders") {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    std::fs::set_permissions(f.root.join("a"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let state = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap();
    let base = state.path().join("manager");
    mount_claims::fixture::directory(&base);
    let record_with = |key: &str, dir: &Path, token: &str| {
        let vm = base.join(vm_id(key));
        crate::worker_vm::state_dir::private_dirs(&vm).unwrap();
        crate::worker_vm::store_build_dir(&File::open(&vm).unwrap(), key, dir, token).unwrap();
    };
    let record = |key: &str, dir: &Path| record_with(key, dir, &format!("{key}-session"));
    // Build folders on the state's device, as a project's are: apart from
    // the placement.
    let builds = state.path().join("builds");
    for (key, dir) in [("old-1", "one"), ("old-2", "two"), ("old-3", "gone")] {
        record(key, &builds.join(dir));
    }
    mount_claims::fixture::directory(builds.join("one"));
    mount_claims::fixture::directory(builds.join("two"));
    // A part above a recorded folder that is now a file: it is gone too.
    std::fs::write(builds.join("file"), b"").unwrap();
    record("old-5", &builds.join("file/out"));
    let manager = WorkerVms::new(base.clone(), Some(TOKEN.into()), vec![f.root.clone()])
        .with_exact_project(File::open(&f.root).unwrap())
        .unwrap();
    let source = f.root.join("src");
    let process = Process::new().0;
    let admit = async || {
        let req = f.req("notes", Some(("a", false)), false);
        let mounts = &req.seal.mounts;
        manager
            .pin_grants(
                BootFileGrants::check(mounts, MountAuthority::Project).unwrap(),
                &source,
                true,
                None,
                &process,
            )
            .await
            .map(drop)
    };
    admit().await.unwrap();
    // An earlier session's folder that is the placement, or holds it:
    // refused by identity, with the VM named.
    let shm = Path::new("/dev/shm");
    for (key, dir) in [("old-4", f.root.as_path()), ("old-7", shm)] {
        record(key, dir);
        let inside = admit().await.unwrap_err();
        assert_eq!(inside.code().as_str(), "S501", "{inside}");
        assert!(inside.to_string().contains(&vm_id(key)), "{inside}");
        std::fs::remove_dir_all(base.join(vm_id(key))).unwrap();
    }
    // On the placement's device, apart from it: no proof of a containment
    // for an unproven record; the device rule for a proven one.
    let side = mount_claims::fixture::area();
    record("old-8", side.path());
    admit().await.unwrap();
    record_with("old-8", side.path(), TOKEN);
    let device = admit().await.unwrap_err();
    assert!(device.to_string().contains(&vm_id("old-8")), "{device}");
    std::fs::remove_dir_all(base.join(vm_id("old-8"))).unwrap();
    admit().await.unwrap();
    // A FIFO or a link at a recorded name never blocks or fails the start,
    // proven or not.
    let fifo = builds.join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let link = builds.join("link");
    std::os::unix::fs::symlink(&f.root, &link).unwrap();
    for token in ["old-session", TOKEN] {
        record_with("old-6", &fifo, token);
        record_with("old-9", &link, token);
        let started = tokio::time::timeout(std::time::Duration::from_secs(10), admit()).await;
        started.expect("a FIFO blocked the start").unwrap();
    }
    std::fs::remove_dir_all(base.join(vm_id("old-6"))).unwrap();
    std::fs::remove_dir_all(base.join(vm_id("old-9"))).unwrap();
    let unread = base
        .join(vm_id("old-2"))
        .join(crate::worker_vm::BUILD_DIR_RECORD);
    for bytes in [b"incomplete".to_vec(), vec![b' '; 64 * 1024 + 1]] {
        std::fs::write(&unread, bytes).unwrap();
        let refused = admit().await.unwrap_err();
        assert_eq!(refused.code().as_str(), "S216", "{refused}");
    }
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
