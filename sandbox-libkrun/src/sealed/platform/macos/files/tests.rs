// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! macOS file rules without a VM. The tests marked `#[ignore]` make disk
//! images (`hdiutil`, no sudo) or need a privacy-protected folder; run them
//! on a Mac with `cargo test ... -- --ignored`.

use super::*;
use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::process::Command;

fn id(path: &Path) -> ObjectIdentity {
    let m = std::fs::symlink_metadata(path).unwrap();
    (m.dev(), m.ino())
}

fn run(cmd: &mut Command) {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn chmod_acl(args: &[&str], path: &Path) {
    run(Command::new("/bin/chmod").args(args).arg(path));
}

#[test]
fn only_a_local_apfs_volume_passes() {
    let local = libc::MNT_LOCAL as u32;
    assert_eq!(local_apfs_refusal("apfs", local), None);
    assert_eq!(
        local_apfs_refusal("apfs", 0).as_deref(),
        Some("apfs (not a local volume)")
    );
    for kind in [
        "hfs", "exfat", "msdos", "smbfs", "nfs", "afpfs", "webdav", "macfuse", "osxfuse", "lifs",
        "APFS",
    ] {
        assert_eq!(local_apfs_refusal(kind, local).as_deref(), Some(kind));
    }
    // The temporary folder is on the data volume (APFS).
    let dir = tempfile::tempdir().unwrap();
    let root = File::open(dir.path()).unwrap();
    assert_eq!(fs_refusal(root.as_fd()).unwrap(), None);
}

#[test]
fn only_an_allow_entry_for_another_than_the_owner_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let user = nix::unistd::User::from_uid(nix::unistd::geteuid())
        .unwrap()
        .unwrap()
        .name;
    let fails = |path: &Path| others_may_write_acl(File::open(path).unwrap().as_fd()).unwrap();
    assert!(!fails(path), "no list");
    chmod_acl(&["+a", "everyone deny delete"], path);
    assert!(!fails(path), "deny only");
    chmod_acl(
        &["+a", &format!("{user} allow write,add_file,delete_child")],
        path,
    );
    assert!(!fails(path), "the owner's own allow entry");
    chmod_acl(&["+a", "everyone allow list,search,readattr"], path);
    assert!(!fails(path), "read rights only");
    for right in [
        "write",
        "add_file",
        "add_subdirectory",
        "delete",
        "delete_child",
        "writeattr",
        "writeextattr",
        "writesecurity",
        "chown",
    ] {
        chmod_acl(&["+a", &format!("everyone allow {right}")], path);
        assert!(fails(path), "{right}");
        chmod_acl(&["-a", &format!("everyone allow {right}")], path);
        assert!(!fails(path), "{right} removed");
    }
    chmod_acl(&["+a", "staff allow add_file"], path);
    assert!(fails(path), "a group");
    chmod_acl(&["-N"], path);
    chmod_acl(
        &["+a", "everyone allow add_file,file_inherit,only_inherit"],
        path,
    );
    assert!(fails(path), "for children only");
    chmod_acl(&["-N"], path);
    assert!(!fails(path), "removed");
    let file = path.join("f");
    std::fs::write(&file, b"x").unwrap();
    chmod_acl(&["+a", "everyone allow write,append"], &file);
    assert!(fails(&file), "a file");
}

#[test]
fn the_object_iii_resolves_to_is_hidden_under_any_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let root = File::open(dir.path()).unwrap();
    std::fs::create_dir(dir.path().join(".iii")).unwrap();
    let iii = id(&dir.path().join(".iii"));
    // The ASCII rule, whatever the entry.
    for name in [
        &b".iii"[..],
        b".III",
        b".Iii",
        b".iii.",
        b".Iii .",
        b".iii ",
    ] {
        assert!(hidden_iii(root.as_fd(), name, (0, 0)).unwrap(), "{name:?}");
        assert!(iii_alias(root.as_fd(), name).unwrap(), "{name:?}");
    }
    // Any name of the `.iii` object, the rule needs no spelling.
    assert!(hidden_iii(root.as_fd(), b"another-name", iii).unwrap());
    assert!(is_iii_object(root.as_fd(), iii).unwrap());
    // Look-alikes are other names: other objects, visible, creatable.
    for name in [
        ".\u{131}\u{131}\u{131}",
        ".\u{130}\u{130}\u{130}",
        ".\u{ff49}\u{ff49}\u{ff49}",
        ".\u{2172}",
        ".\u{ec}\u{ec}\u{ec}",
        ".i\u{307}ii",
        "iii",
        ".iiii",
    ] {
        let path = dir.path().join(name);
        assert!(!iii_alias(root.as_fd(), name.as_bytes()).unwrap(), "{name}");
        std::fs::create_dir(&path).unwrap();
        let other = id(&path);
        assert_ne!(other, iii, "{name}");
        assert!(
            !hidden_iii(root.as_fd(), name.as_bytes(), other).unwrap(),
            "{name}"
        );
        assert!(!is_iii_object(root.as_fd(), other).unwrap(), "{name}");
    }
}

