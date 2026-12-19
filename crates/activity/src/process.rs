//! Process identity: `(pid, start_time)`, never the PID alone (§1.1.2).

use crate::types::ProcessIdentity;
use sysinfo::{Pid, ProcessesToUpdate, System};

impl ProcessIdentity {
    /// The identity of the live process `pid`, read now. `None` when no such
    /// process exists. Call it right after the spawn: `start_time` (seconds
    /// since the epoch) is what tells a later process with a reused PID apart.
    /// `pgid` is not read (it is not portable); set it with [`Self::with_pgid`].
    pub fn of(pid: u32) -> Option<Self> {
        let mut system = System::new();
        let pid_value = Pid::from_u32(pid);
        system.refresh_processes(ProcessesToUpdate::Some(&[pid_value]), true);
        let process = system.process(pid_value)?;
        Some(Self {
            pid,
            start_time: process.start_time(),
            pgid: None,
        })
    }

    pub fn with_pgid(mut self, pgid: u32) -> Self {
        self.pgid = Some(pgid);
        self
    }
}

/// Whether the process now running as `identity.pid` is the one `identity`
/// was read from. False when it is gone or the PID was reused.
pub fn same_process(identity: &ProcessIdentity) -> bool {
    ProcessIdentity::of(identity.pid).is_some_and(|now| now.start_time == identity.start_time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_identity_of_this_process_and_recognises_it() {
        let me = ProcessIdentity::of(std::process::id()).expect("own process");
        assert!(me.start_time > 1_600_000_000);
        assert!(same_process(&me));
    }

    #[test]
    fn a_different_start_time_is_a_different_process() {
        let mut me = ProcessIdentity::of(std::process::id()).unwrap();
        me.start_time += 5;
        assert!(!same_process(&me));
    }

    #[test]
    fn a_missing_process_has_no_identity() {
        assert!(ProcessIdentity::of(u32::MAX - 1).is_none());
        assert!(!same_process(&ProcessIdentity {
            pid: u32::MAX - 1,
            start_time: 1,
            pgid: None
        }));
    }

    #[test]
    fn pgid_is_optional_in_json() {
        let id = ProcessIdentity::of(std::process::id()).unwrap();
        assert!(serde_json::to_value(&id).unwrap().get("pgid").is_none());
        let id = id.with_pgid(7);
        assert_eq!(serde_json::to_value(&id).unwrap()["pgid"], 7);
    }
}
