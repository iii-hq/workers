// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! C2 (R8): the folder proxy's confinement on macOS (design 3.4): Seatbelt
//! in place of Landlock and seccomp (`confine.rs`, Linux).
//!
//! ```text
//! roots checked -> F_GETPATH of each pinned root -> sandbox_init:
//!   deny default; no process-info of others (S0, P33)
//!   file-read* beneath a read-only root; file-read* file-write*
//!   file-write-setugid beneath a writable one; nothing else by path; no
//!   network, fork, exec or IPC
//! threads start (the profile holds for the whole process)
//! ```
//!
//! The rules are paths: a host rename of a root after the start makes its
//! rule miss, and every operation there fails (EPERM): fail closed. The
//! proxy's own checks (beneath, no link, no mount, identity) stay the
//! boundary; the profile is the second layer.
use std::ffi::{CStr, CString, c_char};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// The profile template; [`confine`] appends one rule per root, then
/// [`NO_III`].
pub(super) const PROXY_PROFILE: &str = include_str!("proxy.sb");

/// The second layer of P10: no data of a `.iii` (any ASCII case, trailing
/// `.` or ` `) at any depth is read or written, whatever the proxy's own
/// checks do. Its metadata stays (`platform::is_iii_object` stats it). The
/// last matching rule wins: this follows the root rules.
const NO_III: &str = "(deny file-read-data file-write* file-write-setugid (regex #\"/\\.[iI][iI][iI][. ]*(/|$)\"))\n";

unsafe extern "C" {
    /// libsandbox (libSystem): apply `profile` (SBPL text, `flags` 0) to
    /// this process, with `parameters` as NULL-terminated key, value pairs.
    fn sandbox_init_with_parameters(
        profile: *const c_char,
        flags: u64,
        parameters: *const *const c_char,
        errorbuf: *mut *mut c_char,
    ) -> libc::c_int;
    fn sandbox_free_error(errorbuf: *mut c_char);
}

/// `(path, read_only)` of each pinned root, from `F_GETPATH`: only for the
/// profile's rules, never an admission fact.
pub(super) fn paths(roots: &[(OwnedFd, bool)]) -> io::Result<Vec<(PathBuf, bool)>> {
    roots
        .iter()
        .map(|(fd, read_only)| Ok((crate::sealed::platform::fd_path(fd.as_fd())?, *read_only)))
        .collect()
}

/// The profile text and its parameters for `roots`.
fn profile(roots: &[(PathBuf, bool)]) -> io::Result<(String, Vec<(CString, CString)>)> {
    let mut text = String::from(PROXY_PROFILE);
    let mut parameters = Vec::with_capacity(roots.len());
    for (j, (path, read_only)) in roots.iter().enumerate() {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "folder proxy: a root path is not absolute",
            ));
        }
        let key = format!("ROOT_{j}");
        let access = if *read_only {
            "file-read*"
        } else {
            // `file-write*` leaves out `file-write-setugid`: without it a
            // chmod drops a set-ID bit silently and a clear is EPERM. The
            // proxy's own rule (`write.rs`, `set_id_refused`) stays the check.
            "file-read* file-write* file-write-setugid"
        };
        text.push_str(&format!("(allow {access} (subpath (param \"{key}\")))\n"));
        let value = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
        parameters.push((CString::new(key).expect("no NUL"), value));
    }
    text.push_str(NO_III);
    Ok((text, parameters))
}

/// `sandbox_init` with [`PROXY_PROFILE`] plus, per root `(path, read_only)`,
/// `file-read*` (and `file-write*` `file-write-setugid` when writable)
/// beneath `path`. The paths
/// come from [`paths`], taken before. At least one root.
pub(super) fn confine(roots: &[(PathBuf, bool)]) -> io::Result<()> {
    if roots.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "folder proxy: no root to confine to",
        ));
    }
    let (text, parameters) = profile(roots)?;
    let text = CString::new(text).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let mut list: Vec<*const c_char> = parameters
        .iter()
        .flat_map(|(k, v)| [k.as_ptr(), v.as_ptr()])
        .collect();
    list.push(std::ptr::null());
    let mut error: *mut c_char = std::ptr::null_mut();
    // SAFETY: NUL-terminated profile and parameter strings that outlive the
    // call, a NULL-terminated list and a writable error pointer.
    let r = unsafe { sandbox_init_with_parameters(text.as_ptr(), 0, list.as_ptr(), &mut error) };
    if r == 0 {
        return Ok(());
    }
    let why = if error.is_null() {
        "unknown error".to_owned()
    } else {
        // SAFETY: libsandbox gave a NUL-terminated message; freed once.
        let why = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        unsafe { sandbox_free_error(error) };
        why
    };
    Err(io::Error::other(format!(
        "folder proxy: sandbox_init failed: {why}"
    )))
}

