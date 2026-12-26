// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::cli::erofs::build_erofs_from_tar;
use crate::cli::project::ProjectInfo;
use crate::sealed::boot_plan::Lower;
use crate::wire::{WorkerBuildRef, WorkerSource};
use sha2::{Digest, Sha256};

const MANIFEST: &[u8] = b"name: fixture\nscripts:\n  setup: 'echo setup-fixture'\n  install: 'echo install-fixture'\n  start: 'echo run-fixture'\nenv:\n  FIXTURE: manifest\nresources:\n  cpus: 1\n  memory: 256\n";
const BUNDLE: &[u8] =
    b"name: fixture\nscripts:\n  install: 'echo install-fixture'\n  start: 'echo bundle-fixture'\n";

#[test]
fn admission_invariant_snapshot_reads_the_selected_directory() {
    let tmp = tmp_dir();
    let (src, run) = dirs(tmp.path());
    let src = src.canonicalize().unwrap();
    fs::write(src.join("marker"), b"selected").unwrap();
    let selected = fixture_pin(&src, &run);
    fs::rename(&src, tmp.path().join("retained")).unwrap();
    fs::create_dir(&src).unwrap();
    fs::write(src.join("marker"), b"different").unwrap();
    let dest = run.join("copy");
    super::snapshot::copy(selected, &dest, &request().source, false, &false.into()).unwrap();
    assert_eq!(fs::read(dest.join("marker")).unwrap(), b"selected");
}

fn fixture_pin(src: &Path, manager: &Path) -> crate::sealed::mounts::PinnedSource {
    let src = src.canonicalize().unwrap();
    let roots = [src.parent().unwrap().to_owned()];
    crate::sealed::mounts::ProjectMountRoot::for_source(&roots, &src, false, None)
        .unwrap()
        .pin_source(&src, &File::open(manager).unwrap())
        .unwrap()
}

#[test]
fn compose_package_snapshot_is_leaf_only_and_keeps_its_object() {
    use crate::sealed::mounts::ProjectMountRoot;
    let t = tmp_dir();
    let tmp = t.path().canonicalize().unwrap();
    let project = tmp.join("project");
    let manager = tmp.join("manager");
    fs::create_dir(&manager).unwrap();
    let iii = project.join(".iii");
    let workers = iii.join("workers");
    let pkg = workers.join("test-worker");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("marker"), b"original").unwrap();
    fs::create_dir(pkg.join(".iii")).unwrap();
    fs::write(pkg.join(".iii/private"), b"exclude").unwrap();
    let manager = File::open(manager).unwrap();
    let roots = [project.clone()];
    let no_grants = ProjectMountRoot::for_source(&roots, &pkg, false, None).unwrap();
    for forbidden in [&iii, &workers, &iii.join("other"), &pkg.join(".iii")] {
        assert!(no_grants.pin_source(forbidden, &manager).is_err());
    }
    let alias = project.join("shortcut");
    std::os::unix::fs::symlink(&pkg, &alias).unwrap();
    assert!(no_grants.pin_source(&alias, &manager).is_err());
    // A run with grants takes the package too; its grants reserve it.
    let with_grants = ProjectMountRoot::for_source(&roots, &pkg, true, None)
        .unwrap()
        .pin_source(&pkg, &manager)
        .unwrap();
    assert_eq!(with_grants.package_state().unwrap().len(), 2);
    let admitted = no_grants.pin_source(&pkg, &manager).unwrap();
    fs::rename(&pkg, workers.join("retained")).unwrap();
    fs::create_dir(&pkg).unwrap();
    fs::write(pkg.join("marker"), b"replacement").unwrap();
    let dest = tmp.join("snapshot");
    super::snapshot::copy(admitted, &dest, &request().source, false, &false.into()).unwrap();
    assert_eq!(fs::read(dest.join("marker")).unwrap(), b"original");
    assert!(!dest.join(".iii").exists());
}

#[test]
fn snapshot_rejects_reserved_directory_identity_from_a_non_selected_root() {
    use crate::sealed::mounts::ProjectMountRoot;
    let t = tmp_dir();
    let tmp = t.path().canonicalize().unwrap();
    let a = tmp.join("a");
    let b = tmp.join("b");
    let source = a.join("source");
    let ns = b.join(".iii/compose/fixture");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&ns).unwrap();
    fs::write(ns.join("marker"), b"synthetic reserved").unwrap();
    let manager = tmp.join("manager");
    fs::create_dir(&manager).unwrap();
    let roots = ProjectMountRoot::for_source(&[a, b], &source, false, None).unwrap();
    let selected = roots
        .pin_source(&source, &File::open(manager).unwrap())
        .unwrap();
    drop(roots);
    fs::rename(ns, source.join("foreign")).unwrap();
    let dest = tmp.join("snapshot");
    let result = super::snapshot::copy(selected, &dest, &request().source, false, &false.into());
    assert!(matches!(result, Err(SandboxError::SourceRejected(_))));
    assert!(!dest.join("foreign/marker").exists());
}