/// On a case-insensitive volume the file system maps `.III` to `.iii`;
/// on a case-sensitive one it is another name. The rules hold on both.
/// Whether the volume of `dir` tells upper from lower case.
fn case_sensitive(dir: &Path) -> bool {
    let dir = File::open(dir).unwrap();
    // SAFETY: a live descriptor, a scalar query.
    unsafe { libc::fpathconf(dir.as_raw_fd(), libc::_PC_CASE_SENSITIVE) == 1 }
}

fn iii_rules_on(volume: &Path) {
    let dir = tempfile::tempdir_in(volume).unwrap();
    let root = File::open(dir.path()).unwrap();
    // SAFETY: a live descriptor, a scalar query.
    let sensitive = unsafe { libc::fpathconf(root.as_raw_fd(), libc::_PC_CASE_SENSITIVE) } == 1;
    std::fs::create_dir(dir.path().join(".iii")).unwrap();
    let iii = id(&dir.path().join(".iii"));
    let upper = std::fs::symlink_metadata(dir.path().join(".III"));
    if sensitive {
        assert_eq!(
            upper.unwrap_err().kind(),
            io::ErrorKind::NotFound,
            "{volume:?}"
        );
    } else {
        let upper = upper.unwrap();
        assert_eq!((upper.dev(), upper.ino()), iii, "{volume:?}");
        // The listing shows the stored spelling; another spelling still
        // reaches the object, and the object is hidden.
        assert!(hidden_iii(root.as_fd(), b"x", iii).unwrap());
    }
    // The look-alike is its own object on both.
    let look = dir.path().join(".\u{131}\u{131}\u{131}");
    std::fs::create_dir(&look).unwrap();
    assert_ne!(id(&look), iii);
    assert!(!hidden_iii(root.as_fd(), ".\u{131}\u{131}\u{131}".as_bytes(), id(&look)).unwrap());
    // A create of a fold the name rule did not foresee is found by the
    // probe: the new object is what `.iii` resolves to.
    std::fs::remove_dir(dir.path().join(".iii")).unwrap();
    let spelled = dir.path().join(".IiI");
    std::fs::create_dir(&spelled).unwrap();
    assert_eq!(
        is_iii_object(root.as_fd(), id(&spelled)).unwrap(),
        !sensitive,
        "{volume:?}"
    );
}

/// A new name that already resolves to the object `.iii` resolves to is
/// `.iii` too, whatever the spelling (here a second link of a file `.iii`).
#[test]
fn a_name_of_the_object_iii_is_an_alias() {
    let dir = tempfile::tempdir().unwrap();
    let root = File::open(dir.path()).unwrap();
    assert!(!iii_alias(root.as_fd(), b"other").unwrap());
    std::fs::write(dir.path().join(".iii"), b"x").unwrap();
    std::fs::hard_link(dir.path().join(".iii"), dir.path().join("second")).unwrap();
    std::fs::write(dir.path().join("other"), b"x").unwrap();
    assert!(iii_alias(root.as_fd(), b"second").unwrap());
    assert!(!iii_alias(root.as_fd(), b"other").unwrap());
    assert!(!iii_alias(root.as_fd(), b"absent").unwrap());
    assert!(iii_alias(root.as_fd(), b".III").unwrap());
}

