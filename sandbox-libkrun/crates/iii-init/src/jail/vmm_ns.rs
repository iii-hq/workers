//! `__vmm-ns-v1 <fd>`: the sealed VMM's namespace step. Only the root step's
//! copy at [`super::install::VMM_INSTALLED`] runs it. On a host that
//! restricts user namespaces, the copy's AppArmor profile lets it create the
//! VMM's namespaces and keep its capabilities there. It then execs the
//! adapter (`fd`) back into `__sealed-vmm`; the label stays.
//!
//! ```text
//! boot owner ── exec /proc/self/fd/<pinned copy> __vmm-ns-v1 <fd> ──> this
//!   unshare(user, mount, net, ipc, uts, cgroup); setgroups deny; "0 uid 1"; "0 gid 1"
//!   └─ execveat(fd, "", [_, "__sealed-vmm"], [], AT_EMPTY_PATH) ──> adapter
//! ```
//!
//! On failure it writes one byte to stdout, the adapter's progress pipe:
//! `u` (namespaces refused) or `m` (maps refused). The adapter writes every
//! progress byte after it.

use std::os::fd::RawFd;

/// The mode argument.
pub const MODE: &str = "__vmm-ns-v1";
/// The VMM's namespaces (`confined.rs` in the adapter).
const FLAGS: libc::c_int = libc::CLONE_NEWUSER
    | libc::CLONE_NEWNS
    | libc::CLONE_NEWNET
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUTS
    | libc::CLONE_NEWCGROUP;

/// The executable descriptor: exactly one canonical decimal fd, 3 or more.
fn parse(rest: &[String]) -> Option<RawFd> {
    let [fd] = rest else { return None };
    fd.parse::<RawFd>()
        .ok()
        .filter(|n| *n >= 3 && *fd == n.to_string())
}

/// A host user, not root, with one id per kind, no capabilities and
/// `no_new_privs`. Supplementary groups stay: one may grant `/dev/kvm`.
fn entry_ok(status: &str) -> bool {
    let field = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::split_whitespace)
    };
    let same = |key: &str| {
        field(key).is_some_and(|ids| {
            let ids: Vec<_> = ids.collect();
            ids.len() == 4 && ids.iter().all(|id| *id == ids[0]) && ids[0].parse::<u32>().is_ok()
        })
    };
    let value = |key: &str| {
        field(key)
            .and_then(|mut v| v.next())
            .and_then(|v| u64::from_str_radix(v, 16).ok())
    };
    same("Uid:")
        && same("Gid:")
        && field("Uid:").and_then(|mut ids| ids.next()) != Some("0")
        && ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"]
            .iter()
            .all(|key| value(key) == Some(0))
        && value("NoNewPrivs:") == Some(1)
}

/// One byte to the adapter's progress pipe, then the exit code.
fn refuse(byte: u8) -> i32 {
    // SAFETY: a one-byte write from a valid buffer.
    unsafe { libc::write(1, [byte].as_ptr().cast(), 1) };
    111
}

pub(super) fn main(rest: &[String]) -> i32 {
    let Some(exe) = parse(rest) else {
        eprintln!("iii-jail: {MODE} takes one descriptor");
        return 2;
    };
    if std::env::vars_os().next().is_some()
        || !std::fs::read_to_string("/proc/self/status").is_ok_and(|s| entry_ok(&s))
    {
        eprintln!("iii-jail: {MODE} needs a clean exec without privilege");
        return 2;
    }
    // SAFETY: no failure mode.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    // SAFETY: plain unshare; this process has one thread.
    if unsafe { libc::unshare(FLAGS) } != 0 {
        return refuse(b'u');
    }
    let maps = [
        ("/proc/self/setgroups", "deny".to_string()),
        ("/proc/self/uid_map", format!("0 {uid} 1")),
        ("/proc/self/gid_map", format!("0 {gid} 1")),
    ];
    if maps
        .iter()
        .any(|(path, value)| std::fs::write(path, value).is_err())
    {
        return refuse(b'm');
    }
    let argv = [
        c"sandbox-libkrun".as_ptr(),
        c"__sealed-vmm".as_ptr(),
        std::ptr::null(),
    ];
    let envp = [std::ptr::null::<libc::c_char>()];
    // SAFETY: fcntl on an fd number, then execveat with NUL-terminated
    // arrays that live across the call. It returns only on failure.
    unsafe {
        if libc::fcntl(exe, libc::F_SETFD, libc::FD_CLOEXEC) == 0 {
            libc::syscall(
                libc::SYS_execveat,
                exe,
                c"".as_ptr(),
                argv.as_ptr(),
                envp.as_ptr(),
                libc::AT_EMPTY_PATH,
            );
        }
    }
    111
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_one_canonical_descriptor_is_accepted() {
        assert_eq!(parse(&args(&["3"])), Some(3));
        assert_eq!(parse(&args(&["17"])), Some(17));
        for bad in [
            &[][..],
            &["2"],
            &["-1"],
            &["03"],
            &["+3"],
            &[" 3"],
            &["x"],
            &["3", "4"],
        ] {
            assert_eq!(parse(&args(bad)), None, "{bad:?}");
        }
    }

    const STATUS: &str = "Name:\tiii-sealed-vmm\nUid:\t1000\t1000\t1000\t1000\n\
                          Gid:\t1000\t1000\t1000\t1000\nGroups:\t993 1000\n\
                          NoNewPrivs:\t1\nCapInh:\t0000000000000000\n\
                          CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n\
                          CapBnd:\t000001ffffffffff\nCapAmb:\t0000000000000000\n";

    #[test]
    fn the_entry_is_one_host_user_without_privilege() {
        assert!(entry_ok(STATUS));
        for (from, to) in [
            ("Uid:\t1000\t1000\t1000\t1000", "Uid:\t0\t0\t0\t0"),
            ("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t0\t1000\t1000"),
            ("Gid:\t1000\t1000\t1000\t1000", "Gid:\t1000\t1000\t1000"),
            ("NoNewPrivs:\t1", "NoNewPrivs:\t0"),
            ("CapEff:\t0000000000000000", "CapEff:\t0000000000200000"),
            ("CapAmb:\t0000000000000000", "CapAmb:\t0000000000000001"),
            ("CapPrm:\t0000000000000000\n", ""),
        ] {
            let status = STATUS.replace(from, to);
            assert_ne!(status, STATUS);
            assert!(!entry_ok(&status), "{to:?}");
        }
    }
}