fn request() -> WorkerStartSealedRequest {
    let wire: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/worker_seal.json")).unwrap();
    let mut req: WorkerStartSealedRequest = serde_json::from_value(wire["start"].clone()).unwrap();
    req.source = WorkerSource::Local {
        host_path: "/not-an-input".into(),
        run_override: None,
    };
    req.env = [
        ("FIXTURE".into(), "override".into()),
        ("III_BUILD_EXPORT".into(), "not-for-init".into()),
        ("III_ENGINE_URL".into(), "not-the-route".into()),
    ]
    .into();
    req
}

fn image(base: &Path, files: &[(&str, &[u8], u32)]) -> (PathBuf, WorkerBuildRef) {
    image_owned(base, files, (0, 0))
}

/// [`image`] with every entry owned by `owner`.
fn image_owned(
    base: &Path,
    files: &[(&str, &[u8], u32)],
    owner: (u64, u64),
) -> (PathBuf, WorkerBuildRef) {
    let tar_file = base.join("fixture.tar");
    let mut tar = tar::Builder::new(File::create(&tar_file).unwrap());
    let mut add = |name: &str, data: &[u8], mode, kind| {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_size(data.len() as u64);
        h.set_mode(mode);
        h.set_uid(owner.0);
        h.set_gid(owner.1);
        h.set_mtime(0);
        tar.append_data(&mut h, name, data).unwrap();
    };
    for dir in ["./", "workspace", "workspace/vendor"] {
        add(dir, b"", 0o755, tar::EntryType::Directory);
    }
    add(
        "workspace/vendor/fixture",
        b"installed",
        0o644,
        tar::EntryType::Regular,
    );
    add(
        ".oci-config.json",
        br#"{"config":{"Env":["PATH=/image/bin","HOME=/root","III_ENGINE_URL=ignore"]}}"#,
        0o644,
        tar::EntryType::Regular,
    );
    for (name, data, mode) in files {
        add(name, data, *mode, tar::EntryType::Regular);
    }
    tar.finish().unwrap();
    let out = base.join("image.erofs");
    build_erofs_from_tar(
        File::open(tar_file).unwrap(),
        &out,
        &base.join("spool"),
        &[],
        &|| false,
    )
    .unwrap();
    let build_id = format!(
        "sha256:{}",
        hex::encode(Sha256::digest(fs::read(&out).unwrap()))
    );
    (
        out,
        WorkerBuildRef {
            build_id,
            build_dir: "/not-an-input".into(),
        },
    )
}

fn dirs(t: &Path) -> (PathBuf, PathBuf) {
    let (src, run) = (t.join("src"), t.join("run"));
    for dir in [&src, &run] {
        super::linux::directory(dir).unwrap();
    }
    (src, run)
}

// Execute the generated argv as the test user. Translate only the guest's
// fixed paths to a temporary layout; no mount, namespace, or image code runs.
fn exercise_source_copy(w: &Workload, root: &Path) {
    let guest = root.join("guest");
    let ws = guest.join("workspace");
    let temp = guest.join("tmp");
    fs::create_dir_all(ws.join("installed")).unwrap();
    fs::create_dir(&temp).unwrap();
    fs::write(ws.join("installed/dep"), b"built").unwrap();
    let snap = w.workspace.as_ref().unwrap();
    let mountinfo = guest.join("mountinfo");
    let script = w
        .argv
        .last()
        .unwrap()
        .replace("/proc/self/mountinfo", mountinfo.to_str().unwrap())
        .replace("/var/lib/iii", guest.join("state").to_str().unwrap())
        .replace("/tmp/iii-copy", temp.join("iii-copy").to_str().unwrap())
        .replace("/workspace\n", &format!("{}\n", ws.display()))
        .replace("/mnt/host-src", snap.to_str().unwrap());
    let run = || {
        std::process::Command::new(&w.argv[0])
            .args(&w.argv[1..w.argv.len() - 1])
            .arg(&script)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &ws)
            .env("TMPDIR", &temp)
            .output()
            .unwrap()
    };
    fs::write(&mountinfo, "").unwrap();
    assert!(!run().status.success());
    assert!(!ws.join("iii.worker.yaml").exists());
    fs::write(
        &mountinfo,
        format!(
            "7 1 0:5 / {} ro,nosuid,nodev,noexec - virtiofs workspace ro\n",
            snap.display()
        ),
    )
    .unwrap();
    let output = run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest = fs::read(snap.join("iii.worker.yaml")).unwrap();
    assert_eq!(fs::read(ws.join("iii.worker.yaml")).unwrap(), manifest);
    fs::write(ws.join("iii.worker.yaml"), b"edited private copy").unwrap();
    assert_eq!(fs::read(snap.join("iii.worker.yaml")).unwrap(), manifest);
    assert_eq!(fs::read(ws.join("installed/dep")).unwrap(), b"built");
    assert_eq!(fs::read_dir(temp).unwrap().count(), 0);
}