/// A grant that holds a protected folder of the account probes it too.
#[test]
fn a_grant_above_a_protected_folder_probes_it() {
    let t = tempfile::tempdir().unwrap();
    // As `privacy_refusal` gives it: resolved (`/var` is a link on macOS).
    let home = resolved_home(t.path());
    let home = home.as_path();
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    std::fs::create_dir_all(home.join("Library/CloudStorage")).unwrap();
    let mut found = protected_below(home, home).unwrap();
    found.sort();
    assert_eq!(
        found,
        [home.join("Documents"), home.join("Library/CloudStorage")]
    );
    assert_eq!(
        protected_below(&home.join("Library"), home).unwrap(),
        [home.join("Library/CloudStorage")]
    );
    assert!(
        protected_below(&home.join("Documents"), home)
            .unwrap()
            .is_empty()
    );
    assert!(
        protected_below(&home.join("Documents/x"), home)
            .unwrap()
            .is_empty()
    );
}

/// Review G6 M1: the protected folders a grant holds are found by
/// identity, so another spelling of the home holds them too.
#[test]
fn a_grant_spelled_another_way_holds_the_same_protected_folders() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    // On case-insensitive APFS the upper-case spelling is the same folder;
    // `/System/Volumes/Data` is where the data volume holds `/Users`.
    let mut spellings = Vec::new();
    if !case_sensitive(&home) {
        spellings.push(PathBuf::from(home.to_str().unwrap().to_uppercase()));
    }
    let data = Path::new("/System/Volumes/Data").join(home.strip_prefix("/").unwrap());
    if data.exists() {
        spellings.push(data);
    }
    for grant in spellings {
        assert_eq!(id(&grant), id(&home), "{grant:?}");
        assert_eq!(
            protected_below(&grant, &home).unwrap(),
            [home.join("Documents")],
            "{grant:?}"
        );
    }
}

/// Review G6 M2: a grant of the home also probes the Full Disk Access
/// folders; a grant that holds other apps' data is refused (each app's data
/// has its own prompt, so no sample stands for all), by any spelling.
#[test]
fn a_grant_that_holds_other_apps_data_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().canonicalize().unwrap();
    for dir in [
        "Library/Mail",
        "Library/Safari",
        "Pictures/Photos Library.photoslibrary",
        "Library/Containers/com.a/Data",
        "Library/Group Containers/group.c",
        "code",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let mut grants = vec![
        "",
        "Library",
        "Library/Containers",
        "Library/Group Containers",
    ];
    if !case_sensitive(&home) {
        grants.push("LIBRARY/group containers");
    }
    for grant in grants {
        let refused = protected_below(&home.join(grant), &home).unwrap_err();
        assert!(
            refused.to_str().unwrap().ends_with("Containers"),
            "{grant:?}: {refused:?}"
        );
        assert!(app_data_text(&refused).contains("each other app"));
    }
    // Inside one app's data: the grant's own probe covers it.
    let inside = home.join("Library/Containers/com.a/Data");
    assert!(protected_below(&inside, &home).unwrap().is_empty());
    std::fs::remove_dir_all(home.join("Library/Containers")).unwrap();
    std::fs::remove_dir_all(home.join("Library/Group Containers")).unwrap();
    let set = |v: Vec<PathBuf>| v.into_iter().collect::<std::collections::BTreeSet<_>>();
    let expect = [
        "Library/Mail",
        "Library/Safari",
        "Pictures/Photos Library.photoslibrary",
    ];
    assert_eq!(
        set(protected_below(&home, &home).unwrap()),
        set(expect.iter().map(|n| home.join(n)).collect())
    );
    assert!(
        protected_below(&home.join("code"), &home)
            .unwrap()
            .is_empty()
    );
}

/// A home reached through a link (`/Users/x -> /Volumes/Homes/x`) is
/// resolved first: a grant outside it holds none of its folders.
#[test]
fn a_linked_home_is_resolved_before_the_walk() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let real = base.join("real-home");
    std::fs::create_dir_all(real.join("Documents")).unwrap();
    std::fs::create_dir_all(real.join("Library/Containers/com.a")).unwrap();
    std::fs::create_dir(base.join("code")).unwrap();
    let linked = base.join("linked-home");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let home = resolved_home(&linked);
    assert_eq!(home, real);
    assert!(
        protected_below(&base.join("code"), &home)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        protected_below(&real.join("Library"), &home).unwrap_err(),
        real.join("Library/Containers")
    );
}

