//! macOS listening sockets and open files through `lsof`, limited to this
//! user's processes.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{SocketListener, parse_lsof};

const LSOF_TIMEOUT: Duration = Duration::from_secs(5);

/// `lsof <args>`'s stdout. lsof exits 1 when nothing matched; its stdout is
/// still authoritative.
fn lsof(args: &[&str]) -> Result<String, String> {
    let mut child = Command::new("lsof")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run lsof: {error}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > LSOF_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("lsof timed out".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("lsof failed: {error}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("lsof failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn listeners() -> Result<Vec<SocketListener>, String> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let output = lsof(&[
        "-nP",
        "-a",
        "-u",
        &uid.to_string(),
        "-iTCP",
        "-sTCP:LISTEN",
        "-FpPtn",
    ])?;
    let mut rows = parse_lsof(&output);
    rows.sort_by(|a, b| {
        (a.port, a.family as u8, &a.address).cmp(&(b.port, b.family as u8, &b.address))
    });
    Ok(rows)
}

pub fn open_files(pids: &[u32], keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    if pids.is_empty() {
        return Vec::new();
    }
    let pids = pids
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let Ok(output) = lsof(&["-nP", "-p", &pids, "-Fn"]) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = output
        .lines()
        .filter_map(|line| line.strip_prefix('n'))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && keep(path))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The raw `KERN_PROCARGS2` of `pid` (this user's processes only).
fn procargs2(pid: u32) -> Option<Vec<u8>> {
    let mut argmax: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: mib names an int-valued sysctl and `argmax` is that int.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut argmax as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !ok || argmax <= 0 {
        return None;
    }
    let mut buffer = vec![0_u8; argmax as usize];
    let mut size = buffer.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    // SAFETY: the buffer holds `size` bytes, and the kernel writes at most that.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !ok {
        return None;
    }
    buffer.truncate(size);
    Some(buffer)
}

/// `proc_pidinfo(PROC_PIDTBSDINFO)` of `pid`: its parent and start time.
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: proc_bsdinfo is plain data; all zeroes is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is this function's own proc_bsdinfo, `size` bytes.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (got == size).then_some(info)
}

pub fn parent(pid: u32) -> Option<u32> {
    bsd_info(pid).map(|info| info.pbi_ppid)
}

pub fn start_second(pid: u32) -> Option<u64> {
    bsd_info(pid).map(|info| info.pbi_start_tvsec)
}

/// As finely as macOS keeps it: microseconds since the epoch.
pub fn start_micros(pid: u32) -> Option<u64> {
    bsd_info(pid).map(|info| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

pub fn same_user(pid: u32) -> bool {
    // SAFETY: getuid has no preconditions and cannot fail.
    bsd_info(pid).is_some_and(|info| info.pbi_uid == unsafe { libc::getuid() })
}

/// Whether `pid` has a controlling terminal (`e_tdev`, `NODEV` without one).
pub fn has_terminal(pid: u32) -> bool {
    bsd_info(pid).is_some_and(|info| info.e_tdev != u32::MAX)
}

/// `PROC_PGRP_ONLY` of `<sys/proc_info.h>`, which `libc` doesn't have.
const PROC_PGRP_ONLY: u32 = 2;

/// The processes of group `group`, without the ended ones nobody has waited
/// for yet.
pub fn group_members(group: u32) -> Vec<u32> {
    let mut pids: Vec<libc::pid_t> = vec![0; 1024];
    loop {
        let size = std::mem::size_of_val(pids.as_slice());
        let Ok(size) = libc::c_int::try_from(size) else {
            return Vec::new();
        };
        // SAFETY: the buffer is this function's own, `size` bytes long.
        let got =
            unsafe { libc::proc_listpids(PROC_PGRP_ONLY, group, pids.as_mut_ptr().cast(), size) };
        let Ok(got) = usize::try_from(got) else {
            return Vec::new();
        };
        if got < size as usize {
            pids.truncate(got / std::mem::size_of::<libc::pid_t>());
            break;
        }
        // Full: there may be more.
        let more = pids.len() * 2;
        pids.resize(more, 0);
    }
    pids.into_iter()
        .filter_map(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0 && runs(*pid))
        .collect()
}

/// Whether `pid` still runs. The system says "no such process" of one that
/// ended and "not permitted" of another user's.
fn runs(pid: u32) -> bool {
    match bsd_info(pid) {
        Some(info) => info.pbi_status != libc::SZOMB,
        None => std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM),
    }
}

/// The whole environment `pid` was started with; `None` when macOS leaves it
/// out, as it does for the programs that come with it.
pub fn environ(pid: u32) -> Option<Vec<String>> {
    Some(super::procargs2_env(&procargs2(pid)?)).filter(|environ| !environ.is_empty())
}