#[tokio::test]
async fn local_build_keeps_current_source_private_and_the_installed_lower_intact() {
    let tmp = tmp_dir();
    let t = tmp.path();
    let (src, run) = dirs(t);
    fs::write(src.join("iii.worker.yaml"), MANIFEST).unwrap();
    fs::write(src.join("app"), b"snapshot").unwrap();
    for path in [
        ".iii/compose",
        "nested/.III",
        "node_modules",
        "vendor",
        "build",
    ] {
        fs::create_dir_all(src.join(path)).unwrap();
        fs::write(src.join(path).join("private"), b"not copied").unwrap();
    }
    fs::write(src.join(".env"), b"private").unwrap();
    let (artifact, build) = image(t, &[]);
    let mut req = request();
    req.build = Some(build);
    let w = prepare(
        &req,
        fixture_pin(&src, &run),
        Some(&artifact),
        &run,
        SealBoundary::Vm,
        None,
    )
    .await
    .unwrap();
    fs::write(src.join("app"), b"later").unwrap();
    let snap = w.workspace.as_ref().unwrap();
    assert!(snap.starts_with(&run));
    assert_eq!(w.env["HOME"], "/workspace");
    assert_eq!(w.env["TMPDIR"], "/tmp");
    exercise_source_copy(&w, t);
    assert_eq!(fs::read(snap.join("app")).unwrap(), b"snapshot");
    for path in [
        ".iii",
        "nested/.III",
        "node_modules",
        "vendor",
        "build",
        ".env",
    ] {
        assert!(!snap.join(path).exists());
    }
    assert_eq!(w.env["FIXTURE"], "override");
    assert_eq!(w.env["III_ENGINE_URL"], "ws://100.96.0.1:49134");
    assert_eq!(w.env["III_URL"], w.env["III_ENGINE_URL"]);
    assert_eq!(w.env["PATH"], "/image/bin");
    assert!(!w.env.contains_key("III_BUILD_EXPORT"));
    assert_eq!((w.vcpus, w.memory_mib), (1, 256));
    let cmd = w.argv.join(" ");
    assert!(cmd.contains("/mnt/host-src"));
    assert!(cmd.contains("build.manifest"));
    assert!(cmd.contains("run-fixture"));
    assert!(!cmd.contains("setup-fixture"));
    assert!(!cmd.contains("install-fixture"));
    assert!(!serde_json::to_string(&w).unwrap().contains(&req.auth));
    let Lower::Erofs(lower) = w.lower else {
        panic!("wrong lower")
    };
    assert!(lower.starts_with(&run));
    let bytes = fs::read(&artifact).unwrap();
    fs::remove_file(artifact).unwrap();
    assert_eq!(fs::read(lower).unwrap(), bytes);
}

