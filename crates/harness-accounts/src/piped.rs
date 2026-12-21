//! A CLI spoken to in lines, without a terminal: one that has a protocol for
//! programs (`codex app-server`). It sees no more of the worker than a
//! sign-in's CLI does ([`Command`]).

use std::time::Duration;

use crate::terminal::Command;

/// A CLI that runs, started by [`Command::pipe`]. It leads a process group of
/// its own, which goes with this. What it writes to its error output goes
/// nowhere, as nobody can say what is in it.
pub struct Piped(imp::Running);

impl Command {
    /// Start it without a terminal. `None` when it doesn't start, and where
    /// its processes couldn't be ended ([`SUPPORTED`](crate::SUPPORTED)).
    pub fn pipe(self) -> Option<Piped> {
        imp::Running::start(self).map(Piped)
    }
}

impl Piped {
    /// Give it a line; whether it took it.
    pub async fn say(&mut self, line: &str) -> bool {
        self.0.say(line).await
    }

    /// Its next line; `None` once it says no more. What waits for one may
    /// stop waiting: no line is lost.
    pub async fn hear(&mut self) -> Option<String> {
        self.0.hear().await
    }

    /// End its input, which tells it to go, and end it after `grace`.
    pub async fn stop(self, grace: Duration) {
        self.0.stop(grace).await;
    }
}

#[cfg(unix)]
mod imp {
    use std::process::Stdio;
    use std::time::Duration;

    use tempfile::TempDir;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
    use tokio::process::{Child, ChildStdin, ChildStdout};
    use tokio::time::timeout;

    use super::Command;
    use crate::group::{GONE, signal};
    use crate::terminal::pty::{environment, home, openers};

    pub struct Running {
        child: Child,
        pid: libc::pid_t,
        input: Option<ChildStdin>,
        output: Lines<BufReader<ChildStdout>>,
        _openers: TempDir,
    }

    impl Running {
        pub fn start(command: Command) -> Option<Self> {
            let openers = openers().ok()?;
            let mut child = tokio::process::Command::new(&command.program)
                .args(&command.args)
                .env_clear()
                .envs(environment(&command, openers.path())?)
                .current_dir(home())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
                .ok()?;
            Some(Self {
                pid: child.id()? as libc::pid_t,
                input: child.stdin.take(),
                output: BufReader::new(child.stdout.take()?).lines(),
                child,
                _openers: openers,
            })
        }

        pub async fn say(&mut self, line: &str) -> bool {
            let Some(input) = &mut self.input else {
                return false;
            };
            input
                .write_all(format!("{line}\n").as_bytes())
                .await
                .is_ok()
        }

        pub async fn hear(&mut self) -> Option<String> {
            self.output.next_line().await.ok().flatten()
        }

        pub async fn stop(mut self, grace: Duration) {
            drop(self.input.take());
            let goes = async {
                // It may still have something to say before it can go.
                while self.hear().await.is_some() {}
                let _ = self.child.wait().await;
            };
            let _ = timeout(grace, goes).await;
            signal(self.pid, libc::SIGKILL);
            let _ = timeout(GONE, self.child.wait()).await;
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            // Not reaped yet, so its number is still its own.
            if self.child.id().is_some() {
                signal(self.pid, libc::SIGKILL);
            }
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::time::Duration;

    use super::Command;

    /// Never started.
    pub enum Running {}

    impl Running {
        pub fn start(_: Command) -> Option<Self> {
            None
        }

        pub async fn say(&mut self, _: &str) -> bool {
            match *self {}
        }

        pub async fn hear(&mut self) -> Option<String> {
            match *self {}
        }

        pub async fn stop(self, _: Duration) {
            match self {}
        }
    }
}
