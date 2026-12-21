//! A CLI's process group as it is written down beside its account
//! (`<id>.signing-in`). A worker that is killed can't end its CLI: whoever
//! holds the account next does, before anything else happens to the folder.

use serde::{Deserialize, Serialize};

/// The group a sign-in's CLI leads, told from a later one with its number by
/// when the leader started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Group {
    pid: i32,
    started: String,
}

#[cfg(unix)]
impl Group {
    /// `None` when this computer doesn't tell when a process started: then
    /// nothing is written down, and nothing is ended later.
    pub fn of(pid: i32) -> Option<Self> {
        let started = started(pid)?;
        Some(Self { pid, started })
    }

    /// End it if it still runs. Blocking, at most [`GONE`].
    pub fn end(&self) {
        if self.pid <= 1 || started(self.pid).as_deref() != Some(self.started.as_str()) {
            return;
        }
        tracing::warn!(
            pid = self.pid,
            "a sign-in outlived its worker: ending its CLI"
        );
        signal(self.pid, libc::SIGKILL);
        let until = std::time::Instant::now() + GONE;
        while runs(self.pid) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(not(unix))]
impl Group {
    pub fn end(&self) {}
}

/// How long a killed group may take to go. A process that got SIGKILL runs
/// no more of its own code, so waiting longer changes nothing.
#[cfg(unix)]
pub(crate) const GONE: std::time::Duration = std::time::Duration::from_secs(2);

/// To every process of the group.
#[cfg(unix)]
pub(crate) fn signal(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: no pointer. `group` is a session leader's we started, above 1.
    unsafe { libc::kill(-group, signal) };
}

/// Whether the group has a process left that we could still end. A dead one
/// nobody reaped is none: in a container without an init they stay.
#[cfg(unix)]
pub(crate) fn runs(group: libc::pid_t) -> bool {
    // SAFETY: as above; signal 0 sends nothing.
    let sent = unsafe { libc::kill(-group, 0) };
    sent == 0 && has_one_alive(group)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn has_one_alive(group: libc::pid_t) -> bool {
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return true;
    };
    processes.flatten().any(|process| {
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
    })
}

/// Elsewhere signal 0 doesn't reach a dead one.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn has_one_alive(_: libc::pid_t) -> bool {
    true
}

/// When `pid` started, in this boot.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn started(pid: i32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, in parentheses, may hold anything; then the fields from the
    // third on, of which the start is the 22nd.
    let ticks = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(format!("{}:{ticks}", boot.trim()))
}

#[cfg(target_os = "macos")]
fn started(pid: i32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is `size` long and outlives the call.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    // SAFETY: filled whole, as `read` says; all of it is integers.
    let info = unsafe { info.assume_init() };
    Some(format!(
        "{}.{}",
        info.pbi_start_tvsec, info.pbi_start_tvusec
    ))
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
    use std::os::unix::process::CommandExt;

    #[test]
    fn only_the_same_group_is_ended() {
        let mut child = std::process::Command::new("sleep")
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
        earlier.end();
        assert!(child.try_wait().unwrap().is_none());
        std::thread::scope(|scope| {
            scope.spawn(|| child.wait().unwrap());
            group.end();
        });
        assert!(!runs(pid));
        // Nobody has it now.
        group.end();
        assert!(Group::of(pid).is_none());
    }
}
