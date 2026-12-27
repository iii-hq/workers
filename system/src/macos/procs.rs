//! macOS's process table for the observed-only streams: `proc_listpids`
//! lists the pids, one `proc_pidinfo(PROC_PIDTASKALLINFO)` per process
//! reads its parent, start time, name, CPU time and resident memory.
//!
//! The kernel answers that call only for the caller's own processes (or
//! for every process to root), so a worker run as a person lists that
//! person's processes: `proc_listpids(PROC_UID_ONLY)` asks for those
//! alone, and saves a refused call per system daemon. CPU time comes in
//! Mach ticks (a 24 MHz clock on Apple Silicon, nanoseconds on Intel).
//!
//! There are no containers to measure: Docker Desktop and the like run
//! them in a Linux VM ([`NoContainers`]).

use std::ffi::c_void;
use std::time::Instant;

use crate::procs::{Name, Proc};
use crate::streams::ContainerUsage;

/// `proc_listpids` selectors (`<sys/proc_info.h>`).
const PROC_ALL_PIDS: u32 = 1;
const PROC_UID_ONLY: u32 = 4;

pub struct Scanner {
    /// The pid list, kept from one scan to the next.
    pids: Vec<i32>,
    /// Mach ticks to nanoseconds: `ns = ticks * numer / denom`.
    numer: u64,
    denom: u64,
    /// `Some(uid)`: list that user's processes only (not root).
    uid: Option<u32>,
}

/// `mach_timebase_info_data_t`.
#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
}

impl Default for Scanner {
    fn default() -> Self {
        let mut timebase = Timebase { numer: 1, denom: 1 };
        // SAFETY: fills the two fields of the struct passed.
        if unsafe { mach_timebase_info(&mut timebase) } != 0 || timebase.denom == 0 {
            timebase = Timebase { numer: 1, denom: 1 };
        }
        // SAFETY: no arguments, no failure.
        let uid = unsafe { libc::geteuid() };
        Self {
            pids: Vec::new(),
            numer: u64::from(timebase.numer),
            denom: u64::from(timebase.denom),
            uid: (uid != 0).then_some(uid),
        }
    }
}

impl Scanner {
    /// Every readable process now, into `out` (cleared first).
    pub fn scan(&mut self, out: &mut Vec<Proc>) {
        out.clear();
        if !self.list() {
            return;
        }
        let size = std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
        for &pid in &self.pids {
            if pid <= 0 {
                continue;
            }
            // SAFETY: an all-zero `proc_taskallinfo` (integers and arrays)
            // is valid; the kernel writes at most `size` bytes into it.
            let mut info: libc::proc_taskallinfo = unsafe { std::mem::zeroed() };
            let n = unsafe {
                libc::proc_pidinfo(
                    pid,
                    libc::PROC_PIDTASKALLINFO,
                    0,
                    (&raw mut info).cast::<c_void>(),
                    size,
                )
            };
            if n != size || info.pbsd.pbi_status == libc::SZOMB {
                continue;
            }
            let bsd = &info.pbsd;
            let task = &info.ptinfo;
            let ticks = task.pti_total_user.saturating_add(task.pti_total_system);
            out.push(Proc {
                pid: pid as u32,
                ppid: bsd.pbi_ppid,
                start_ms: bsd.pbi_start_tvsec * 1_000 + bsd.pbi_start_tvusec / 1_000,
                cpu_ns: ticks_to_ns(ticks, self.numer, self.denom),
                rss: task.pti_resident_size,
                name: Name::new(name_of(&bsd.pbi_name, &bsd.pbi_comm)),
            });
        }
    }

    /// The chat a process works for: macOS does not show another process's
    /// environment, so its usage counts for the worker that started it.
    pub fn chat(&mut self, _pid: u32) -> Option<String> {
        None
    }

