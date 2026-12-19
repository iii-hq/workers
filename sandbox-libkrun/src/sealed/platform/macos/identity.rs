// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent A. Host and process identity for reclaim (P47, P48) and the
//! memory watchdog's sample (P42).

use super::super::{HostId, ProcId, ProcState};
use std::ffi::CStr;
use std::io;
use std::mem::{MaybeUninit, size_of};

/// `IOPlatformUUID` (as `gethostuuid`, which the kernel takes from the
/// platform expert), `kern.bootsessionuuid`, `pidns` 0.
pub(in crate::sealed::platform) fn host_id() -> io::Result<HostId> {
    let mut uuid = [0u8; 16];
    // A zero deadline: the kernel has it at boot; never wait for it.
    let wait = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a 16-byte buffer, as `uuid_t`, and a valid timespec.
    let machine = if unsafe { libc::gethostuuid(uuid.as_mut_ptr(), &wait) } == 0 && uuid != [0; 16]
    {
        Some(uuid_text(&uuid))
    } else {
        None
    };
    let boot = sysctl_text(c"kern.bootsessionuuid")?;
    if boot.is_empty() {
        return Err(io::Error::other("no boot session id"));
    }
    Ok(HostId {
        machine,
        boot,
        pidns: 0,
    })
}

/// Upper-case, hyphenated: as `ioreg` and `system_profiler` show it.
fn uuid_text(uuid: &[u8; 16]) -> String {
    let hex: String = uuid.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// A string `sysctl`, without its NUL.
fn sysctl_text(name: &CStr) -> io::Result<String> {
    let mut buf = [0u8; 128];
    let mut len = buf.len();
    // SAFETY: a NUL-terminated name, a writable buffer of `len` bytes, no new value.
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let text = CStr::from_bytes_until_nul(&buf[..len.min(buf.len())])
        .map(CStr::to_bytes)
        .unwrap_or(&buf[..len.min(buf.len())]);
    std::str::from_utf8(text)
        .map(|t| t.trim().to_owned())
        .map_err(|_| io::Error::other("sysctl value is not text"))
}

fn raw_pid(pid: u32) -> Option<libc::c_int> {
    libc::c_int::try_from(pid).ok().filter(|&p| p > 0)
}

/// `proc_pidinfo(PROC_PIDTBSDINFO)`: `pbi_start_tvsec * 1_000_000 +
/// pbi_start_tvusec`; `SZOMB` is `Zombie`. That flavor does not find a
/// zombie (`ESRCH`), and refuses a process of another user (`EPERM`): then
/// [`zombie`] asks `kern.proc.pid`, which does both (a recorded pid that
/// another user's process reuses reads as another start: gone).
pub(in crate::sealed::platform) fn proc_id(pid: u32) -> io::Result<Option<ProcId>> {
    let Some(raw) = raw_pid(pid) else {
        return Ok(None);
    };
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: a writable buffer of `size` bytes for this flavor.
    let n = unsafe {
        libc::proc_pidinfo(
            raw,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n <= 0 {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::ESRCH | libc::EPERM) => zombie(raw),
            _ => Err(e),
        };
    }
    if n != size {
        return Err(io::Error::other("short process info"));
    }
    // SAFETY: the kernel filled all `size` bytes.
    let info = unsafe { info.assume_init() };
    if info.pbi_pid != pid {
        return Err(io::Error::other("process info of another pid"));
    }
    let start = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)
        .and_then(|us| us.checked_add(info.pbi_start_tvusec))
        .ok_or_else(|| io::Error::other("process start time out of range"))?;
    Ok(Some(ProcId {
        pid,
        start,
        state: if info.pbi_status == libc::SZOMB {
            ProcState::Zombie
        } else {
            ProcState::Live
        },
    }))
}

/// `struct kinfo_proc` of `<sys/sysctl.h>` (64-bit): its size and, in its
/// first member `kp_proc` (`struct extern_proc`), the offsets of
/// `p_starttime` (`struct timeval`), `p_stat` and `p_pid`. The libc crate
/// has no Apple `kinfo_proc`; a test checks these against `proc_pidinfo`.
const KINFO_PROC_SIZE: usize = 648;
const P_STARTTIME: usize = 0;
const P_STAT: usize = 36;
const P_PID: usize = 40;

