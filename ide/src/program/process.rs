//! The process side of a program: how it ended, and ending it with all that
//! it started.

use std::process::ExitStatus;
use std::time::Duration;

use serde::Serialize;
use tokio::process::Child;
use tokio::sync::watch;
use tokio::time::Instant;

/// How often a process group is looked at while it is being ended.
const POLL: Duration = Duration::from_millis(10);
/// How often the group of a program that ended by itself is looked at, so
/// that a later stop signals it only while it is known to be the same group.
const LEFTOVER_POLL: Duration = Duration::from_secs(1);
/// How long a group gets to vanish after KILL.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// How a program ended. Both are null when the system did not say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Exit {
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
}

impl From<ExitStatus> for Exit {
    fn from(status: ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status).map(signal_name);
        #[cfg(not(unix))]
        let signal = None;
        Self {
            exit_code: status.code(),
            signal,
        }
    }
}

#[cfg(unix)]
fn signal_name(signal: i32) -> String {
    let name = match signal {
        libc::SIGHUP => "SIGHUP",
        libc::SIGINT => "SIGINT",
        libc::SIGQUIT => "SIGQUIT",
        libc::SIGILL => "SIGILL",
        libc::SIGTRAP => "SIGTRAP",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGUSR1 => "SIGUSR1",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGUSR2 => "SIGUSR2",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGALRM => "SIGALRM",
        libc::SIGTERM => "SIGTERM",
        libc::SIGXCPU => "SIGXCPU",
        libc::SIGXFSZ => "SIGXFSZ",
        libc::SIGSYS => "SIGSYS",
        other => return format!("SIG{other}"),
    };
    name.to_string()
}

/// The process group a program leads (`build_command` gives each its own
/// session, so the group's id is the program's pid).
#[derive(Clone, Copy)]
pub(super) struct Group(#[cfg_attr(not(unix), allow(dead_code))] Option<u32>);

impl Group {
    pub(super) fn of(child: &Child) -> Self {
        Self(child.id())
    }

    #[cfg(unix)]
    fn signal(self, signal: i32) -> bool {
        // SAFETY: kill only sends a signal. The id is the group's as long as
        // the leader is not reaped or a member is left, which is when the
        // callers here signal it.
        self.0
            .is_some_and(|pid| unsafe { libc::kill(-(pid as libc::pid_t), signal) } == 0)
    }

    #[cfg(unix)]
    fn exists(self) -> bool {
        // EPERM: it is there, and runs as somebody else.
        self.signal(0) || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    #[cfg(not(unix))]
    fn exists(self) -> bool {
        false
    }

    fn terminate(self) {
        #[cfg(unix)]
        self.signal(libc::SIGTERM);
    }

    /// False when it has members and none may be signalled from here.
    fn kill(self) -> bool {
        #[cfg(unix)]
        return self.signal(libc::SIGKILL) || !self.exists();
        #[cfg(not(unix))]
        true
    }

    async fn gone_by(self, deadline: Instant) -> bool {
        while self.exists() {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
        true
    }

    /// TERM was sent and the leader is over: what is left of the group has
    /// until `deadline`, then KILL.
    async fn finish(self, deadline: Instant) -> bool {
        if self.gone_by(deadline).await {
            return true;
        }
        // What got KILL is over, even if it stays as a zombie because nobody
        // reaps orphans here (a container without an init).
        self.kill() && {
            self.gone_by(Instant::now() + KILL_WAIT).await;
            true
        }
    }
}

/// Waits for the order to stop; false when nobody is left to give it.
async fn asked(stop: &mut watch::Receiver<bool>) -> bool {
    stop.wait_for(|stop| *stop).await.is_ok()
}

/// Waits for the program, or ends it as soon as `stop` says so: TERM to its
/// group, and KILL to what is left after `grace`. `exited` is called once,
/// when the program itself is over. Returns whether its whole group is gone;
/// a program that ended by itself keeps what it left running, until `stop` or
/// until nobody can ask for it any more.
pub(super) async fn supervise(
    mut child: Child,
    mut stop: watch::Receiver<bool>,
    grace: Duration,
    exited: impl AsyncFnOnce(Exit),
) -> bool {
    let group = Group::of(&child);
    let mut deadline = None;
    let status = tokio::select! {
        status = child.wait() => status,
        _ = asked(&mut stop) => {
            let until = Instant::now() + grace;
            deadline = Some(until);
            group.terminate();
            // Without signals, KILL is all there is.
            #[cfg(not(unix))]
            let _ = child.start_kill();
            match tokio::time::timeout_at(until, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    group.kill();
                    let _ = child.start_kill();
                    child.wait().await
                }
            }
        }
    };
    if let Err(error) = &status {
        tracing::warn!(%error, "could not learn how a program ended");
    }
    exited(status.map(Exit::from).unwrap_or_default()).await;
    if let Some(deadline) = deadline {
        return group.finish(deadline).await;
    }
    while group.exists() {
        match tokio::time::timeout(LEFTOVER_POLL, asked(&mut stop)).await {
            Err(_) => {}
            Ok(false) => return false,
            Ok(true) => {
                // Only while it is still there: see `Group::signal`.
                if group.exists() {
                    group.terminate();
                }
                return group.finish(Instant::now() + grace).await;
            }
        }
    }
    true
}
