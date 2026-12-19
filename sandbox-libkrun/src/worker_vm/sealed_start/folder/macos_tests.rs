// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R10 admission on macOS without a VM: the walk without `O_PATH`, the
//! ACL rule (P17), local APFS (P9) and privacy. Tests marked `#[ignore]`
//! make disk images (`hdiutil`, no sudo): run them on a Mac with
//! `-- --ignored`.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

fn id(path: &Path) -> ObjectIdentity {
    let meta = std::fs::metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

fn chmod(args: &[&str], path: &Path) {
    let out = Command::new("/bin/chmod")
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Host {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

/// A host root with `a/b`, a reserved `state`, a file, a symlink to `a`
/// and a `.iii`; canonical (`/var` is a link to `/private/var`).
fn host() -> Host {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::create_dir_all(root.join("state/inner")).unwrap();
    std::fs::create_dir_all(root.join(".iii/x")).unwrap();
    std::fs::write(root.join("file"), b"x").unwrap();
    std::fs::write(root.join("a/f"), b"x").unwrap();
    std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
    Host { _dir: dir, root }
}

fn policy(h: &Host) -> FolderPolicy {
    FolderPolicy {
        roots: vec![id(&h.root)],
        reserved: vec![id(&h.root.join("state"))],
        reserved_paths: vec![h.root.join("state")],
    }
}

fn mount(path: &Path, read_only: bool) -> SealMount {
    SealMount {
        host_path: path.to_string_lossy().into_owned(),
        guest_path: "/data".into(),
        kind: SealMountKind::Directory,
        read_only,
    }
}

#[test]
fn the_walk_pins_by_identity_and_refuses_with_a_reason() {
    let h = host();
    let policy = policy(&h);
    for path in [h.root.join("a/b"), h.root.join("a"), h.root.clone()] {
        let (pin, got) = admit_folder(path.to_str().unwrap(), &policy).unwrap();
        assert_eq!(got, id(&path));
        assert_eq!(identity(&pin).unwrap(), got);
    }
    let r = |p: PathBuf| admit_folder(p.to_str().unwrap(), &policy).unwrap_err();
    assert_eq!(r(PathBuf::from("/")), Refusal::Root);
    assert_eq!(r(h.root.join(".iii")), Refusal::ComposeName);
    assert_eq!(r(h.root.join(".III")), Refusal::ComposeName);
    assert_eq!(r(h.root.join("state")), Refusal::Reserved);
    assert_eq!(r(h.root.join("state/inner")), Refusal::Reserved);
    assert_eq!(r(h.root.join("link")), Refusal::Symlink);
    assert_eq!(r(h.root.join("link/b")), Refusal::Symlink);
    assert_eq!(r(h.root.join("absent")), Refusal::Missing);
    assert_eq!(r(h.root.join("file")), Refusal::NotADirectory);
    // `/var` is a link: outside a root every failure is the same.
    let other = tempfile::tempdir().unwrap();
    assert_eq!(r(other.path().to_path_buf()), Refusal::OutsideRoots);
    // The lineage walks up to `/`.
    let (pin, _) = admit_folder(h.root.join("a/b").to_str().unwrap(), &policy).unwrap();
    let line = lineage(&pin).unwrap();
    assert_eq!(line[0], id(&h.root.join("a/b")));
    assert!(line.contains(&id(&h.root)));
    assert_eq!(line.last(), Some(&id(Path::new("/"))));
}

/// No `O_PATH` on macOS: a folder on the way needs search, not read.
#[test]
fn a_folder_on_the_way_needs_search_only() {
    let h = host();
    let policy = policy(&h);
    let a = h.root.join("a");
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o311)).unwrap();
    let admitted = admit_folder(h.root.join("a/b").to_str().unwrap(), &policy);
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o600)).unwrap();
    let refused = admit_folder(h.root.join("a/b").to_str().unwrap(), &policy);
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(admitted.is_ok());
    assert_eq!(refused.unwrap_err(), Refusal::Unavailable);
}

#[test]
fn an_acl_for_others_refuses_the_folder_and_for_a_writable_one_its_parents() {
    let h = host();
    let policy = policy(&h);
    let b = h.root.join("a/b");
    let a = h.root.join("a");
    let ok = |path: &Path, ro: bool| admit_folder_scope(&mount(path, ro), &policy);
    let acl = |r: Result<(File, ObjectIdentity), SandboxError>| {
        matches!(r, Err(SandboxError::SourceRejected(m)) if m.contains("access control list"))
    };
    ok(&b, true).unwrap();
    ok(&b, false).unwrap();
    // Deny entries pass (macOS puts "everyone deny delete" on ~/Documents).
    chmod(&["+a", "everyone deny delete"], &b);
    chmod(&["+a", "everyone deny delete"], &a);
    ok(&b, false).unwrap();
    // The folder itself: both modes.
    chmod(&["+a", "everyone allow add_file"], &b);
    assert!(acl(ok(&b, true)));
    assert!(acl(ok(&b, false)));
    chmod(&["-N"], &b);
    // A folder above: only a writable folder.
    chmod(&["+a", "staff allow delete_child"], &a);
    ok(&b, true).unwrap();
    assert!(acl(ok(&b, false)));
    chmod(&["-N"], &a);
    ok(&b, false).unwrap();
    // The text names the host path and the remedy, S501.
    chmod(&["+a", "everyone allow write"], &b);
    let Err(SandboxError::SourceRejected(text)) = ok(&b, true) else {
        panic!("not S501")
    };
    assert!(text.contains(b.to_str().unwrap()), "{text}");
    assert!(text.contains("chmod -a"), "{text}");
}

