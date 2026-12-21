//! A CLI's process group as it is written down beside its account
//! (`<id>.running`). A worker that is killed can't end its CLI: whoever
//! holds the account next does, before anything else happens to the folder.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::now_ms;

/// The group a sign-in's CLI leads, told from a later one with its number by
/// when the computer and the leader started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Group {
    pid: i32,
    boot: String,
    started: String,
}

/// A sign-in that is about to start its CLI, as it is written down first: a
/// worker that is killed before it knows the group leaves this, and nobody can
/// end what may run then. It has an end: the sign-in's own, or the computer's
/// restart.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Starting {
    boot: Option<String>,
    starting_at_ms: u64,
    for_ms: u64,
}

/// Whether a line of `<id>.running` tells when it is over.
pub(crate) fn is_known(line: &str) -> bool {
    serde_json::from_str::<Group>(line).is_ok_and(|group| group.pid > 1)
        || serde_json::from_str::<Starting>(line).is_ok()
}

impl Starting {
    pub fn at(starting_at_ms: u64, limit: Duration) -> Self {
        Self {
            boot: boot(),
            starting_at_ms,
            for_ms: limit.as_millis() as u64,
        }
    }

    /// Whether nothing of it runs any more. A clock that was set back keeps
    /// nobody waiting for longer.
    pub fn over(&self) -> bool {
        let restarted = matches!((boot(), &self.boot), (Some(now), Some(then)) if now != *then);
        restarted || now_ms().abs_diff(self.starting_at_ms) >= self.for_ms
    }
}

#[cfg(unix)]
impl Group {
    /// `None` when this computer doesn't tell when a process started: then
    /// nothing is ended later.
    pub fn of(pid: i32) -> Option<Self> {
        Some(Self {
            pid,
            boot: boot()?,
            started: started(pid)?,
        })
    }

    /// End it if it still runs, and say whether nothing of it is left for
    /// sure. Blocking, at most [`GONE`]. Only a group whose leader is proven
    /// ours gets a signal: its number may be another group's by now.
    pub fn end(&self) -> bool {
        // Nothing outlives the computer's restart.
        if boot().is_some_and(|boot| boot != self.boot) {
            return true;
        }
        if self.pid <= 1 {
            return false;
        }
        match started(self.pid) {
            Some(started) if started == self.started => {
                tracing::warn!(pid = self.pid, "ending the CLI of a sign-in that is over");
                signal(self.pid, libc::SIGKILL);
                let until = std::time::Instant::now() + GONE;
                while runs(self.pid) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
                !runs(self.pid)
            }
            // A number is given out again only once no group has it.
            Some(_) => true,
            // A helper may have stayed when its leader left.
            None => !runs(self.pid),
        }
    }
}

#[cfg(not(unix))]
impl Group {
    pub fn end(&self) -> bool {
        false
    }
}

/// How long a killed group may take to go. A process that got SIGKILL runs
/// no more of its own code, so waiting longer changes nothing.
#[cfg(unix)]
pub(crate) const GONE: Duration = Duration::from_secs(2);

/// To every process of the group.
#[cfg(unix)]
pub(crate) fn signal(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: no pointer. `group` is a session leader's we started, above 1.
    unsafe { libc::kill(-group, signal) };
}

/// Whether the group's leader, a child of ours, ended. What is left of the
/// group is ended with it, before anybody reaps the leader: until then its
/// number can't be another group's.
#[cfg(unix)]
pub(crate) fn ended(leader: libc::pid_t) -> bool {
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    let without_reaping = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: the buffer is one `siginfo_t` and outlives the call.
    let asked = unsafe {
        libc::waitid(
            libc::P_PID,
            leader as libc::id_t,
            info.as_mut_ptr(),
            without_reaping,
        )
    };
    if asked != 0 {
        // Reaped already, by somebody else.
        return true;
    }
    // SAFETY: filled, or as it was: zero, while it runs.
    if unsafe { info.assume_init().si_pid() } == 0 {
        return false;
    }
    signal(leader, libc::SIGKILL);
    true
}

/// Whether the group has a process left that runs. A dead one nobody reaped
/// is none: in a container without an init they stay.
#[cfg(unix)]
pub(crate) fn runs(group: libc::pid_t) -> bool {
    // SAFETY: as above; signal 0 sends nothing.
    let sent = unsafe { libc::kill(-group, 0) };
    // Another answer than "there is none" (one of another user's, or a dead
    // one on macOS) says nothing yet.
    let none = sent < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    !none && has_one_alive(group).unwrap_or(true)
}

/// `None` when the system doesn't tell.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn has_one_alive(group: libc::pid_t) -> Option<bool> {
    let mut processes = std::fs::read_dir("/proc").ok()?.flatten();
    Some(processes.any(|process| {
        let stat = std::fs::read_to_string(process.path().join("stat")).unwrap_or_default();
        // After the name: its state, its parent, its group.
        let mut fields = stat
            .rsplit_once(')')
            .unwrap_or_default()
            .1
            .split_whitespace();
        let state = fields.next();
        fields.nth(1).and_then(|field| field.parse().ok()) == Some(group)
            && !matches!(state, Some("Z" | "X"))
    }))
}

