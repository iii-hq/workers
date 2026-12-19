// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! C2 (R8): the folder proxy's confinement on macOS (design 3.4): Seatbelt
//! in place of Landlock and seccomp (`confine.rs`, Linux).
//!
//! ```text
//! roots checked -> F_GETPATH of each pinned root -> sandbox_init:
//!   deny default; no process-info of others (S0, P33)
//!   file-read* beneath a read-only root; file-read* file-write* beneath a
//!   writable one; nothing else by path; no network, fork, exec or IPC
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

/// The profile template; [`confine`] appends one rule per root.
pub(super) const PROXY_PROFILE: &str = include_str!("proxy.sb");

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
            "file-read* file-write*"
        };
        text.push_str(&format!("(allow {access} (subpath (param \"{key}\")))\n"));
        let value = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
        parameters.push((CString::new(key).expect("no NUL"), value));
    }
    Ok((text, parameters))
}

/// `sandbox_init` with [`PROXY_PROFILE`] plus, per root `(path, read_only)`,
/// `file-read*` (and `file-write*` when writable) beneath `path`. The paths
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
        let why = unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned();
        unsafe { sandbox_free_error(error) };
        why
    };
    Err(io::Error::other(format!("folder proxy: sandbox_init failed: {why}")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(text.ends_with(
            "(allow file-read* (subpath (param \"ROOT_0\")))\n\
             (allow file-read* file-write* (subpath (param \"ROOT_1\")))\n"
        ));
        // The paths travel as parameters, never as profile text.
        assert!(!text.contains("/Users/a"));
        assert_eq!(parameters[0].1.as_bytes(), b"/Users/a/ro \"x\"");
        assert_eq!(parameters[1].0.as_bytes(), b"ROOT_1");
        assert!(!text.contains("(allow network"));
        assert!(!text.contains("(allow process"));
        assert!(profile(&[(PathBuf::from("rel"), true)]).is_err());
        assert!(confine(&[]).is_err());
    }
}