/// Review G6 L1: `/dev/fd/N` is never opened by the probe (that would read
/// from this process's own open file), directly or through a link.
#[test]
fn a_device_path_is_never_probed() {
    use std::io::{Read, Seek, Write};
    use std::os::fd::AsRawFd;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"abc").unwrap();
    file.rewind().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/dev/fd", dir.path().join("fds")).unwrap();
    let n = file.as_raw_fd();
    for path in [
        PathBuf::from(format!("/dev/fd/{n}")),
        dir.path().join(format!("fds/{n}")),
    ] {
        assert_eq!(privacy_refusal(&path).unwrap(), None, "{path:?}");
    }
    let mut left = String::new();
    file.read_to_string(&mut left).unwrap();
    assert_eq!(left, "abc");
}

/// Only a path the admission takes is probed.
#[test]
fn only_a_plain_absolute_path_is_probed() {
    let dir = tempfile::tempdir().unwrap();
    assert!(probe_allowed(dir.path()).unwrap());
    // Not there: admission refuses it, no probe.
    assert!(!probe_allowed(&dir.path().join("absent/p")).unwrap());
    for path in [
        "relative/p",
        "/",
        "/dev",
        "/dev/null",
        "/Users/x/../y",
        "/Users/x/.iii/p",
        "/Users/x/.III",
    ] {
        assert!(!probe_allowed(Path::new(path)).unwrap(), "{path}");
    }
}

#[test]
fn iii_rules_on_the_data_volume() {
    iii_rules_on(&std::env::temp_dir());
}

#[test]
fn a_plain_folder_is_not_private() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(privacy_refusal(dir.path()).unwrap(), None);
    std::fs::write(dir.path().join("f"), b"x").unwrap();
    assert_eq!(privacy_refusal(&dir.path().join("f")).unwrap(), None);
    // Missing, a link, a FIFO: the admission says why.
    std::os::unix::fs::symlink("f", dir.path().join("l")).unwrap();
    nix::unistd::mkfifo(&dir.path().join("p"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    for name in ["absent", "l", "p"] {
        assert_eq!(
            probe(dir.path().join(name), PRIVACY_PROBE, touch).unwrap(),
            Access::Other,
            "{name}"
        );
    }
}

#[test]
fn the_privacy_text_names_the_class_and_the_remedy() {
    let home = Path::new("/Users/someone");
    for (path, class) in [
        ("/Users/someone/Documents/p", Some("Documents")),
        ("/Users/someone/documents/p", Some("Documents")),
        (
            "/System/Volumes/Data/Users/someone/Desktop",
            Some("Desktop"),
        ),
        ("/Users/someone/Downloads/a/b", Some("Downloads")),
        (
            "/Users/someone/Library/Mobile Documents/com~apple~CloudDocs/p",
            Some("iCloud Drive"),
        ),
        (
            "/Users/someone/Library/CloudStorage/Dropbox/p",
            Some("a cloud storage folder"),
        ),
        ("/Volumes/USB/p", Some("a removable or network volume")),
        ("/Users/someone/code/p", None),
        ("/Users/someone/DocumentsX", None),
        ("/Users/other/Documents/p", None),
        ("/Volumes", None),
    ] {
        assert_eq!(protected_class(Path::new(path), home), class, "{path}");
    }
    assert_eq!(
        app_of(Path::new(
            "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/x"
        ))
        .as_deref(),
        Some("Visual Studio Code")
    );
    assert_eq!(app_of(Path::new("/usr/libexec/sshd-session")), None);
    let text = protected_text(Path::new("/nowhere"), Some(PRIVACY_PROBE));
    assert!(
        text.starts_with(
            "the grant is in a folder that macOS protects (TCC): give Full Disk Access to "
        ),
        "{text}"
    );
    assert!(text.contains(", or move the folder"), "{text}");
    assert!(text.ends_with("a privacy prompt may be waiting)"), "{text}");
    assert!(!responsible_app().is_empty());
}

/// A probe that does not answer (a prompt nobody answers) is refused at the
/// deadline; the caller does not wait for it.
#[test]
fn a_probe_without_an_answer_is_refused_in_time() {
    fn prompt(_: &Path) -> Access {
        std::thread::sleep(Duration::from_secs(3));
        Access::Granted
    }
    let start = std::time::Instant::now();
    let found = probe(PathBuf::from("/"), Duration::from_millis(100), prompt).unwrap();
    assert_eq!(found, Access::NoAnswer);
    assert!(start.elapsed() < Duration::from_secs(1));
}

/// Unicode data for `iii_alias`: canonical decomposition (NFD) and full
/// case folding map into the letters `.` and `i` only from U+002E, U+0049
/// and U+0069. Derivation (Python 3, Unicode 15.1):
///
/// ```text
/// [hex(c) for c in range(0x110000) if not 0xd800 <= c <= 0xdfff
///  and (s := NFD(NFD(chr(c)).casefold())) and set(s) <= {'.', 'i'}]
/// == ['0x2e', '0x49', '0x69']
/// ```
///
/// std has no NFD or full fold table; its lower and upper case maps agree
/// on every scalar value, which this test checks.
#[test]
fn only_ascii_case_folds_to_iii() {
    let alphabet = |s: &str| !s.is_empty() && s.chars().all(|c| c == '.' || c == 'i');
    let folds: Vec<char> = (0..=0x10_FFFFu32)
        .filter_map(char::from_u32)
        .filter(|c| {
            alphabet(&c.to_lowercase().to_string())
                || alphabet(&c.to_uppercase().to_string().to_lowercase())
        })
        .collect();
    // U+0131 (dotless i) upper-cases to `I`: a lower/upper round trip, not a
    // fold; APFS keeps it apart (`iii_rules_on`).
    assert_eq!(folds, ['.', 'I', 'i', '\u{131}']);
    assert!(!iii_alias_name(".\u{131}\u{131}\u{131}"));
}

fn iii_alias_name(name: &str) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let root = File::open(dir.path()).unwrap();
    iii_alias(root.as_fd(), name.as_bytes()).unwrap()
}

