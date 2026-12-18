//! Entry checks (design sections 4.1, 12). Each check is a function over a
//! parsed `/proc/self/status`, so tests use text fixtures.
//!
//! [`check_process`] runs them in this order; the first failure wins:
//!
//! ```text
//! seccomp     Seccomp: 0                       (first: after it, return values are honest; review H1-A)
//! root        euid != 0
//! ids         uid == euid == suid == fsuid
//! caps        CapInh == CapPrm == CapEff == CapAmb == 0
//! nnp         NoNewPrivs: 1
//! threads     Threads: 1
//! traced      TracerPid: 0                     (defense in depth only)
//! dumpable    prctl(PR_GET_DUMPABLE) != 1
//! ```
//!
//! Then [`check_user_namespace`] (`/proc/self/uid_map` is `0 0 4294967295`),
//! and, outside this module: the argv rules (`cli`), the env rule
//! ([`check_env`]), the descriptors ([`check_fds`]), the arch
//! (`Arch::native`), then the trust file, payload and signature.

use crate::{error::DoorError, role::Role};

/// The fields of `/proc/self/status` the door reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcStatus {
    /// `Uid:` real, effective, saved, filesystem.
    pub uid: [u32; 4],
    pub cap_inh: u64,
    pub cap_prm: u64,
    pub cap_eff: u64,
    pub cap_amb: u64,
    pub no_new_privs: u32,
    /// `Seccomp:` 0 (off), 1 (strict), 2 (filter).
    pub seccomp: u32,
    pub threads: u32,
    pub tracer_pid: u32,
}

impl ProcStatus {
    /// Strict parse: each field above must appear exactly once, as
    /// `<Name>:\t<value>` (`Uid:` has four tab-separated values, `Cap*:` 16
    /// hex digits). A missing, repeated or malformed field is
    /// [`DoorError::StatusUnreadable`]. Other lines are ignored (the kernel
    /// adds fields over time).
    pub fn parse(text: &[u8]) -> Result<ProcStatus, DoorError> {
        let bad = || DoorError::StatusUnreadable;
        let mut uid = None;
        let mut caps: [Option<u64>; 4] = [None; 4];
        let mut nums: [Option<u32>; 4] = [None; 4];
        for line in text.split(|&c| c == b'\n') {
            let Some(colon) = line.iter().position(|&c| c == b':') else {
                continue;
            };
            let (name, rest) = (&line[..colon], &line[colon + 1..]);
            let slot = match name {
                b"Uid" => Field::Uid,
                b"CapInh" => Field::Cap(0),
                b"CapPrm" => Field::Cap(1),
                b"CapEff" => Field::Cap(2),
                b"CapAmb" => Field::Cap(3),
                b"NoNewPrivs" => Field::Num(0),
                b"Seccomp" => Field::Num(1),
                b"Threads" => Field::Num(2),
                b"TracerPid" => Field::Num(3),
                _ => continue,
            };
            let value = rest.strip_prefix(b"\t").ok_or_else(bad)?;
            match slot {
                Field::Uid => {
                    let mut ids = [0u32; 4];
                    let mut parts = value.split(|&c| c == b'\t');
                    for id in &mut ids {
                        *id = parse_decimal(parts.next().ok_or_else(bad)?).ok_or_else(bad)?;
                    }
                    if parts.next().is_some() || uid.replace(ids).is_some() {
                        return Err(bad());
                    }
                }
                Field::Cap(i) => {
                    let v = parse_cap(value).ok_or_else(bad)?;
                    if caps[i].replace(v).is_some() {
                        return Err(bad());
                    }
                }
                Field::Num(i) => {
                    let v = parse_decimal(value).ok_or_else(bad)?;
                    if nums[i].replace(v).is_some() {
                        return Err(bad());
                    }
                }
            }
        }
        let [Some(cap_inh), Some(cap_prm), Some(cap_eff), Some(cap_amb)] = caps else {
            return Err(bad());
        };
        let [
            Some(no_new_privs),
            Some(seccomp),
            Some(threads),
            Some(tracer_pid),
        ] = nums
        else {
            return Err(bad());
        };
        Ok(ProcStatus {
            uid: uid.ok_or_else(bad)?,
            cap_inh,
            cap_prm,
            cap_eff,
            cap_amb,
            no_new_privs,
            seccomp,
            threads,
            tracer_pid,
        })
    }
}

