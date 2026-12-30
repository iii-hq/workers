//! The process scan: `/proc/<pid>/stat` of every process, opened relative
//! to `/proc` (`openat`), read into one buffer and closed: the pid, the
//! parent, the start time, user and system time and the resident set, all
//! from that one file. Only while `system::on-processes` or
//! `system::on-workers` is observed (see `streams`).
//!
//! The name is `comm`, which the kernel cuts at 15 bytes; a name that long
//! is replaced, for the rows reported only, by the base name of the
//! command's first argument when that starts with it.

use std::ffi::CStr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use super::{Root, fields, lines, parse_u64};
use crate::procs::{Name, Proc};

pub struct Scanner {
    root: Root,
    dir: Option<OwnedFd>,
    buf: Vec<u8>,
    /// Clock ticks a second (`CLK_TCK`), page size, and the boot time in
    /// ms since the epoch.
    tick: u64,
    page: u64,
    boot_ms: u64,
}

/// The fields of a `stat` line the scan keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat<'a> {
    pub comm: &'a [u8],
    pub state: u8,
    pub ppid: u32,
    /// utime + stime, ticks.
    pub cpu_ticks: u64,
    /// Ticks after boot.
    pub start_ticks: u64,
    /// Pages.
    pub rss: u64,
}

/// `pid (comm) state ppid … utime stime … starttime vsize rss …`; `comm`
/// may hold spaces and parentheses, so it ends at the last `)`.
pub fn parse_stat(data: &[u8]) -> Option<Stat<'_>> {
    let open = data.iter().position(|&b| b == b'(')?;
    let close = data.iter().rposition(|&b| b == b')')?;
    let comm = data.get(open + 1..close)?;
    let mut f = fields(data.get(close + 1..)?);
    let state = *f.next()?.first()?;
    let ppid = u32::try_from(parse_u64(f.next()?)?).ok()?;
    // Fields 5 to 13 (pgrp … cmajflt), then utime and stime.
    let mut f = f.skip(9);
    let utime = parse_u64(f.next()?)?;
    let stime = parse_u64(f.next()?)?;
    // cutime cstime priority nice num_threads itrealvalue, then starttime.
    let mut f = f.skip(6);
    let start_ticks = parse_u64(f.next()?)?;
    let _vsize = f.next()?;
    let rss = parse_u64(f.next()?).unwrap_or(0);
    Some(Stat {
        comm,
        state,
        ppid,
        cpu_ticks: utime + stime,
        start_ticks,
        rss,
    })
}

/// `btime` of `/proc/stat`: when the machine booted, seconds since the
/// epoch.
pub fn boot_time(stat: &[u8]) -> Option<u64> {
    lines(stat).find_map(|l| parse_u64(l.strip_prefix(b"btime ")?))
}

/// The name a person knows a process by: `comm`, or when the kernel cut
/// it at 15 bytes, the base name of `argv0` that it is the start of. A
/// program that rewrote its command line into one string (Chrome's
/// processes do) is the part before the first space (D-49).
pub fn full_name(comm: &[u8], cmdline: &[u8]) -> Vec<u8> {
    if comm.len() < 15 {
        return comm.to_vec();
    }
    let mut args = cmdline.split(|&b| b == 0).filter(|a| !a.is_empty());
    let mut argv0 = args.next().unwrap_or_default();
    if args.next().is_none() {
        argv0 = argv0.split(|&b| b == b' ').next().unwrap_or_default();
    }
    let base = argv0.rsplit(|&b| b == b'/').next().unwrap_or_default();
    if base.len() > comm.len() && base.starts_with(comm) {
        base.to_vec()
    } else {
        comm.to_vec()
    }
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new(Root::default())
    }
}