/// One attached disk image of `fs`, under a private mount point; detached
/// on drop.
struct Image {
    /// Holds the image file until drop.
    _dir: tempfile::TempDir,
    mount: PathBuf,
}

impl Image {
    fn attach(fs: &str, size: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("volume.dmg");
        let mount = dir.path().join("mnt");
        std::fs::create_dir(&mount).unwrap();
        run(Command::new("/usr/bin/hdiutil")
            .args([
                "create", "-quiet", "-size", size, "-fs", fs, "-volname", "fxc1",
            ])
            .arg(&image));
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-quiet", "-nobrowse", "-noverify", "-mountpoint"])
            .arg(&mount)
            .arg(&image));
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
fn every_other_file_system_is_refused_with_its_type() {
    for (fs, kind) in [
        ("APFS", None),
        ("Case-sensitive APFS", None),
        ("ExFAT", Some("exfat")),
        ("MS-DOS FAT32", Some("msdos")),
        ("HFS+", Some("hfs")),
        ("Case-sensitive HFS+", Some("hfs")),
    ] {
        let image = Image::attach(fs, "64m");
        let root = File::open(&image.mount).unwrap();
        assert_eq!(fs_refusal(root.as_fd()).unwrap().as_deref(), kind, "{fs}");
    }
}

#[test]
#[ignore = "makes disk images with hdiutil"]
fn iii_rules_on_a_case_sensitive_volume() {
    let image = Image::attach("Case-sensitive APFS", "64m");
    iii_rules_on(&image.mount);
    let image = Image::attach("APFS", "64m");
    iii_rules_on(&image.mount);
}

#[test]
#[ignore = "makes disk images with hdiutil"]
fn a_file_system_without_lists_has_no_allow_entry() {
    let image = Image::attach("MS-DOS FAT32", "64m");
    let root = File::open(&image.mount).unwrap();
    assert!(!others_may_write_acl(root.as_fd()).unwrap());
}

/// `III_TEST_PRIVACY_PATH`: a path in a folder that macOS privacy guards;
/// `III_TEST_PRIVACY_EXPECT`: `refused` (no Full Disk Access) or `allowed`.
#[test]
#[ignore = "needs a privacy-protected folder"]
fn a_protected_folder_is_refused_at_once() {
    let path = PathBuf::from(std::env::var_os("III_TEST_PRIVACY_PATH").unwrap());
    let expect = std::env::var("III_TEST_PRIVACY_EXPECT").unwrap();
    let start = std::time::Instant::now();
    let text = privacy_refusal(&path).unwrap();
    let took = start.elapsed();
    eprintln!("privacy_refusal({path:?}) = {text:?} in {took:?}");
    assert!(took <= PRIVACY_PROBE + Duration::from_millis(500));
    match expect.as_str() {
        "refused" => {
            let text = text.unwrap();
            assert!(text.contains("(TCC)"), "{text}");
        }
        "allowed" => assert_eq!(text, None),
        other => panic!("III_TEST_PRIVACY_EXPECT={other}"),
    }
}