#[tokio::test]
async fn built_binary_materializes_only_the_verified_image_for_jail() {
    let tmp = tmp_dir();
    let t = tmp.path();
    let (src, run) = dirs(t);
    fs::write(src.join("tool"), b"benign package fixture").unwrap();
    fs::set_permissions(src.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    let (artifact, build) = image(t, &[("workspace/tool", b"benign built fixture", 0o755)]);
    let mut req = request();
    req.source = WorkerSource::Binary {
        package: "fixture".into(),
        executable: "tool".into(),
        host_path: "/not-an-input".into(),
    };
    req.build = Some(build);
    let w = prepare(
        &req,
        fixture_pin(&src, &run),
        Some(&artifact),
        &run,
        SealBoundary::Jail,
        None,
    )
    .await
    .unwrap();
    assert_eq!(w.argv, ["/workspace/tool"]);
    assert_eq!(w.env["HOME"], "/workspace");
    assert_eq!(w.env["TMPDIR"], "/tmp");
    assert_eq!(w.workdir, "/workspace");
    assert!(w.workspace.is_none());
    let Lower::Directory(lower) = w.lower else {
        panic!("wrong lower")
    };
    assert!(lower.starts_with(run));
    assert_eq!(
        fs::read(lower.join("workspace/tool")).unwrap(),
        b"benign built fixture"
    );
}

/// A VM build keeps the host owner of base files: the adapter's own ids,
/// which a jail shows as root, lower as 0:0 do. Another owner cannot be shown
/// in a one-id jail and stays refused.
#[tokio::test]
async fn a_jail_lowers_a_build_owned_by_the_adapter_and_refuses_another_owner() {
    let tmp = tmp_dir();
    let t = tmp.path();
    let (src, run) = dirs(t);
    fs::write(src.join("tool"), b"benign package fixture").unwrap();
    fs::set_permissions(src.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut req = request();
    req.source = WorkerSource::Binary {
        package: "fixture".into(),
        executable: "tool".into(),
        host_path: "/not-an-input".into(),
    };
    // SAFETY: no preconditions.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    let files: &[(&str, &[u8], u32)] = &[("workspace/tool", b"built by a VM", 0o755)];

    let vm_built = t.join("vm-built");
    fs::create_dir(&vm_built).unwrap();
    let (artifact, build) = image_owned(&vm_built, files, (uid.into(), gid.into()));
    req.build = Some(build);
    let w = prepare(
        &req,
        fixture_pin(&src, &run),
        Some(&artifact),
        &run,
        SealBoundary::Jail,
        None,
    )
    .await
    .unwrap();
    let Lower::Directory(lower) = w.lower else {
        panic!("wrong lower")
    };
    assert_eq!(
        fs::read(lower.join("workspace/tool")).unwrap(),
        b"built by a VM"
    );

    for foreign in [
        (u64::from(uid) + 1, u64::from(gid)),
        (u64::from(uid), u64::from(gid) + 1),
    ] {
        let dir = t.join(format!("foreign-{}-{}", foreign.0, foreign.1));
        fs::create_dir(&dir).unwrap();
        let (artifact, build) = image_owned(&dir, files, foreign);
        req.build = Some(build);
        let run = t.join(format!("run-{}-{}", foreign.0, foreign.1));
        super::linux::directory(&run).unwrap();
        let err = prepare(
            &req,
            fixture_pin(&src, &run),
            Some(&artifact),
            &run,
            SealBoundary::Jail,
            None,
        )
        .await
        .err()
        .expect("a foreign owner lowers in no jail");
        assert!(
            matches!(err, SandboxError::BoundaryUnavailable(_)),
            "{foreign:?}: {err}"
        );
    }
}

#[tokio::test]
async fn rejects_unknown_sources_mismatched_packages_and_builds_without_leaving_files() {
    let tmp = tmp_dir();
    let t = tmp.path();
    let (src, run) = dirs(t);
    let (artifact, build) = image(t, &[("workspace/iii.worker.yaml", BUNDLE, 0o644)]);
    let mut req = request();
    req.build = Some(build.clone());
    fs::write(
        src.join("iii.worker.yaml"),
        "name: unknown\nruntime: {kind: unsupported-fixture}\nscripts: {start: echo}\n",
    )
    .unwrap();
    let err = prepare(
        &req,
        fixture_pin(&src, &run),
        Some(&artifact),
        &run,
        SealBoundary::Vm,
        None,
    )
    .await
    .err()
    .unwrap();
    assert!(matches!(err, SandboxError::SourceRejected(_)));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    fs::write(src.join("iii.worker.yaml"), BUNDLE).unwrap();
    req.source = WorkerSource::Bundle {
        package: "fixture".into(),
        host_path: "ignored".into(),
    };
    fs::write(
        src.join("iii.worker.yaml"),
        [BUNDLE, b"description: different\n"].concat(),
    )
    .unwrap();
    assert!(matches!(
        prepare(
            &req,
            fixture_pin(&src, &run),
            Some(&artifact),
            &run,
            SealBoundary::Vm,
            None
        )
        .await,
        Err(SandboxError::SourceRejected(_))
    ));
    fs::write(src.join("iii.worker.yaml"), BUNDLE).unwrap();
    req.build.as_mut().unwrap().build_id = format!("sha256:{}", "0".repeat(64));
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        assert!(matches!(
            prepare(
                &req,
                fixture_pin(&src, &run),
                Some(&artifact),
                &run,
                boundary,
                None
            )
            .await,
            Err(SandboxError::BuildMismatch(_))
        ));
    }
    assert!(matches!(
        prepare(
            &req,
            fixture_pin(&src, &run),
            None,
            &run,
            SealBoundary::Vm,
            None
        )
        .await,
        Err(SandboxError::BuildMismatch(_))
    ));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    req.build = Some(build);
    req.env
        .insert("HOME".into(), "/workspace/configured".into());
    let w = prepare(
        &req,
        fixture_pin(&src, &run),
        Some(&artifact),
        &run,
        SealBoundary::Vm,
        None,
    )
    .await
    .unwrap();
    assert_eq!(w.env["HOME"], "/workspace/configured");
    assert!(w.workspace.is_none());
    assert!(!w.argv.join(" ").contains("install-fixture"));
}

#[test]
fn a_cancelled_copy_returns_before_writing_the_next_chunk() {
    let stop = std::sync::atomic::AtomicBool::new(true);
    let mut output = Vec::new();
    assert!(super::snapshot::transfer(io::Cursor::new(b"fixture"), &mut output, 7, &stop).is_err());
    assert!(output.is_empty());
}

#[tokio::test]
async fn unbuilt_source_uses_only_the_provisioned_local_cache() {
    // Do not depend on the runner's cache, umask, or other tests; HOME
    // changes only under `TempHome`.
    let tmp = private_tmp();
    let home = tmp.path().join("service-home");
    super::linux::directory(&home).unwrap();
    let (src, run) = dirs(&home);
    let unbuilt = async |req: &WorkerStartSealedRequest, run: &Path| {
        let home = home.clone();
        super::linux::prepare(
            req,
            fixture_pin(&src, run),
            None,
            run,
            SealBoundary::Vm,
            move || Some(home),
        )
        .await
    };
    let reference = "docker.io/library/fixture:local";
    let yaml = format!(
        "{}runtime:\n  base_image: {}\n",
        std::str::from_utf8(MANIFEST).unwrap(),
        reference
    );
    fs::write(src.join("iii.worker.yaml"), yaml).unwrap();
    fs::create_dir(src.join("vendor")).unwrap();
    fs::write(src.join("vendor/content"), b"vendored source").unwrap();
    let req = request();
    assert!(matches!(
        unbuilt(&req, &run).await,
        Err(SandboxError::BoundaryUnavailable(_))
    ));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let cache = home.join(".iii/cache");
    let slug = crate::cli::worker_manager::oci::rootfs_slug_for_image(reference);
    for dir in [home.join(".iii"), cache.clone(), cache.join(&slug)] {
        super::linux::directory(&dir).unwrap();
    }
    let sidecar = cache.join(format!("{slug}.digest"));
    let digest = format!("sha256:{}\n", "a".repeat(64));
    super::snapshot::private_file(&sidecar)
        .unwrap()
        .write_all(digest.as_bytes())
        .unwrap();
    let (file, build) = image(&home, &[]);
    let erofs = cache.join(format!("{slug}.erofs"));
    fs::rename(file, &erofs).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    let chmod = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();

    // Rev 3.6f: even a complete warm cache is not trusted with a witness
    // that others can write.
    chmod(&sidecar, 0o666);
    assert!(matches!(
        unbuilt(&req, &run).await,
        Err(SandboxError::BoundaryUnavailable(_))
    ));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    assert_eq!(mode(&sidecar), 0o666);
    // The layout an older adapter left under umask 002: a sealed start
    // cannot pull again, so it sets the group-writable entries private (the
    // shared-group known limit) and starts.
    chmod(&cache, 0o770);
    chmod(&cache.join(&slug), 0o775);
    for file in [&sidecar, &erofs] {
        chmod(file, 0o664);
    }
    let workload = unbuilt(&req, &run).await.unwrap();
    assert_eq!(mode(&cache), 0o700);
    assert_eq!(mode(&cache.join(&slug)), 0o755);
    assert_eq!((mode(&sidecar), mode(&erofs)), (0o600, 0o600));
    let Lower::Erofs(lower) = &workload.lower else {
        panic!("wrong lower")
    };
    assert!(lower.starts_with(&run));
    assert_eq!(
        format!(
            "sha256:{}",
            hex::encode(Sha256::digest(fs::read(lower).unwrap()))
        ),
        build.build_id
    );
    assert_eq!(
        fs::read(workload.workspace.unwrap().join("vendor/content")).unwrap(),
        b"vendored source"
    );
    // Round 4: the start's own home, not `$HOME` now, which has no cache.
    {
        let _env = crate::cli::test_support::TempHome::new();
        let own = home.join("own-run");
        super::linux::directory(&own).unwrap();
        let pin = fixture_pin(&src, &own);
        let staged = prepare(&req, pin, None, &own, SealBoundary::Vm, Some(home.clone())).await;
        assert!(staged.is_ok(), "{:?}", staged.err().map(|e| e.to_string()));
    }
    fs::write(
        src.join("iii.worker.yaml"),
        [
            BUNDLE,
            format!("runtime:\n  base_image: {reference}\n").as_bytes(),
        ]
        .concat(),
    )
    .unwrap();
    let mut bundle = req;
    bundle.source = WorkerSource::Bundle {
        package: "fixture".into(),
        host_path: "ignored".into(),
    };
    let bundle_run = home.join("bundle-run");
    super::linux::directory(&bundle_run).unwrap();
    let bundle = unbuilt(&bundle, &bundle_run).await.unwrap();
    exercise_source_copy(&bundle, &home);
    let command = workload.argv.join(" ");
    assert!(command.contains("setup-fixture") && command.contains("install-fixture"));
}

/// A temporary folder 0700 under any umask: a home in it takes the host
/// rule (`home_folders`), which refuses a folder above that others can write.
fn private_tmp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(tmp_root())
        .unwrap()
}

