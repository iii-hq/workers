//! The signals that stop the worker: SIGTERM, SIGINT, and SIGHUP unless the worker was started
//! with SIGHUP ignored (as `nohup` starts it), each of which stops it in order; and a second
//! SIGTERM or SIGINT during that stop, which kills every route daemon and ends it at once.
//! Ctrl-C elsewhere.

use anyhow::Result;

#[cfg(unix)]
use tokio::signal::unix::{Signal, SignalKind, signal};

/// The worker's stop signals, listened for from [`Signals::install`] on.
pub struct Signals {
    #[cfg(unix)]
    term: Signal,
    #[cfg(unix)]
    int: Signal,
    /// `None` when the worker was started with SIGHUP ignored: it stays ignored.
    #[cfg(unix)]
    hup: Option<Signal>,
}

impl Signals {
    /// Starts listening. Until then each of them stops the worker the system's way.
    pub fn install() -> Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                term: signal(SignalKind::terminate())?,
                int: signal(SignalKind::interrupt())?,
                hup: if hangup_ignored() {
                    None
                } else {
                    Some(signal(SignalKind::hangup())?)
                },
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    /// Waits for the first stop signal and names it.
    pub async fn first(&mut self) -> &'static str {
        #[cfg(unix)]
        {
            let Self { term, int, hup } = self;
            let hup = async {
                match hup.as_mut() {
                    Some(hup) => hup.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = term.recv() => "SIGTERM",
                _ = int.recv() => "SIGINT",
                _ = hup => "SIGHUP",
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            "Ctrl-C"
        }
    }

    /// From now on a second SIGTERM or SIGINT ends the worker at once, with the shell's code for
    /// it (143 or 130), without waiting for the orderly stop under way. Every route daemon still
    /// running is SIGKILLed first: on Linux they would die with the worker anyway, elsewhere
    /// they would be left running.
    pub fn exit_on_second(self) {
        #[cfg(unix)]
        {
            let Self {
                mut term, mut int, ..
            } = self;
            tokio::spawn(async move {
                let (signal, code) = tokio::select! {
                    _ = term.recv() => ("SIGTERM", 143),
                    _ = int.recv() => ("SIGINT", 130),
                };
                tracing::warn!(
                    signal,
                    "a second stop signal: killing the route daemons and exiting now"
                );
                tailscale::egress::kill_daemons_and_exit(code);
            });
        }
        #[cfg(not(unix))]
        {
            tokio::spawn(async {
                let _ = tokio::signal::ctrl_c().await;
                tracing::warn!("a second Ctrl-C: killing the route daemons and exiting now");
                tailscale::egress::kill_daemons_and_exit(130);
            });
        }
    }
}

/// Sets SIGCHLD to its default, without `SA_NOCLDWAIT`, whatever the worker's parent left: with
/// SIGCHLD ignored or `SA_NOCLDWAIT` set, the kernel reaps exited children itself, so a route
/// daemon's pid could be reused while the worker still keeps it. Only while this is the only
/// thread.
pub fn reap_own_children() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        // SAFETY: sigaction(2) with a zeroed action (no flags, nothing masked) set to SIG_DFL;
        // `action` is plain data of the right type, and the old one is not wanted.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
        };
        if set != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Whether SIGHUP is ignored now, as the worker's parent left it.
#[cfg(unix)]
fn hangup_ignored() -> bool {
    // SAFETY: sigaction(2) with no new action only reads the current one into `old`, which is
    // zeroed plain data of the right type.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut old) == 0
            && old.sa_sigaction == libc::SIG_IGN
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn sigchld_is_taken_back_from_ignored_and_from_no_wait() {
        // Only this test touches SIGCHLD in this process, and it puts it back.
        // SAFETY: sigaction(2) reading and setting SIGCHLD with zeroed plain-data actions.
        unsafe {
            let mut before: libc::sigaction = std::mem::zeroed();
            assert_eq!(
                libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut before),
                0
            );
            let read = || {
                let mut now: libc::sigaction = std::mem::zeroed();
                assert_eq!(
                    libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut now),
                    0
                );
                now
            };
            for (handler, flags) in [(libc::SIG_IGN, 0), (libc::SIG_DFL, libc::SA_NOCLDWAIT)] {
                let mut left: libc::sigaction = std::mem::zeroed();
                left.sa_sigaction = handler;
                left.sa_flags = flags;
                assert_eq!(
                    libc::sigaction(libc::SIGCHLD, &left, std::ptr::null_mut()),
                    0
                );
                super::reap_own_children().unwrap();
                let now = read();
                assert_eq!(now.sa_sigaction, libc::SIG_DFL);
                assert_eq!(now.sa_flags & libc::SA_NOCLDWAIT, 0);
            }
            libc::sigaction(libc::SIGCHLD, &before, std::ptr::null_mut());
        }
    }

    #[test]
    fn an_ignored_hangup_is_seen_as_ignored() {
        // Only this test touches SIGHUP in this process.
        // SAFETY: signal(2) with SIG_IGN and then the previous disposition back.
        unsafe {
            let before = libc::signal(libc::SIGHUP, libc::SIG_IGN);
            assert!(super::hangup_ignored());
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            assert!(!super::hangup_ignored());
            libc::signal(libc::SIGHUP, before);
        }
    }
}