enum Field {
    Uid,
    Cap(usize),
    Num(usize),
}

/// `0` or `[1-9][0-9]*` as a u32 (the kernel's `%u`).
fn parse_decimal(text: &[u8]) -> Option<u32> {
    crate::sigfile::parse_epoch(text)
}

/// Exactly 16 lowercase hex digits (the kernel's `%016llx`).
fn parse_cap(text: &[u8]) -> Option<u64> {
    crate::hex::decode_lower::<8>(text).map(u64::from_be_bytes)
}

pub fn check_seccomp(s: &ProcStatus) -> Result<(), DoorError> {
    if s.seccomp == 0 {
        Ok(())
    } else {
        Err(DoorError::Seccomp)
    }
}
pub fn check_not_root(s: &ProcStatus) -> Result<(), DoorError> {
    if s.uid[1] != 0 {
        Ok(())
    } else {
        Err(DoorError::Root)
    }
}
pub fn check_ids(s: &ProcStatus) -> Result<(), DoorError> {
    if s.uid.iter().all(|&id| id == s.uid[0]) {
        Ok(())
    } else {
        Err(DoorError::Ids)
    }
}
pub fn check_caps(s: &ProcStatus) -> Result<(), DoorError> {
    if s.cap_inh == 0 && s.cap_prm == 0 && s.cap_eff == 0 && s.cap_amb == 0 {
        Ok(())
    } else {
        Err(DoorError::Caps)
    }
}
pub fn check_no_new_privs(s: &ProcStatus) -> Result<(), DoorError> {
    if s.no_new_privs == 1 {
        Ok(())
    } else {
        Err(DoorError::NoNewPrivs)
    }
}
pub fn check_one_thread(s: &ProcStatus) -> Result<(), DoorError> {
    if s.threads == 1 {
        Ok(())
    } else {
        Err(DoorError::Threads)
    }
}
pub fn check_not_traced(s: &ProcStatus) -> Result<(), DoorError> {
    if s.tracer_pid == 0 {
        Ok(())
    } else {
        Err(DoorError::Traced)
    }
}
/// `dumpable` is the value of `prctl(PR_GET_DUMPABLE)`. Only 0 (not
/// dumpable) and 2 (`SUID_DUMP_ROOT`) pass: 1 and a failed call refuse.
pub fn check_dumpable(dumpable: i32) -> Result<(), DoorError> {
    match dumpable {
        0 | 2 => Ok(()),
        _ => Err(DoorError::Dumpable),
    }
}

/// All of the above, in the module's order.
pub fn check_process(s: &ProcStatus, dumpable: i32) -> Result<(), DoorError> {
    check_seccomp(s)?;
    check_not_root(s)?;
    check_ids(s)?;
    check_caps(s)?;
    check_no_new_privs(s)?;
    check_one_thread(s)?;
    check_not_traced(s)?;
    check_dumpable(dumpable)
}

#[cfg(any(target_os = "linux", test))]
/// Whether a `uid_map` text is the initial user namespace's: one line,
/// `0 0 4294967295` (the kernel pads the numbers with spaces).
pub fn uid_map_is_initial(text: &[u8]) -> bool {
    let Some(line) = text.strip_suffix(b"\n") else {
        return false;
    };
    if line.contains(&b'\n') {
        return false;
    }
    let fields: Vec<&[u8]> = line
        .split(|c| *c == b' ')
        .filter(|f| !f.is_empty())
        .collect();
    fields == [&b"0"[..], b"0", b"4294967295"]
}