/// The temp folder without links on its path: the staging walk refuses a
/// link, and macOS keeps `TMPDIR` under `/var`, a link to `/private/var`.
fn tmp_root() -> PathBuf {
    std::env::temp_dir().canonicalize().unwrap()
}

fn tmp_dir() -> tempfile::TempDir {
    tempfile::tempdir_in(tmp_root()).unwrap()
}

/// A warm local cache of `reference` under `home`, as the provisioner leaves it.
fn warm_cache(home: &Path, reference: &str) {
    let cache = home.join(".iii/cache");
    let slug = crate::cli::worker_manager::oci::rootfs_slug_for_image(reference);
    for dir in [home.join(".iii"), cache.clone(), cache.join(&slug)] {
        super::linux::directory(&dir).unwrap();
    }
    super::snapshot::private_file(&cache.join(format!("{slug}.digest")))
        .unwrap()
        .write_all(format!("sha256:{}\n", "a".repeat(64)).as_bytes())
        .unwrap();
    let (file, _) = image(home, &[]);
    fs::rename(file, cache.join(format!("{slug}.erofs"))).unwrap();
}

#[cfg(target_os = "linux")]
fn tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for entry in fs::read_dir(root.join(&rel)).unwrap() {
            let entry = entry.unwrap();
            let path = rel.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                out.push(format!("{}/", path.display()));
                todo.push(path);
            } else {
                out.push(path.display().to_string());
            }
        }
    }
    out.sort();
    out
}