/// Design 3.5 check 5: [`confine`] with one read-only root applies here.
/// Only for the adapter's short `__seatbelt-check` child: the profile holds
/// for the rest of its life.
#[cfg(sealed_hvf)]
pub(crate) fn apply_for_check() -> io::Result<()> {
    confine(&[(PathBuf::from("/var/empty"), true)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[test]
    fn the_profile_has_one_rule_per_root_and_the_two_process_info_denies() {
        let roots = [
            (PathBuf::from("/Users/a/ro \"x\""), true),
            (PathBuf::from("/Users/a/rw"), false),
        ];
        let (text, parameters) = profile(&roots).unwrap();
        assert!(text.starts_with("(version 1)"));
        assert!(text.contains("\n(deny default)\n"));
        assert!(text.contains("\n(deny process-info*)\n"));
        assert!(text.contains("\n(deny process-info-codesignature)\n"));
        assert!(text.ends_with(&format!(
            "(allow file-read* (subpath (param \"ROOT_0\")))\n\
             (allow file-read* file-write* file-write-setugid (subpath (param \"ROOT_1\")))\n{NO_III}"
        )));
        // The paths travel as parameters, never as profile text.
        assert!(!text.contains("/Users/a"));
        assert_eq!(parameters[0].1.as_bytes(), b"/Users/a/ro \"x\"");
        assert_eq!(parameters[1].0.as_bytes(), b"ROOT_1");
        assert!(!text.contains("(allow network"));
        assert!(!text.contains("(allow process"));
        assert!(profile(&[(PathBuf::from("rel"), true)]).is_err());
        assert!(confine(&[]).is_err());
    }

    /// The child half of `seatbelt_confines_the_proxy_to_its_roots`: it
    /// confines itself to `ro` (read-only) and `rw`, then probes. One line
    /// per probe on stdout: `<name> ok` or `<name> <errno>`.
    #[test]
    #[ignore = "run by seatbelt_confines_the_proxy_to_its_roots in a child"]
    fn confined_child() {
        let Some(base) = std::env::var_os("C2_SEATBELT_BASE") else {
            return;
        };
        let base = PathBuf::from(base);
        let open = |p: &str| std::fs::File::open(base.join(p)).unwrap();
        let roots = [
            (OwnedFd::from(open("ro")), true),
            (OwnedFd::from(open("rw")), false),
        ];
        confine(&paths(&roots).unwrap()).unwrap();
        // The harness prints the test name before this line.
        println!();
        let report = |name: &str, r: std::io::Result<()>| match r {
            Ok(()) => println!("{name} ok"),
            Err(e) => println!("{name} {}", e.raw_os_error().unwrap_or(-1)),
        };
        report("read-ro", std::fs::read(base.join("ro/f")).map(drop));
        report("read-rw", std::fs::read(base.join("rw/f")).map(drop));
        report("write-rw", std::fs::write(base.join("rw/new"), b"x"));
        report("write-ro", std::fs::write(base.join("ro/new"), b"x"));
        report(
            "read-outside",
            std::fs::read(base.join("outside")).map(drop),
        );
        report("write-outside", std::fs::write(base.join("outside2"), b"x"));
        report("read-etc", std::fs::read("/etc/passwd").map(drop));
        report("list-base", std::fs::read_dir(&base).map(drop));
        report("read-iii", std::fs::read(base.join("rw/.iii/f")).map(drop));
        report("read-III", std::fs::read(base.join("rw/.III/f")).map(drop));
        report("write-iii", std::fs::write(base.join("rw/.iii/g"), b"x"));
        report(
            "stat-iii",
            std::fs::symlink_metadata(base.join("rw/.iii")).map(drop),
        );
        report("read-iiii", std::fs::read(base.join("rw/.iiii")).map(drop));
        // A chmod that reaches the host with the asked mode, set-ID bits too.
        let chmod = |p: &str, mode: u32| -> std::io::Result<()> {
            use std::os::unix::fs::PermissionsExt;
            let path = base.join(p);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
            let got = std::fs::metadata(&path)?.permissions().mode() & 0o7777;
            if got == mode {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("mode {got:o}")))
            }
        };
        report("setgid-rw", chmod("rw/sg", 0o2644));
        report("clear-setuid-rw", chmod("rw/su", 0o755));
        report("setgid-ro", chmod("ro/f", 0o2644));
        report("setgid-iii", chmod("rw/.iii/f", 0o2644));
        report(
            "spawn",
            std::process::Command::new("/usr/bin/true")
                .status()
                .map(drop),
        );
        report(
            "connect",
            std::net::TcpStream::connect("127.0.0.1:9").map(drop),
        );
        // Another process of this user: its process-info is denied.
        let parent = unsafe { libc::getppid() };
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        // SAFETY: a pid, a flavor and an output buffer of its size.
        let n = unsafe {
            libc::proc_pidinfo(
                parent,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size_of::<libc::proc_bsdinfo>() as i32,
            )
        };
        report(
            "proc-info",
            if n > 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            },
        );
        // The held descriptors still work (fds opened before the profile).
        report(
            "held-root",
            crate::folder_proxy::sys::open(roots[1].0.as_fd(), b"f", libc::O_RDONLY, 0)
                .map(drop)
                .map_err(std::io::Error::from_raw_os_error),
        );
    }

    #[test]
    fn seatbelt_confines_the_proxy_to_its_roots() {
        let d = tempfile::tempdir().unwrap();
        // The child names its objects by path: no symlink on the way (the
        // profile grants no read of `/var`, a link to `/private/var`). The
        // proxy itself uses its held fds only.
        let base = d.path().canonicalize().unwrap();
        for sub in ["ro", "rw"] {
            std::fs::create_dir(base.as_path().join(sub)).unwrap();
            std::fs::write(base.as_path().join(sub).join("f"), b"x").unwrap();
        }
        std::fs::write(base.as_path().join("outside"), b"x").unwrap();
        std::fs::create_dir(base.as_path().join("rw/.iii")).unwrap();
        std::fs::write(base.as_path().join("rw/.iii/f"), b"x").unwrap();
        std::fs::write(base.as_path().join("rw/.iiii"), b"x").unwrap();
        for (name, mode) in [
            ("rw/sg", 0o644),
            ("rw/su", 0o4755),
            ("ro/f", 0o644),
            ("rw/.iii/f", 0o644),
        ] {
            use std::os::unix::fs::PermissionsExt;
            let path = base.as_path().join(name);
            std::fs::write(&path, b"x").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "folder_proxy::confine_macos::tests::confined_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("C2_SEATBELT_BASE", base.as_path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let got = |name: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(&format!("{name} ")))
                .unwrap_or_else(|| {
                    panic!(
                        "no {name} in {text}\n{}",
                        String::from_utf8_lossy(&out.stderr)
                    )
                })
                .to_owned()
        };
        for name in [
            "read-ro",
            "read-rw",
            "write-rw",
            "held-root",
            "stat-iii",
            "setgid-rw",
            "clear-setuid-rw",
            "read-iiii",
        ] {
            assert_eq!(got(name), "ok", "{name}: {text}");
        }
        for name in [
            "write-ro",
            "read-outside",
            "write-outside",
            "read-etc",
            "list-base",
            "read-iii",
            "read-III",
            "write-iii",
            "spawn",
            "connect",
            "proc-info",
        ] {
            assert_ne!(got(name), "ok", "{name}: {text}");
        }
        // Refused by the profile, not changed: EPERM and the host mode kept.
        for (name, path) in [("setgid-ro", "ro/f"), ("setgid-iii", "rw/.iii/f")] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(got(name), libc::EPERM.to_string(), "{name}: {text}");
            let mode = std::fs::metadata(base.join(path))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o644, "{name}");
        }
        assert!(!d.path().join("ro/new").exists());
        assert!(!d.path().join("outside2").exists());
        assert!(d.path().join("rw/new").exists());
    }
}