/// `pid` by `sysctl(CTL_KERN, KERN_PROC, KERN_PROC_PID)`, which also lists
/// zombies: `None` when no process has it, `Zombie` when it is one.
fn zombie(pid: libc::c_int) -> io::Result<Option<ProcId>> {
    let info = kinfo_proc(pid)?;
    let Some(info) = info else {
        return Ok(None);
    };
    let at = |offset: usize, len: usize| &info[offset..offset + len];
    let field_pid = libc::c_int::from_ne_bytes(at(P_PID, 4).try_into().unwrap_or_default());
    if field_pid != pid {
        return Err(io::Error::other("process info of another pid"));
    }
    let sec = i64::from_ne_bytes(at(P_STARTTIME, 8).try_into().unwrap_or_default());
    let usec = i32::from_ne_bytes(at(P_STARTTIME + 8, 4).try_into().unwrap_or_default());
    let start = u64::try_from(sec)
        .ok()
        .and_then(|s| s.checked_mul(1_000_000))
        .zip(u64::try_from(usec).ok())
        .and_then(|(s, us)| s.checked_add(us))
        .ok_or_else(|| io::Error::other("process start time out of range"))?;
    Ok(Some(ProcId {
        pid: pid as u32,
        start,
        // A process that `proc_pidinfo` did not find and that is not a
        // zombie is still being made or ended: not gone.
        state: if u32::from(info[P_STAT]) == libc::SZOMB {
            ProcState::Zombie
        } else {
            ProcState::Live
        },
    }))
}

/// The raw `kinfo_proc` of `pid`; `None` when no process has it.
fn kinfo_proc(pid: libc::c_int) -> io::Result<Option<[u8; KINFO_PROC_SIZE]>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut buf = [0u64; KINFO_PROC_SIZE / 8];
    let mut len = KINFO_PROC_SIZE;
    // SAFETY: a 4-entry name, an 8-aligned writable buffer of `len` bytes,
    // no new value.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            4,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    match len {
        0 => Ok(None),
        KINFO_PROC_SIZE => {
            let mut out = [0u8; KINFO_PROC_SIZE];
            for (chunk, word) in out.chunks_exact_mut(8).zip(buf) {
                chunk.copy_from_slice(&word.to_ne_bytes());
            }
            Ok(Some(out))
        }
        _ => Err(io::Error::other("unexpected kinfo_proc size")),
    }
}

/// `proc_pid_rusage(RUSAGE_INFO_V2)` `ri_phys_footprint`; `ESRCH` is `None`.
pub(in crate::sealed::platform) fn memory_footprint(pid: u32) -> io::Result<Option<u64>> {
    let Some(raw) = raw_pid(pid) else {
        return Ok(None);
    };
    let mut usage = MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: a writable `rusage_info_v2` for the V2 flavor.
    if unsafe { libc::proc_pid_rusage(raw, libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) } != 0 {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::ESRCH) => Ok(None),
            _ => Err(e),
        };
    }
    // SAFETY: the call succeeded and filled the V2 record.
    Ok(Some(unsafe { usage.assume_init() }.ri_phys_footprint))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `kinfo_proc` layout above, against `proc_pidinfo`.
    #[test]
    fn the_sysctl_view_of_a_live_process_is_its_bsd_info() {
        let me = std::process::id();
        let bsd = proc_id(me).unwrap().unwrap();
        let sysctl = zombie(me as libc::c_int).unwrap().unwrap();
        assert_eq!(sysctl, bsd);
        assert_eq!(zombie(i32::MAX).unwrap(), None);
    }

    /// A killed child before its reap: `proc_pidinfo` does not find it, the
    /// sysctl view does, as `Zombie` with its start (`P_STAT`).
    #[test]
    #[allow(clippy::zombie_processes)]
    fn the_sysctl_view_finds_a_zombie() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id() as libc::c_int;
        let live = zombie(pid).unwrap().unwrap();
        assert_eq!(live.state, ProcState::Live);
        child.kill().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while zombie(pid).unwrap().unwrap().state != ProcState::Zombie {
            assert!(std::time::Instant::now() < deadline, "no zombie");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(zombie(pid).unwrap().unwrap().start, live.start);
        child.wait().unwrap();
        assert_eq!(zombie(pid).unwrap(), None);
    }

    /// A process of another user (launchd, root): `proc_pidinfo` refuses
    /// it (`EPERM`); its identity still reads, so a recorded pid that such a
    /// process reuses is another start, not "cannot be checked".
    #[test]
    fn a_process_of_another_user_has_an_identity() {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let launchd = proc_id(1).unwrap().unwrap();
        assert_eq!(launchd.pid, 1);
        assert_eq!(launchd.state, ProcState::Live);
        assert!(launchd.start > 0);
    }

    #[test]
    fn a_uuid_reads_as_ioreg_shows_it() {
        let uuid = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ];
        assert_eq!(uuid_text(&uuid), "01234567-89AB-CDEF-1032-547698BADCFE");
    }
}