// A base image may hold only busybox, whose tar has no --exclude. The sealed
// copy passes none: the snapshot already left those names out. Each tool
// set's tar refuses --exclude, the host's too. Linux: the guest tool sets.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_sealed_local_worker_copies_in_with_busybox() {
    let reference = "docker.io/library/fixture:local";
    for built in [true, false] {
        let tmp = private_tmp();
        let t = tmp.path().canonicalize().unwrap();
        // The paths go into the script as they are.
        let plain = t.to_str().unwrap();
        if plain.contains([' ', '\n']) || plain.contains("/workspace") {
            eprintln!("[skip] the temp folder {plain} has a space or /workspace");
            return;
        }
        let home = t.join("home");
        super::linux::directory(&home).unwrap();
        let (src, run) = dirs(&home);
        let yaml = format!(
            "{}runtime:\n  base_image: {reference}\n",
            std::str::from_utf8(MANIFEST).unwrap()
        );
        fs::write(src.join("iii.worker.yaml"), yaml).unwrap();
        for path in [
            "app",
            "lib/a",
            "nested/build/kept",
            "vendor/content",
            "node_modules/dep",
            "nested/node_modules/dep",
            "build/out",
            ".iii/token",
        ] {
            let path = src.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }
        let mut req = request();
        let artifact = if built {
            let (artifact, build) = image(&t, &[]);
            req.build = Some(build);
            Some(artifact)
        } else {
            warm_cache(&home, reference);
            None
        };
        let service = home.clone();
        let w = super::linux::prepare(
            &req,
            fixture_pin(&src, &run),
            artifact.as_deref(),
            &run,
            SealBoundary::Vm,
            move || Some(service),
        )
        .await
        .unwrap();
        assert_eq!(w.argv[0], "/bin/sh");
        let snap = w.workspace.as_ref().unwrap();
        let mut copied = vec![
            "app",
            "iii.worker.yaml",
            "lib/",
            "lib/a",
            "nested/",
            "nested/build/",
            "nested/build/kept",
        ];
        if !built {
            copied.extend(["vendor/", "vendor/content"]);
        }
        let mut expected = copied.clone();
        if built {
            expected.extend(["installed/", "installed/dep"]);
            expected.sort();
        }
        let mut listed: Vec<_> = copied.iter().map(|p| format!("./{p}")).collect();
        listed.push("./".into());
        listed.sort();

        for tools in crate::cli::local_worker::guest_tools(&t) {
            let what = format!("built={built}, {}", tools.name);
            let guest = t.join(format!("guest-{}", tools.name));
            let (ws, temp, state) = (guest.join("ws"), guest.join("tmp"), guest.join("state"));
            for dir in [&ws, &temp, &state] {
                fs::create_dir_all(dir).unwrap();
            }
            if built {
                // The build's image: what it installed, and a file the host deleted.
                fs::create_dir(ws.join("installed")).unwrap();
                fs::write(ws.join("installed/dep"), b"built").unwrap();
                fs::write(ws.join("stale"), b"deleted").unwrap();
                fs::write(state.join("build.manifest"), "./\n./stale\n").unwrap();
            }
            let mountinfo = guest.join("mountinfo");
            let line = format!("7 1 0:5 / {} ro - virtiofs workspace ro\n", snap.display());
            fs::write(&mountinfo, line).unwrap();
            let kept = guest.join("kept.manifest");
            let keep = format!(
                "cp \"$IIISTATE/workspace.manifest\" {}\nrm -rf \"$IIISTATE\"",
                kept.display()
            );
            let (copies, workspace) = (temp.join("iii-copy"), format!("{}\n", ws.display()));
            let mut script = w.argv.last().unwrap().clone();
            // Only the test's PATH: no host tool stands in for a missing applet.
            for (from, to) in [
                (
                    "export PATH=${PATH:+$PATH:}/usr/local/bin:/usr/bin:/bin\n",
                    "",
                ),
                ("rm -rf \"$IIISTATE\"", keep.as_str()),
                ("/proc/self/mountinfo", mountinfo.to_str().unwrap()),
                ("/var/lib/iii", state.to_str().unwrap()),
                ("/tmp/iii-copy", copies.to_str().unwrap()),
                ("/workspace\n", workspace.as_str()),
                ("/mnt/host-src", snap.to_str().unwrap()),
            ] {
                assert!(
                    script.contains(from) || (!built && from == "/var/lib/iii"),
                    "{from}"
                );
                script = script.replace(from, to);
            }
            // The sealed PID 1's umask.
            let out = std::process::Command::new(&tools.sh)
                .args(["-c", "umask 077\nexec sh \"$@\"", "iii-test"])
                .args(&w.argv[1..w.argv.len() - 1])
                .arg(&script)
                .env_clear()
                .env("PATH", &tools.path)
                .env("HOME", &ws)
                .env("TMPDIR", &temp)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{what}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(tree(&ws), expected, "{what}");
            assert_eq!(fs::read(ws.join("lib/a")).unwrap(), b"x");
            let mut manifest: Vec<_> = fs::read_to_string(&kept)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect();
            manifest.sort();
            assert_eq!(manifest, listed, "{what}");
            assert_eq!(fs::read_dir(&temp).unwrap().count(), 0, "{what}");
        }
    }
}