/// Refuse ([`DoorError::UserNamespace`]) unless the door runs in the initial
/// user namespace: in a namespace its caller owns, uid 0 is not root (the
/// root-owned trust file proves nothing) and the caller may mount over
/// files the door reads. Read after the seccomp check, so the answer is the
/// kernel's.
#[cfg(target_os = "linux")]
pub fn check_user_namespace() -> Result<(), DoorError> {
    match std::fs::read("/proc/self/uid_map") {
        Ok(text) if text.len() <= 4096 && uid_map_is_initial(&text) => Ok(()),
        _ => Err(DoorError::UserNamespace),
    }
}

/// Role `vmm` needs an empty environment ([`DoorError::VmmEnv`]).
pub fn check_env(role: Role, env_is_empty: bool) -> Result<(), DoorError> {
    match role.env_rule() {
        crate::role::EnvRule::Empty if !env_is_empty => Err(DoorError::VmmEnv),
        _ => Ok(()),
    }
}

/// The most bytes [`read_status`] accepts.
#[cfg(target_os = "linux")]
const STATUS_MAX: usize = 64 * 1024;
/// `PROC_SUPER_MAGIC` (`f_type` is `i64` on glibc and `u64` on musl).
#[cfg(target_os = "linux")]
const PROC_SUPER_MAGIC: i64 = 0x9fa0;

/// Read `/proc/self/status` (review H1 fix 1): open it on a descriptor >= 3
/// with `O_RDONLY|O_CLOEXEC`, refuse unless `fstatfs` reports
/// `PROC_SUPER_MAGIC`, fill every output buffer with a known pattern before
/// each call and refuse if a call did not write it, read to EOF, at most 64
/// KiB. Any failure is [`DoorError::StatusUnreadable`].
///
/// Why each step holds against a static filter (`SECCOMP_RET_ERRNO|0` makes
/// a call return 0 and do nothing): a faked `openat` returns descriptor 0
/// (refused: below 3); a faked `fstatfs` leaves the pattern in `f_type`
/// (refused); a faked `read` returns 0 bytes (an empty text does not parse).
/// A static filter cannot make a call return a positive count.
#[cfg(target_os = "linux")]
pub fn read_status() -> Result<Vec<u8>, DoorError> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let bad = DoorError::StatusUnreadable;
    // SAFETY: a constant NUL-terminated path; the result is checked.
    let raw = unsafe {
        libc::open(
            c"/proc/self/status".as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if raw < 3 {
        // Below 0: the open failed. 0 to 2: the standard descriptors were
        // closed, or a filter faked the call; either way, refuse (and do
        // not close what this door may not own).
        return Err(bad);
    }
    // SAFETY: `raw` is a descriptor this call just opened.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };

    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the pattern covers the whole struct; fstatfs writes into it.
    let fs = unsafe {
        std::ptr::write_bytes(fs.as_mut_ptr(), 0xa5, 1);
        if libc::fstatfs(fd.as_raw_fd(), fs.as_mut_ptr()) != 0 {
            return Err(bad);
        }
        fs.assume_init()
    };
    if fs.f_type as i64 != PROC_SUPER_MAGIC {
        return Err(bad);
    }

    let mut text = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    loop {
        chunk.fill(0xa5);
        // SAFETY: `chunk` is valid for its length.
        let n = unsafe { libc::read(fd.as_raw_fd(), chunk.as_mut_ptr().cast(), chunk.len()) };
        if n < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(bad);
        }
        let n = n as usize;
        if n == 0 {
            break;
        }
        if n > chunk.len() || text.len() + n > STATUS_MAX {
            return Err(bad);
        }
        text.extend_from_slice(&chunk[..n]);
    }
    if text.is_empty() {
        return Err(bad);
    }
    Ok(text)
}

