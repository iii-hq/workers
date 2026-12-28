//! Process groups and sessions: what a signal to a group would reach.
//!
//! Everything is read now, for one process or one group. Elsewhere than on
//! Linux and macOS there is no answer.

/// The process group of `pid`.
pub fn process_group(pid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        let pid = libc::pid_t::try_from(pid).ok()?;
        // SAFETY: getpgid only looks the pid up.
        u32::try_from(unsafe { libc::getpgid(pid) }).ok()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        None
    }
}

/// Names group `group` for as long as its first process is there: its number and
/// when that process started. A later group with the number has another key.
/// Two workers that see the same machine get the same one. Only good for
/// comparing. Blocking.
pub fn group_key(group: u32) -> Option<String> {
    crate::start_token(group).map(|start| format!("{group}-{start}"))
}

/// The session of `pid`: the pid of the process that leads it.
pub fn session(pid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        let pid = libc::pid_t::try_from(pid).ok()?;
        // SAFETY: getsid only looks the pid up.
        u32::try_from(unsafe { libc::getsid(pid) }).ok()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        None
    }
}

/// Whether `pid` is what a terminal was opened with: it leads its session, and
/// the session has a terminal. When it ends, the terminal does.
pub fn leads_terminal(pid: u32) -> bool {
    session(pid) == Some(pid) && has_terminal(pid)
}

fn has_terminal(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::linux::has_terminal(pid)
    }
    #[cfg(target_os = "macos")]
    {
        crate::macos::has_terminal(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

/// The running processes of group `group`; one that ended and waits for its
/// parent is not running. Blocking.
pub fn group_members(group: u32) -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        crate::linux::group_members(group)
    }
    #[cfg(target_os = "macos")]
    {
        crate::macos::group_members(group)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = group;
        Vec::new()
    }
}

/// Whether `pid` still runs, also when it's another user's; one that ended and
/// waits for its parent doesn't.
pub fn is_running(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::linux::is_running(pid)
    }
    #[cfg(target_os = "macos")]
    {
        crate::macos::is_running(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    use super::*;

    #[test]
    fn a_group_has_its_running_processes_only() {
        let mut child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        assert_eq!(process_group(pid), Some(pid));
        assert_eq!(session(pid), session(std::process::id()));
        assert!(!leads_terminal(pid), "it leads a group, not a session");
        assert_eq!(group_members(pid), vec![pid]);
        assert!(is_running(pid));
        assert!(is_running(1), "another user's runs too");
        let key = group_key(pid).expect("its first process runs");
        assert_eq!(group_key(pid), Some(key.clone()));
        assert_ne!(group_key(std::process::id()), Some(key));

        child.kill().unwrap();
        // Ended, and not waited for: the system still has it in its group.
        let ended = (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            group_members(pid).is_empty() && !is_running(pid)
        });
        child.wait().unwrap();
        assert!(ended, "an ended process is not a member");
        assert_eq!(process_group(pid), None);
        assert_eq!(group_key(pid), None);
    }
}