// The sealed copy passes no --exclude: a local snapshot leaves out each name
// the run's (built) or the install's (not built) copy excludes, at any depth,
// and a root-only name at the root only.
#[test]
fn a_local_snapshot_leaves_out_what_the_copy_excluded() {
    use crate::cli::local_worker::{BUILD_COPIES, left_out};
    use crate::cli::source_watcher::ROOT_IGNORED_DIR_NAMES;
    for built in [true, false] {
        let tmp = tmp_dir();
        let (src, run) = dirs(tmp.path());
        for (name, at) in left_out(&[]).flat_map(|n| [(n, ""), (n, "deep/")]) {
            fs::create_dir_all(src.join(format!("{at}{name}"))).unwrap();
            fs::write(src.join(format!("{at}{name}/f")), b"x").unwrap();
            fs::create_dir_all(src.join(format!("files/{at}"))).unwrap();
            fs::write(src.join(format!("files/{at}{name}")), b"x").unwrap();
        }
        for name in ROOT_IGNORED_DIR_NAMES {
            for at in ["", "deep/"] {
                fs::create_dir_all(src.join(format!("{at}{name}"))).unwrap();
                fs::write(src.join(format!("{at}{name}/f")), b"x").unwrap();
            }
        }
        let dest = run.join("copy");
        let source = request().source;
        super::snapshot::copy(
            fixture_pin(&src, &run),
            &dest,
            &source,
            built,
            &false.into(),
        )
        .unwrap();
        // A run's copy (built) leaves out `left_out(&[])`; an install's,
        // `left_out(BUILD_COPIES)`.
        let keep: &[&str] = if built { &[] } else { BUILD_COPIES };
        for name in left_out(&[]) {
            let kept = !left_out(keep).any(|n| n == name);
            for at in ["", "deep/", "files/", "files/deep/"] {
                let path = format!("{at}{name}");
                assert_eq!(dest.join(&path).exists(), kept, "built={built} {path}");
            }
        }
        for name in ROOT_IGNORED_DIR_NAMES {
            assert!(!dest.join(name).exists(), "{name}");
            assert!(dest.join(format!("deep/{name}/f")).exists(), "deep/{name}");
        }
    }
}

fn project(env: &[(&str, &str)]) -> ProjectInfo {
    ProjectInfo {
        name: "fixture".into(),
        kind: None,
        setup_cmd: String::new(),
        install_cmd: String::new(),
        run_cmd: "true".into(),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        base_image: None,
    }
}

/// A sealed start with no build installs from its copy of the worker: npm finds there each
/// read-only folder of the seal. A start of a build does not install.
#[test]
fn a_sealed_start_changes_the_npm_locks_before_its_install() {
    use crate::wire::{SealMount, SealMountKind::*};
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    for folder in ["workers/orders", "worker-clients", "data"] {
        std::fs::create_dir_all(path(folder)).unwrap();
    }
    std::fs::write(path("orders.db"), "").unwrap();
    let mount = |name: &str, kind, read_only| SealMount {
        host_path: path(name),
        guest_path: format!("/{name}"),
        kind,
        read_only,
    };
    let mounts = [
        mount("worker-clients", Directory, true),
        mount("data", Directory, false),
        mount("orders.db", File, true),
    ];
    let mut worker = project(&[]);
    (worker.setup_cmd, worker.install_cmd) = ("echo SETUP".into(), "npm ci".into());
    let source = WorkerSource::Local {
        host_path: path("workers/orders"),
        run_override: None,
    };
    let script = |built| {
        let argv = super::linux::command(&worker, &source, built, &mounts);
        argv.last().unwrap().clone()
    };
    let pair = ("../../worker-clients".into(), "/worker-clients".into());
    let npm_lock = crate::cli::npm_lock::script(&[pair]);
    let start = script(false);
    let order = ["tar -x", "\ncd /workspace", "SETUP", &npm_lock, "npm ci"];
    let at = order.map(|text| {
        start
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {start}"))
    });
    assert!(at.is_sorted(), "{at:?}");
    let of_build = script(true);
    for text in ["SETUP", "node -e", "npm ci"] {
        assert!(!of_build.contains(text), "{text}: {of_build}");
    }
}