#[test]
fn an_exact_file_takes_the_acl_rule_on_itself_and_every_folder_above() {
    let h = host();
    let policy = policy(&h);
    let file = h.root.join("a/f");
    let admit = |ro| admit_host_file(file.to_str().unwrap(), &policy, ro).map(|f| f.identity);
    assert_eq!(admit(true).unwrap(), id(&file));
    assert_eq!(admit(false).unwrap(), id(&file));
    chmod(&["+a", "everyone allow write"], &file);
    assert_eq!(admit(true).unwrap_err(), Refusal::SharedAcl);
    chmod(&["-N"], &file);
    chmod(&["+a", "everyone allow add_file"], &h.root);
    assert_eq!(admit(true).unwrap_err(), Refusal::SharedAcl);
    chmod(&["-N"], &h.root);
    chmod(&["+a", "everyone deny delete"], &h.root);
    assert_eq!(admit(false).unwrap(), id(&file));
    // A link and a special file are refused before any open.
    std::os::unix::fs::symlink(&file, h.root.join("a/l")).unwrap();
    nix::unistd::mkfifo(&h.root.join("a/p"), Mode::S_IRWXU).unwrap();
    let r = |n: &str| {
        admit_host_file(h.root.join(n).to_str().unwrap(), &policy, true).map(|f| f.identity)
    };
    assert_eq!(r("a/l").unwrap_err(), Refusal::Symlink);
    assert_eq!(r("a/p").unwrap_err(), Refusal::NotAFile);
}

#[test]
fn a_local_apfs_folder_outside_privacy_passes() {
    let h = host();
    let pin = File::open(&h.root).unwrap();
    macos::filesystem("folder grant at guest path /data", &pin).unwrap();
    macos::privacy(h.root.to_str().unwrap(), "folder grant at guest path /data").unwrap();
}

/// One attached disk image of `fs` under a private mount point; detached on
/// drop.
struct Image {
    _dir: tempfile::TempDir,
    mount: PathBuf,
}

impl Image {
    fn attach(fs: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let image = base.join("volume.dmg");
        let mount = base.join("mnt");
        std::fs::create_dir(&mount).unwrap();
        for args in [
            vec![
                "create".as_ref(),
                "-quiet".as_ref(),
                "-size".as_ref(),
                "64m".as_ref(),
                "-fs".as_ref(),
                fs.as_ref(),
                "-volname".as_ref(),
                "fxc1".as_ref(),
                image.as_os_str(),
            ],
            vec![
                "attach".as_ref(),
                "-quiet".as_ref(),
                "-nobrowse".as_ref(),
                "-noverify".as_ref(),
                "-mountpoint".as_ref(),
                mount.as_os_str(),
                image.as_os_str(),
            ],
        ] {
            let out = Command::new("/usr/bin/hdiutil")
                .args::<_, &std::ffi::OsStr>(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{fs}: {out:?}");
        }
        Self { _dir: dir, mount }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(&self.mount)
            .status();
    }
}

#[test]
#[ignore = "makes disk images with hdiutil"]
fn a_grant_off_local_apfs_is_s305_with_its_type() {
    for (fs, kind) in [
        ("ExFAT", Some("exfat")),
        ("MS-DOS FAT32", Some("msdos")),
        ("HFS+", Some("hfs")),
        ("Case-sensitive APFS", None),
    ] {
        let image = Image::attach(fs);
        let folder = image.mount.join("data");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("f"), b"x").unwrap();
        let policy = FolderPolicy {
            roots: vec![id(&image.mount)],
            reserved: vec![],
            reserved_paths: vec![],
        };
        for read_only in [true, false] {
            let got = admit_folder_scope(&mount(&folder, read_only), &policy);
            match kind {
                None => {
                    got.unwrap();
                }
                Some(kind) => {
                    let Err(SandboxError::UnsupportedFilesystem(text)) = got else {
                        panic!("{fs}: not S305")
                    };
                    assert!(
                        text.ends_with(&format!(
                            "a sealed grant needs a local APFS volume (this one is {kind})"
                        )),
                        "{text}"
                    );
                }
            }
        }
        // An exact file there: the walk admits it; the file-system check
        // of the wrapper refuses it with the type.
        let file = admit_host_file(folder.join("f").to_str().unwrap(), &policy, true).unwrap();
        let checked = macos::filesystem("exact file /f", &file.pin);
        assert_eq!(checked.is_ok(), kind.is_none(), "{fs}");
    }
}