    /// The pids into `self.pids`, the list grown until it holds them all.
    fn list(&mut self) -> bool {
        let (kind, arg) = match self.uid {
            Some(uid) => (PROC_UID_ONLY, uid),
            None => (PROC_ALL_PIDS, 0),
        };
        let item = std::mem::size_of::<i32>();
        if self.pids.is_empty() {
            // SAFETY: a size query: no buffer, the bytes needed returned.
            let need = unsafe { libc::proc_listpids(kind, arg, std::ptr::null_mut(), 0) };
            if need <= 0 {
                return false;
            }
            self.pids.resize(need as usize / item + 64, 0);
        }
        for _ in 0..3 {
            let bytes = (self.pids.len() * item) as libc::c_int;
            // SAFETY: `pids` has room for `bytes`; the kernel writes at most
            // that many and returns how many.
            let got = unsafe {
                libc::proc_listpids(kind, arg, self.pids.as_mut_ptr().cast::<c_void>(), bytes)
            };
            if got < 0 {
                self.pids.clear();
                return false;
            }
            let count = got as usize / item;
            if count < self.pids.len() {
                // Zero the tail a longer earlier list left.
                self.pids[count..].iter_mut().for_each(|p| *p = 0);
                return true;
            }
            // Full: there may be more.
            let len = self.pids.len();
            self.pids.resize(len * 2, 0);
        }
        true
    }

    /// The name to show: the full one the kernel keeps (32 bytes; when it
    /// fills them, the executable's file name from its path).
    pub fn name(&mut self, p: &Proc) -> String {
        if p.name.len() < 32 {
            return p.name.to_text();
        }
        let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: `path` has the room said; the kernel NUL-terminates.
        let n = unsafe {
            libc::proc_pidpath(
                p.pid as libc::c_int,
                path.as_mut_ptr().cast::<c_void>(),
                path.len() as u32,
            )
        };
        if n > 0 {
            let full = &path[..n as usize];
            let base = full.rsplit(|&b| b == b'/').next().unwrap_or(full);
            if base.starts_with(p.name.as_bytes()) {
                return String::from_utf8_lossy(base).into_owned();
            }
        }
        p.name.to_text()
    }
}

/// `pbi_name` (up to 32 bytes) when the kernel set it, else `pbi_comm`.
fn name_of<'a>(name: &'a [libc::c_char], comm: &'a [libc::c_char]) -> &'a [u8] {
    let text = |chars: &'a [libc::c_char]| -> &'a [u8] {
        // SAFETY: `c_char` and `u8` have one layout.
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(chars.as_ptr().cast::<u8>(), chars.len()) };
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        &bytes[..end]
    };
    let full = text(name);
    if full.is_empty() { text(comm) } else { full }
}

fn ticks_to_ns(ticks: u64, numer: u64, denom: u64) -> u64 {
    if numer == denom {
        return ticks;
    }
    (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64
}

/// macOS has no containers of its own to measure.
#[derive(Debug, Default)]
pub struct NoContainers(());

impl NoContainers {
    pub fn supported(&self) -> bool {
        false
    }

    pub fn scan(&mut self, _now: Instant) -> Vec<ContainerUsage> {
        Vec::new()
    }

    pub fn reset(&mut self) {}

    pub fn has_baseline(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_ticks_become_nanoseconds() {
        // Apple Silicon: 125/3 (a 24 MHz clock).
        assert_eq!(ticks_to_ns(24_000_000, 125, 3), 1_000_000_000);
        assert_eq!(ticks_to_ns(5, 1, 1), 5);
    }

    #[test]
    fn the_kernel_name_is_preferred_to_the_short_one() {
        let mut name = [0 as libc::c_char; 32];
        let mut comm = [0 as libc::c_char; 16];
        for (i, b) in b"com.apple.WebKit".iter().enumerate() {
            comm[i] = *b as libc::c_char;
        }
        assert_eq!(name_of(&name, &comm), b"com.apple.WebKit");
        for (i, b) in b"com.apple.WebKit.WebContent".iter().enumerate() {
            name[i] = *b as libc::c_char;
        }
        assert_eq!(name_of(&name, &comm), b"com.apple.WebKit.WebContent");
    }

    #[test]
    fn this_mac_lists_its_own_processes() {
        let mut scanner = Scanner::default();
        let mut procs = Vec::new();
        scanner.scan(&mut procs);
        let me = std::process::id();
        let found = procs.iter().find(|p| p.pid == me).expect("this process");
        assert!(found.rss > 0 && found.start_ms > 0);
        assert!(!found.name.is_empty());
        // Burn some CPU and see it counted.
        let before = found.cpu_ns;
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 50 {
            x = x.wrapping_add(std::hint::black_box(1));
        }
        std::hint::black_box(x);
        scanner.scan(&mut procs);
        let after = procs.iter().find(|p| p.pid == me).unwrap().cpu_ns;
        assert!(after >= before + 20_000_000, "{before} -> {after}");
    }
}