impl Scanner {
    pub fn new(root: Root) -> Self {
        // SAFETY: plain queries of the system's constants.
        let (tick, page) = unsafe {
            (
                libc::sysconf(libc::_SC_CLK_TCK),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        let boot_ms = std::fs::read(root.path("proc/stat"))
            .ok()
            .and_then(|s| boot_time(&s))
            .unwrap_or(0)
            * 1_000;
        Self {
            dir: None,
            buf: vec![0; 4096],
            tick: u64::try_from(tick).ok().filter(|t| *t > 0).unwrap_or(100),
            page: u64::try_from(page).ok().filter(|p| *p > 0).unwrap_or(4096),
            boot_ms,
            root,
        }
    }

    fn proc_dir(&mut self) -> Option<i32> {
        if self.dir.is_none() {
            let path =
                std::ffi::CString::new(self.root.path("proc").as_os_str().as_encoded_bytes())
                    .ok()?;
            // SAFETY: a NUL-terminated path; the descriptor is owned below.
            let fd = unsafe {
                libc::open(
                    path.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return None;
            }
            // SAFETY: `fd` is a descriptor this process just opened.
            self.dir = Some(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        self.dir.as_ref().map(|d| d.as_raw_fd())
    }

    /// `<pid>/<file>` under `/proc`, read whole into the buffer.
    fn read(&mut self, pid: u32, file: &[u8]) -> Option<usize> {
        let dir = self.proc_dir()?;
        let mut path = [0u8; 40];
        let mut digits = [0u8; 10];
        let mut n = pid;
        let mut d = digits.len();
        loop {
            d -= 1;
            digits[d] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let digits = &digits[d..];
        let len = digits.len() + 1 + file.len();
        if len >= path.len() {
            return None;
        }
        path[..digits.len()].copy_from_slice(digits);
        path[digits.len()] = b'/';
        path[digits.len() + 1..len].copy_from_slice(file);
        let path = CStr::from_bytes_until_nul(&path).ok()?;
        // SAFETY: `dir` is an open directory and `path` NUL-terminated; the
        // descriptor is closed by its owner.
        let fd = unsafe { libc::openat(dir, path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        // SAFETY: as above.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut len = 0;
        loop {
            if len == self.buf.len() {
                self.buf.resize(self.buf.len() * 2, 0);
            }
            // SAFETY: the buffer has `buf.len() - len` bytes free at `len`.
            let n = unsafe {
                libc::read(
                    fd.as_raw_fd(),
                    self.buf[len..].as_mut_ptr().cast(),
                    self.buf.len() - len,
                )
            };
            match n {
                0 => return Some(len),
                n if n > 0 => len += n as usize,
                _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                _ => return None,
            }
        }
    }

    /// Every process now into `out` (cleared first).
    pub fn scan(&mut self, out: &mut Vec<Proc>) {
        out.clear();
        let Ok(entries) = std::fs::read_dir(self.root.path("proc")) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = parse_u64(name.as_encoded_bytes()).and_then(|p| u32::try_from(p).ok())
            else {
                continue;
            };
            let Some(len) = self.read(pid, b"stat") else {
                continue;
            };
            let Some(stat) = parse_stat(&self.buf[..len]) else {
                continue;
            };
            if stat.state == b'Z' {
                continue;
            }
            out.push(Proc {
                pid,
                ppid: stat.ppid,
                start_ms: self.boot_ms + stat.start_ticks * 1_000 / self.tick,
                cpu_ns: stat.cpu_ticks * (1_000_000_000 / self.tick),
                rss: stat.rss * self.page,
                name: Name::new(stat.comm),
            });
        }
    }

    /// The name to report for `p` (see [`full_name`]).
    pub fn name(&mut self, p: &Proc) -> String {
        if p.name.len() < 15 {
            return p.name.to_text();
        }
        let cmdline = self
            .read(p.pid, b"cmdline")
            .map(|len| self.buf[..len].to_vec())
            .unwrap_or_default();
        String::from_utf8_lossy(&full_name(p.name.as_bytes(), &cmdline)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_line_with_a_tricky_comm_parses() {
        let line = b"4242 (tmux: server (1)) S 1 4242 4242 0 -1 4194560 2786 0 0 0 1234 567 0 0 20 0 1 0 98765 12345678 2048 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n";
        let s = parse_stat(line).unwrap();
        assert_eq!(s.comm, b"tmux: server (1)");
        assert_eq!(s.state, b'S');
        assert_eq!(s.ppid, 1);
        assert_eq!(s.cpu_ticks, 1_801);
        assert_eq!(s.start_ticks, 98_765);
        assert_eq!(s.rss, 2_048);
        assert!(parse_stat(b"12 (x").is_none());
        assert!(parse_stat(b"").is_none());
    }

    #[test]
    fn a_cut_name_takes_the_command_it_is_the_start_of() {
        assert_eq!(full_name(b"bash", b"/bin/bash\0-l\0"), b"bash");
        assert_eq!(
            full_name(
                b"provider-claude",
                b"/opt/iii/provider-claude-code\0--url\0"
            ),
            b"provider-claude-code"
        );
        // A process that renamed itself keeps its comm.
        assert_eq!(
            full_name(b"iii-compose-rea", b"iii:c:default\0"),
            b"iii-compose-rea"
        );
        assert_eq!(full_name(b"kworker/u64:2-ev", b""), b"kworker/u64:2-ev");
        assert_eq!(boot_time(b"cpu 1\nbtime 1794562985\n"), Some(1_794_562_985));
    }

    /// D-49: Chrome rewrites its command line into one string with spaces;
    /// its name is the program, not the whole line.
    #[test]
    fn a_command_line_rewritten_into_one_string_is_named_by_its_program() {
        assert_eq!(
            full_name(
                b"chrome-headless",
                b"chrome-headless-shell --type=renderer --headless=old --no-sandbox\0"
            ),
            b"chrome-headless-shell"
        );
        assert_eq!(
            full_name(
                b"chrome-headless",
                b"/opt/pw/chrome-headless-shell --type=gpu-process --user-data-dir=/tmp/x\0\0\0"
            ),
            b"chrome-headless-shell"
        );
        // Arguments of their own stay arguments: a space inside one is kept out.
        assert_eq!(
            full_name(
                b"provider-claude",
                b"/opt/my apps/provider-claude-code\0--url\0"
            ),
            b"provider-claude-code"
        );
    }
}