/// The guest gets the `SEALED_GUEST_ENV` names of the request, and no other
/// `III_*` name: not `III_FX` or `III_INTERFACE`, and not one from the
/// manifest or the image either.
#[test]
fn sealed_guest_env_keeps_only_the_allow_list() {
    use crate::wire::SEALED_GUEST_ENV;
    let mut req = request();
    req.env = [
        ("III_TOKEN", "run-token"),
        ("III_NAMESPACE", "orders-ns"),
        ("III_CONFIG_NAME", "orders"),
        ("III_COMPOSE_DIR", "/workspace"),
        ("III_FX", r#"{"ceiling":"pure"}"#),
        ("III_INTERFACE", "/workspace/interface.json"),
        ("III_COMPOSE_FILE", "/p/iii.compose.yaml"),
        ("III_COMPOSE_NAMESPACE", "orders-ns"),
        ("III_SANDBOX_WORKER_TOKEN", "never"),
        ("FIXTURE", "kept"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let env = super::linux::worker_env(
        &req,
        &project(&[("III_NAMESPACE", "manifest"), ("III_SEAL_X", "manifest")]),
        vec![("III_TOKEN".into(), "image".into())],
    )
    .unwrap();
    for key in SEALED_GUEST_ENV {
        assert_eq!(env.get(key), req.env.get(key), "{key}");
    }
    assert_eq!(env["FIXTURE"], "kept");
    let names: Vec<_> = env.keys().filter(|k| k.starts_with("III_")).collect();
    assert_eq!(
        names,
        [
            "III_COMPOSE_DIR",
            "III_CONFIG_NAME",
            "III_ENGINE_URL",
            "III_NAMESPACE",
            "III_TOKEN",
            "III_URL",
            "III_WORKER_NAME"
        ]
    );
    // A name the request leaves out is absent, never taken from elsewhere.
    req.env
        .retain(|k, _| k != "III_TOKEN" && k != "III_NAMESPACE");
    let env = super::linux::worker_env(
        &req,
        &project(&[("III_NAMESPACE", "manifest")]),
        vec![("III_TOKEN".into(), "image".into())],
    )
    .unwrap();
    assert!(!env.contains_key("III_TOKEN") && !env.contains_key("III_NAMESPACE"));
}

/// The adapter sets the engine route and the worker name; no request,
/// manifest or image value replaces them.
#[test]
fn allow_list_cannot_override_url_engine_url_or_worker_name() {
    let mut req = request();
    req.engine_url = "ws://127.0.0.1:49200".into();
    req.worker_name = "orders".into();
    req.env = [
        ("III_URL", "ws://evil.test:1"),
        ("III_ENGINE_URL", "ws://evil.test:2"),
        ("III_WORKER_NAME", "other"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let env = super::linux::worker_env(
        &req,
        &project(&[("III_URL", "ws://evil.test:3"), ("III_WORKER_NAME", "x")]),
        vec![("III_ENGINE_URL".into(), "ws://evil.test:4".into())],
    )
    .unwrap();
    let gateway = format!("ws://{}:49200", crate::wire::SEALED_ENGINE_GATEWAY);
    assert_eq!(env["III_URL"], gateway);
    assert_eq!(env["III_ENGINE_URL"], gateway);
    assert_eq!(env["III_WORKER_NAME"], "orders");
}

/// Rev 3.6d, round 4: the sealed cache holds `~/.iii` and every folder above
/// it to the host rule (`home_folders`): a sticky folder passes (review
/// F1), and group write with a private group (decision 3); write by others
/// without the sticky bit, or another owner, refuse.
#[test]
fn the_sealed_cache_holds_home_iii_to_the_host_rule() {
    let tmp = private_tmp();
    let home = tmp.path().join("home");
    super::linux::directory(&home).unwrap();
    let reference = "docker.io/library/fixture:local";
    warm_cache(&home, reference);
    let cached = || super::artifact::cached(&home, "node", Some(reference)).is_ok();
    let iii = home.join(".iii");
    let gid = std::os::unix::fs::MetadataExt::gid(&fs::metadata(&iii).unwrap());
    let group = crate::worker_vm::private_group(gid);
    for (mode, found) in [
        (0o775, group),
        (0o777, false),
        (0o1777, true),
        (0o700, true),
    ] {
        fs::set_permissions(&iii, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(cached(), found, "{mode:o}");
    }
    let me = super::linux::effective_uid();
    if me != 0 {
        crate::worker_vm::WALK_EUID.set(Some(me + 1));
        let foreign = cached();
        crate::worker_vm::WALK_EUID.set(None);
        assert!(!foreign);
    }
}

/// Rev 3.6f: a cache entry of another user is refused, never set private.
#[test]
fn a_cache_entry_of_another_user_is_refused() {
    if super::linux::effective_uid() == 0 {
        return;
    }
    let mode = || fs::metadata("/").unwrap().permissions().mode();
    let before = mode();
    let root = File::open("/").unwrap();
    assert!(!super::artifact::cache_entry(&root, "rootfs folder", 0o700));
    assert_eq!(mode(), before);
}