#[cfg(target_os = "macos")]
fn has_one_alive(group: libc::pid_t) -> Option<bool> {
    // `sys/proc_info.h`: the processes of one group.
    const PROC_PGRP_ONLY: u32 = 2;
    // More than a sign-in starts; a full answer may have left some out.
    let mut pids = [0 as libc::pid_t; 1024];
    // SAFETY: the buffer is as long as said and outlives the call.
    let bytes = unsafe {
        libc::proc_listpids(
            PROC_PGRP_ONLY,
            group as u32,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as libc::c_int,
        )
    };
    let bytes = usize::try_from(bytes).ok()?;
    if bytes >= std::mem::size_of_val(&pids) {
        return None;
    }
    let pids = &pids[..bytes / std::mem::size_of::<libc::pid_t>()];
    let runs = |pid: &libc::pid_t| match info(*pid) {
        Ok(info) => info.pbi_status != libc::SZOMB,
        // One on its way out is not found any more; another user's may run.
        Err(error) => error.raw_os_error() != Some(libc::ESRCH),
    };
    Some(pids.iter().filter(|pid| **pid > 0).any(runs))
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_os = "macos"))
))]
fn has_one_alive(_: libc::pid_t) -> Option<bool> {
    None
}

/// What tells this start of the computer from every other.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn boot() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_string())
}

/// When `pid` started, in this boot.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn started(pid: i32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, in parentheses, may hold anything; then the fields from the
    // third on, of which the start is the 22nd.
    let ticks = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    Some(ticks.to_string())
}

#[cfg(target_os = "macos")]
fn boot() -> Option<String> {
    // Not `kern.boottime`, which moves when the clock is set.
    let mut id = [0u8; 64];
    let mut size = id.len();
    // SAFETY: the name ends in a zero, the buffer is `size` long, and both
    // outlive the call.
    let read = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            id.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    let id = std::ffi::CStr::from_bytes_until_nul(&id).ok()?;
    let id = id.to_str().ok().filter(|id| read == 0 && !id.is_empty())?;
    Some(id.to_string())
}

#[cfg(target_os = "macos")]
fn started(pid: i32) -> Option<String> {
    let info = info(pid).ok()?;
    Some(format!(
        "{}.{}",
        info.pbi_start_tvsec, info.pbi_start_tvusec
    ))
}

#[cfg(target_os = "macos")]
fn info(pid: i32) -> std::io::Result<libc::proc_bsdinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is `size` long and outlives the call.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            // A dead one too.
            1,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    match read == size {
        // SAFETY: filled whole; all of it is integers.
        true => Ok(unsafe { info.assume_init() }),
        false => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn boot() -> Option<String> {
    None
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_os = "macos"))
))]
fn started(_: i32) -> Option<String> {
    None
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    #[test]
    fn only_the_same_group_is_ended() {
        let mut child = Command::new("sleep")
            .arg("600")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let group = Group::of(pid).unwrap();
        // Another process had the number before.
        let earlier = Group {
            started: "earlier".into(),
            ..group.clone()
        };
        assert!(earlier.end());
        // Or had it before the computer started again.
        let before = Group {
            boot: "before".into(),
            ..group.clone()
        };
        assert!(before.end());
        assert!(child.try_wait().unwrap().is_none());
        assert!(runs(pid));
        assert!(group.end(), "a dead one nobody reaped is gone");
        child.wait().unwrap();
        assert!(!runs(pid) && Group::of(pid).is_none());
        // Nobody has it now.
        assert!(group.end());
        assert!(!Group { pid: 1, ..group }.end());
    }

    #[test]
    fn what_starts_is_over_in_the_end() {
        let ago = |ms: u64| Starting::at(now_ms() - ms, Duration::from_secs(900));
        let starting = ago(0);
        assert!(!starting.over());
        assert!(!ago(890_000).over() && ago(900_000).over());
        // The clock was set back since.
        let ahead = Starting {
            starting_at_ms: now_ms() + 3_600_000,
            ..ago(0)
        };
        assert!(ahead.over());
        let before = Starting {
            boot: Some("before".into()),
            ..ago(0)
        };
        assert!(before.over());
        // Neither is taken for the other.
        let line = serde_json::to_string(&starting).unwrap();
        assert!(serde_json::from_str::<Group>(&line).is_err());
        assert!(is_known(&line));
        // Nobody can be asked about a group no sign-in has.
        let group = |pid| Group {
            pid,
            boot: "this one".into(),
            started: "4".into(),
        };
        let line = |pid| serde_json::to_string(&group(pid)).unwrap();
        assert!(is_known(&line(4)) && !is_known(&line(1)) && !is_known(&line(-4)));
    }

    #[test]
    fn a_helper_that_outlives_its_leader_is_neither_ended_nor_forgotten() {
        let mut leader = Command::new("sh")
            .args(["-c", "sleep 600 >&- & echo $!; read -r line"])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Nobody waits for it, should this fail.
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let group = Group::of(leader.id() as i32).unwrap();
        let mut helper = String::new();
        let mut said = BufReader::new(leader.stdout.take().unwrap());
        said.read_line(&mut helper).unwrap();
        let helper: i32 = helper.trim().parse().unwrap();
        // The leader leaves by itself.
        drop(leader.stdin.take());
        leader.wait().unwrap();
        assert!(!group.end(), "it is still there");
        assert!(started(helper).is_some(), "and was not ended");
        // SAFETY: no pointer; the helper is ours and runs.
        unsafe { libc::kill(helper, libc::SIGKILL) };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !group.end() {
            assert!(std::time::Instant::now() < until, "it never goes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
