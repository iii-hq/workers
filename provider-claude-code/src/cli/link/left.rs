//! A Claude Code that outlived its worker. One that is killed takes nothing
//! along: its Claude Code goes on with the turn, with nobody to hear it, and
//! would write into the session the next one opens.

use crate::cli::worker::Worker;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(50);

/// A process, and no later one with the same number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub pid: u32,
    /// When it started, as this system says it.
    pub at: String,
}

impl Mark {
    /// The process that has the number `pid` now.
    pub fn now(pid: u32) -> Option<Self> {
        let at = crate::cli::peer::started(pid).or_else(|| said_by_ps(pid))?;
        Some(Self { pid, at })
    }

    fn runs(&self) -> bool {
        Self::now(self.pid).as_ref() == Some(self)
    }

    fn leader_gone(&self) -> bool {
        let Ok(pid) = i32::try_from(self.pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks existence. No permission is not gone.
        let result = unsafe { libc::kill(pid, 0) };
        result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    /// Signals the group it leads.
    fn signal(&self, signal: i32) {
        // 0 would be this worker's own group, 1 everybody's.
        if let Some(leader) = i32::try_from(self.pid).ok().filter(|leader| *leader > 1) {
            // SAFETY: sends a signal, touches no memory.
            unsafe { libc::killpg(leader, signal) };
        }
    }

    /// Ends it, and waits until it is gone. Asked, it ends its commands too.
    async fn end(&self) {
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            let until = std::time::Instant::now() + PATIENCE;
            if !self.runs() {
                // Only after our TERM. A surviving group still owns its number.
                if signal == libc::SIGKILL && self.leader_gone() {
                    self.signal(signal);
                }
                return;
            }
            self.signal(signal);
            while self.runs() && std::time::Instant::now() < until {
                tokio::time::sleep(PAUSE).await;
            }
        }
    }
}

/// Where there is no `/proc`.
fn said_by_ps(pid: u32) -> Option<String> {
    if cfg!(target_os = "linux") {
        return None;
    }
    let said = std::process::Command::new("/bin/ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    let said = String::from_utf8_lossy(&said.stdout).trim().to_string();
    (!said.is_empty()).then_some(said)
}

impl Worker {
    /// Ends each Claude Code over the stream that the worker before this one
    /// left running.
    pub(crate) async fn end_left_over(&self) {
        let left: Vec<(String, Mark)> = {
            let w = self.world();
            let left = w.sessions.values().filter_map(|s| {
                let mark = s.process.clone()?;
                Some((s.session_id.clone(), mark))
            });
            left.collect()
        };
        let ends = left.into_iter().map(|(id, mark)| async move {
            if mark.runs() {
                tracing::warn!(session = %id, pid = mark.pid, "a Claude Code outlived the worker: it ends");
                mark.end().await;
            }
            self.with(&id, |s| s.process = None);
        });
        futures::future::join_all(ends).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[tokio::test]
    async fn the_group_ends_even_when_its_leader_exits_first() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let mut leader = Command::new("/bin/sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let mark = Mark::now(leader.id()).unwrap();
        let mut other = Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; printf x; exec sleep 30"])
            .process_group(leader.id() as i32)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        other.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
        let waits = tokio::task::spawn_blocking(move || leader.wait().unwrap());
        mark.end().await;
        assert!(!waits.await.unwrap().success());
        for _ in 0..100 {
            if let Some(status) = other.try_wait().unwrap() {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(status.signal(), Some(libc::SIGKILL));
                return;
            }
            tokio::time::sleep(PAUSE).await;
        }
        other.kill().unwrap();
        other.wait().unwrap();
        panic!("a group member survived");
    }

    // Prevents: another program ended for having the number a Claude Code had.
    #[tokio::test]
    async fn only_the_process_that_was_meant_ends() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let mark = Mark::now(child.id()).unwrap();
        let later = Mark {
            at: "1".into(),
            ..mark.clone()
        };
        later.end().await;
        assert!(child.try_wait().unwrap().is_none());
        // Somebody has to take its end in, or it stays in the list.
        let waits = tokio::task::spawn_blocking(move || child.wait().unwrap());
        mark.end().await;
        assert!(!waits.await.unwrap().success());
        assert!(!mark.runs());
    }
}