/// `prctl(PR_GET_DUMPABLE)`.
#[cfg(target_os = "linux")]
pub fn dumpable() -> i32 {
    // SAFETY: PR_GET_DUMPABLE reads one flag of this process.
    unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) }
}

/// The payload and signature descriptors: open (`fcntl(F_GETFD)`), >= 3,
/// different, and set `FD_CLOEXEC` on both before anything else runs (review
/// L1). `sig` `None` is `-`. Failure: [`DoorError::Fds`].
#[cfg(target_os = "linux")]
pub fn check_fds(payload: i32, sig: Option<i32>) -> Result<(), DoorError> {
    if payload < 3 || sig.is_some_and(|s| s < 3 || s == payload) {
        return Err(DoorError::Fds);
    }
    for fd in std::iter::once(payload).chain(sig) {
        // SAFETY: F_GETFD/F_SETFD read and set the flags of a descriptor
        // number; a closed number gives EBADF.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } != 0 {
            return Err(DoorError::Fds);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real `/proc/self/status` of a door caller (Linux 7.0), fields the
    /// door does not read included.
    const GOOD: &str = "Name:\tiii-door\n\
Umask:\t0002\n\
State:\tR (running)\n\
Tgid:\t4242\n\
Ngid:\t0\n\
Pid:\t4242\n\
PPid:\t4200\n\
TracerPid:\t0\n\
Uid:\t1000\t1000\t1000\t1000\n\
Gid:\t1000\t1000\t1000\t1000\n\
FDSize:\t64\n\
Groups:\t4 24 27 1000 \n\
Threads:\t1\n\
SigQ:\t0/127311\n\
CapInh:\t0000000000000000\n\
CapPrm:\t0000000000000000\n\
CapEff:\t0000000000000000\n\
CapBnd:\t000001ffffffffff\n\
CapAmb:\t0000000000000000\n\
NoNewPrivs:\t1\n\
Seccomp:\t0\n\
Seccomp_filters:\t0\n\
Speculation_Store_Bypass:\tthread vulnerable\n\
Cpus_allowed_list:\t0-15\n\
voluntary_ctxt_switches:\t1\n";

    fn parsed(text: &str) -> Result<ProcStatus, DoorError> {
        ProcStatus::parse(text.as_bytes())
    }

    fn with(from: &str, to: &str) -> String {
        assert!(GOOD.contains(from), "{from:?}");
        GOOD.replacen(from, to, 1)
    }

    #[test]
    fn parses_a_caller_and_admits_it() {
        let s = parsed(GOOD).unwrap();
        assert_eq!(
            s,
            ProcStatus {
                uid: [1000; 4],
                cap_inh: 0,
                cap_prm: 0,
                cap_eff: 0,
                cap_amb: 0,
                no_new_privs: 1,
                seccomp: 0,
                threads: 1,
                tracer_pid: 0,
            }
        );
        assert_eq!(check_process(&s, 0), Ok(()));
        assert_eq!(check_process(&s, 2), Ok(()));
    }

    #[test]
    fn each_check_refuses_its_field() {
        let cases = [
            (with("Seccomp:\t0", "Seccomp:\t2"), DoorError::Seccomp),
            (with("Seccomp:\t0", "Seccomp:\t1"), DoorError::Seccomp),
            (
                with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t0\t0\t0\t0"),
                DoorError::Root,
            ),
            (
                with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t0\t1000\t1000"),
                DoorError::Root,
            ),
            (
                with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t0\t1000\t1000\t1000"),
                DoorError::Ids,
            ),
            (
                with(
                    "Uid:\t1000\t1000\t1000\t1000",
                    "Uid:\t1000\t1000\t1001\t1000",
                ),
                DoorError::Ids,
            ),
            (
                with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t1000\t1000\t0"),
                DoorError::Ids,
            ),
            (
                with("CapInh:\t0000000000000000", "CapInh:\t0000000000000001"),
                DoorError::Caps,
            ),
            (
                with("CapPrm:\t0000000000000000", "CapPrm:\t0000000000200000"),
                DoorError::Caps,
            ),
            (
                with("CapEff:\t0000000000000000", "CapEff:\t8000000000000000"),
                DoorError::Caps,
            ),
            (
                with("CapAmb:\t0000000000000000", "CapAmb:\t0000000000000400"),
                DoorError::Caps,
            ),
            (
                with("NoNewPrivs:\t1", "NoNewPrivs:\t0"),
                DoorError::NoNewPrivs,
            ),
            (with("Threads:\t1", "Threads:\t2"), DoorError::Threads),
            (with("TracerPid:\t0", "TracerPid:\t4200"), DoorError::Traced),
        ];
        for (text, want) in cases {
            let s = parsed(&text).unwrap();
            assert_eq!(check_process(&s, 0), Err(want), "{text}");
        }
        // The bounding set is not an entry rule (design section 4.1).
        let s = parsed(&with(
            "CapBnd:\t000001ffffffffff",
            "CapBnd:\t0000000000000000",
        ))
        .unwrap();
        assert_eq!(check_process(&s, 0), Ok(()));
    }

    #[test]
    fn seccomp_is_checked_first() {
        // A filter can fake every other answer, so its refusal must win.
        let text = with("Seccomp:\t0", "Seccomp:\t2")
            .replacen("Uid:\t1000\t1000\t1000\t1000", "Uid:\t0\t0\t0\t0", 1)
            .replacen("NoNewPrivs:\t1", "NoNewPrivs:\t0", 1);
        assert_eq!(
            check_process(&parsed(&text).unwrap(), 1),
            Err(DoorError::Seccomp)
        );
    }

    #[test]
    fn dumpable_one_or_a_failed_call_refuses() {
        let s = parsed(GOOD).unwrap();
        for d in [1, -1, 3] {
            assert_eq!(check_process(&s, d), Err(DoorError::Dumpable), "{d}");
        }
    }

    #[test]
    fn every_malformed_or_missing_field_refuses() {
        let cases = [
            String::new(),
            "\n".to_string(),
            GOOD.replacen("Seccomp:\t0\n", "", 1),
            GOOD.replacen("NoNewPrivs:\t1\n", "", 1),
            GOOD.replacen("Threads:\t1\n", "", 1),
            GOOD.replacen("TracerPid:\t0\n", "", 1),
            GOOD.replacen("CapAmb:\t0000000000000000\n", "", 1),
            GOOD.replacen("Uid:\t1000\t1000\t1000\t1000\n", "", 1),
            format!("{GOOD}Seccomp:\t0\n"),
            format!("{GOOD}Uid:\t1000\t1000\t1000\t1000\n"),
            format!("{GOOD}CapEff:\t0000000000000000\n"),
            with("Seccomp:\t0", "Seccomp: 0"),
            with("Seccomp:\t0", "Seccomp:\t"),
            with("Seccomp:\t0", "Seccomp:\t00"),
            with("Seccomp:\t0", "Seccomp:\t0 "),
            with("Seccomp:\t0", "Seccomp:\t-0"),
            with("Seccomp:\t0", "Seccomp:\t4294967296"),
            with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t1000\t1000"),
            with(
                "Uid:\t1000\t1000\t1000\t1000",
                "Uid:\t1000\t1000\t1000\t1000\t1",
            ),
            with("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000 1000 1000 1000"),
            with("CapEff:\t0000000000000000", "CapEff:\t000000000000000"),
            with("CapEff:\t0000000000000000", "CapEff:\t00000000000000000"),
            with("CapEff:\t0000000000000000", "CapEff:\t000000000000000A"),
        ];
        for text in cases {
            assert_eq!(parsed(&text), Err(DoorError::StatusUnreadable), "{text:?}");
        }
        // Look-alike names are other fields, not a second `Seccomp:`.
        assert_eq!(parsed(GOOD).unwrap().seccomp, 0);
        assert!(GOOD.contains("Seccomp_filters:"));
    }

    #[test]
    fn uid_maps() {
        assert!(uid_map_is_initial(b"         0          0 4294967295\n"));
        assert!(uid_map_is_initial(b"0 0 4294967295\n"));
        for bad in [
            &b"         0       1000          1\n"[..],
            b"         0          0 4294967295",
            b"         0          0 4294967294\n",
            b"         0          0 4294967295\n         0          0          1\n",
            b"",
            b"\n",
        ] {
            assert!(!uid_map_is_initial(bad), "{bad:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_test_runs_in_the_initial_user_namespace_or_says_so() {
        let text = std::fs::read("/proc/self/uid_map").unwrap();
        assert_eq!(check_user_namespace().is_ok(), uid_map_is_initial(&text));
    }

    #[test]
    fn env_rule() {
        assert_eq!(check_env(Role::Vmm, true), Ok(()));
        assert_eq!(check_env(Role::Vmm, false), Err(DoorError::VmmEnv));
        assert_eq!(check_env(Role::Jail, false), Ok(()));
        assert_eq!(check_env(Role::Jail, true), Ok(()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_this_process_status() {
        let text = read_status().unwrap();
        let s = ProcStatus::parse(&text).unwrap();
        // SAFETY: getuid has no failure mode.
        let uid = unsafe { libc::getuid() };
        assert_eq!(s.uid[0], uid);
        assert!(s.threads >= 1);
        assert!(matches!(dumpable(), 0..=2));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn descriptors_must_be_distinct_open_and_high() {
        use std::os::fd::AsRawFd;
        let a = std::fs::File::open("/proc/self/status").unwrap();
        let b = std::fs::File::open("/proc/self/status").unwrap();
        let (a, b) = (a.as_raw_fd(), b.as_raw_fd());
        // SAFETY: clear the flag to see check_fds set it again.
        unsafe { libc::fcntl(a, libc::F_SETFD, 0) };
        assert_eq!(check_fds(a, Some(b)), Ok(()));
        assert_eq!(check_fds(a, None), Ok(()));
        // SAFETY: reads the flags of an open descriptor.
        assert_ne!(
            unsafe { libc::fcntl(a, libc::F_GETFD) } & libc::FD_CLOEXEC,
            0
        );
        assert_eq!(check_fds(a, Some(a)), Err(DoorError::Fds));
        assert_eq!(check_fds(2, Some(b)), Err(DoorError::Fds));
        assert_eq!(check_fds(a, Some(0)), Err(DoorError::Fds));
        assert_eq!(check_fds(a, Some(-1)), Err(DoorError::Fds));
        assert_eq!(check_fds(i32::MAX, None), Err(DoorError::Fds));
    }
}

/// The review's H1-A attack against real kernel state: a process sets
/// no_new_privs and attaches a static seccomp filter, then runs the entry
/// checks. Each case runs in a fresh copy of this test binary (the filter
/// stays for the life of the process).
#[cfg(all(test, target_os = "linux"))]
mod seccomp_tests {
    use super::*;

    const HELPER_ENV: &str = "III_DOOR_SECCOMP_HELPER";
    const HELPER_TEST: &str = "entry::seccomp_tests::helper";
    /// Exit codes of the helper.
    const ADMITTED: i32 = 0;
    const REFUSED_SECCOMP: i32 = 20;
    const REFUSED_STATUS: i32 = 21;
    const REFUSED_OTHER: i32 = 22;
    const SETUP_FAILED: i32 = 23;

    /// `SECCOMP_RET_ALLOW` and `SECCOMP_RET_ERRNO | 0`.
    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_FAKE_SUCCESS: u32 = 0x0005_0000;

    fn stmt(code: u16, k: u32) -> libc::sock_filter {
        libc::sock_filter {
            code,
            jt: 0,
            jf: 0,
            k,
        }
    }

    fn jeq(k: u32, jt: u8) -> libc::sock_filter {
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
            jt,
            jf: 0,
            k,
        }
    }

    /// A filter that makes every syscall in `fake` return 0 without running
    /// it, and allows the rest; on every thread (TSYNC: the status file shows
    /// the first thread, and the test runs on another one).
    fn attach(fake: &[i64]) -> Result<(), String> {
        let mut prog = vec![stmt((libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16, 0)];
        for (i, nr) in fake.iter().enumerate() {
            // Jump to the RET_FAKE_SUCCESS at the end.
            let to_fake = (fake.len() - i) as u8;
            prog.push(jeq(*nr as u32, to_fake));
        }
        prog.push(stmt((libc::BPF_RET | libc::BPF_K) as u16, RET_ALLOW));
        prog.push(stmt((libc::BPF_RET | libc::BPF_K) as u16, RET_FAKE_SUCCESS));
        let fprog = libc::sock_fprog {
            len: prog.len() as u16,
            filter: prog.as_mut_ptr(),
        };
        // SAFETY: plain prctl and seccomp calls on a valid program.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(format!("nnp: {}", std::io::Error::last_os_error()));
            }
            if libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &fprog as *const libc::sock_fprog,
            ) != 0
            {
                return Err(format!("seccomp: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    /// The helper: only active in a child started by [`run`].
    #[test]
    fn helper() {
        let Ok(case) = std::env::var(HELPER_ENV) else {
            return;
        };
        let fake: Vec<i64> = match case.as_str() {
            "none" => Vec::new(),
            "allow-all" => vec![-1],
            // musl opens with SYS_open on x86_64, glibc with SYS_openat.
            #[cfg(target_arch = "x86_64")]
            "fake-openat" => vec![libc::SYS_openat, libc::SYS_open],
            #[cfg(not(target_arch = "x86_64"))]
            "fake-openat" => vec![libc::SYS_openat],
            "fake-fstatfs" => vec![libc::SYS_fstatfs],
            "fake-read" => vec![libc::SYS_read],
            "fake-prctl" => vec![libc::SYS_prctl],
            _ => std::process::exit(SETUP_FAILED),
        };
        if case != "none" && attach(&fake).is_err() {
            std::process::exit(SETUP_FAILED);
        }
        let verdict = read_status()
            .and_then(|text| ProcStatus::parse(&text))
            .and_then(|s| check_seccomp(&s));
        std::process::exit(match verdict {
            Ok(()) => ADMITTED,
            Err(DoorError::Seccomp) => REFUSED_SECCOMP,
            Err(DoorError::StatusUnreadable) => REFUSED_STATUS,
            Err(_) => REFUSED_OTHER,
        });
    }

    fn run(case: &str) -> i32 {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([HELPER_TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(HELPER_ENV, case)
            .output()
            .unwrap();
        out.status.code().unwrap_or(-1)
    }

    #[test]
    fn a_static_filter_is_refused_however_it_answers() {
        // Control: the same helper without a filter reads `Seccomp: 0` (the
        // test runner itself has no filter here).
        let own = ProcStatus::parse(&read_status().unwrap()).unwrap();
        if own.seccomp == 0 {
            assert_eq!(run("none"), ADMITTED);
        }
        // A filter that allows everything still shows in the status file.
        assert_eq!(run("allow-all"), REFUSED_SECCOMP);
        // A filter that fakes the prctl answers does not hide itself.
        assert_eq!(run("fake-prctl"), REFUSED_SECCOMP);
        // Fakes of the reads themselves can only make the read fail.
        assert_eq!(run("fake-openat"), REFUSED_STATUS);
        assert_eq!(run("fake-fstatfs"), REFUSED_STATUS);
        assert_eq!(run("fake-read"), REFUSED_STATUS);
    }
}
