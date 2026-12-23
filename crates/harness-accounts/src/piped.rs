//! A CLI spoken to in lines, without a terminal: one that has a protocol for
//! programs (`codex app-server`). It sees no more of the worker than a
//! sign-in's CLI does ([`Command`]).

use std::time::Duration;

use crate::terminal::Command;
use crate::wire::Refusal;

/// A CLI that runs, started by [`Command::pipe`]. It leads a process group of
/// its own, which goes with this, unless it was told to go ([`Self::stop`]):
/// then it is left to. What it writes to its error output goes nowhere, as
/// nobody can say what is in it.
pub struct Piped(imp::Running);

impl Command {
    /// Start it without a terminal. `None` when it doesn't start, and where
    /// its processes couldn't be ended ([`SUPPORTED`](crate::SUPPORTED)).
    pub fn pipe(self) -> Option<Piped> {
        imp::Running::start(self).map(Piped)
    }
}

impl Piped {
    /// Give it a line. `failed` for several, for a CLI that takes no more, and
    /// for one that doesn't take it within 10 s. Only the last is ended, as it
    /// may have got half of it.
    pub async fn say(&mut self, line: &str) -> Result<(), Refusal> {
        if line.contains(['\n', '\r']) {
            return Err(failed("What it is told must be one line."));
        }
        self.0.say(line).await
    }

    /// Its next line; `None` once it says no more. What waits for one may
    /// stop waiting: no line is lost. `failed` for one of more than
    /// 4 MB, and the CLI is ended.
    pub async fn hear(&mut self) -> Result<Option<String>, Refusal> {
        self.0.hear().await
    }

    /// End its input, which tells it to go, and end it after `grace`. Dropped
    /// before that, it is left to go by itself: killed, it may lose what it
    /// still writes.
    pub async fn stop(self, grace: Duration) {
        self.0.stop(grace).await;
    }
}

/// How long a CLI has to take a line: one that reads takes it at once.
#[cfg(unix)]
const TAKES: Duration = Duration::from_secs(10);
/// The longest line a CLI may say, in bytes. It is kept until its end comes.
#[cfg(unix)]
const LINE_MAX: usize = 4 * 1024 * 1024;

fn failed(why: &str) -> Refusal {
    Refusal::new("failed", why)
}

#[cfg(unix)]
mod imp {
    use std::process::Stdio;
    use std::time::Duration;

    use tempfile::TempDir;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::{Child, ChildStdin, ChildStdout};
    use tokio::time::timeout;

    use super::{Command, LINE_MAX, Refusal, TAKES, failed};
    use crate::group::{GONE, ended, signal};
    use crate::terminal::pty::{REAP_EVERY, environment, home, openers};

    pub struct Running {
        child: Child,
        pid: libc::pid_t,
        input: Option<ChildStdin>,
        /// `None` once it is ended: what it said by then is no answer.
        output: Option<BufReader<ChildStdout>>,
        /// The line it is saying, as far as it came.
        said: Vec<u8>,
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
                output: Some(BufReader::new(child.stdout.take()?)),
                said: Vec::new(),
                child,
                _openers: openers,
            })
        }

        pub async fn say(&mut self, line: &str) -> Result<(), Refusal> {
            let gone = || failed("It takes no more.");
            let input = self.input.as_mut().ok_or_else(gone)?;
            let line = format!("{line}\n");
            match timeout(TAKES, input.write_all(line.as_bytes())).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(_)) => Err(gone()),
                Err(_) => {
                    self.end();
                    Err(failed("It did not take what it was told."))
                }
            }
        }

        pub async fn hear(&mut self) -> Result<Option<String>, Refusal> {
            loop {
                let Some(output) = &mut self.output else {
                    return Ok(None);
                };
                let Ok(some) = output.fill_buf().await else {
                    return Ok(None);
                };
                let end = some.iter().position(|byte| *byte == b'\n');
                let ended = some.is_empty() || end.is_some();
                self.said
                    .extend_from_slice(&some[..end.unwrap_or(some.len())]);
                let read = end.map_or(some.len(), |end| end + 1);
                output.consume(read);
                if self.said.len() > LINE_MAX {
                    self.end();
                    return Err(failed("It said a line without an end."));
                }
                // Its last one may have no end.
                if ended {
                    let said = std::mem::take(&mut self.said);
                    let line = String::from_utf8_lossy(&said);
                    let line = line.strip_suffix('\r').unwrap_or(&line).to_string();
                    return Ok((read > 0 || !said.is_empty()).then_some(line));
                }
            }
        }

        /// All of it, at once. Not reaped yet, so its number is still its own.
        fn end(&mut self) {
            (self.input, self.output) = (None, None);
            if self.child.id().is_some() {
                signal(self.pid, libc::SIGKILL);
            }
        }

        pub async fn stop(mut self, grace: Duration) {
            drop(self.input.take());
            let goes = async {
                // It may still have something to say before it can go, which
                // nobody reads any more, however long.
                if let Some(output) = &mut self.output {
                    let _ = tokio::io::copy_buf(output, &mut tokio::io::sink()).await;
                }
                while !ended(self.pid) {
                    tokio::time::sleep(REAP_EVERY).await;
                }
            };
            let _ = timeout(grace, goes).await;
            self.end();
            let _ = timeout(GONE, self.child.wait()).await;
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            // Not one that was told to go, and nor one ended already.
            if self.input.is_some() {
                self.end();
            }
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::time::Duration;

    use super::{Command, Refusal};

    /// Never started.
    pub enum Running {}

    impl Running {
        pub fn start(_: Command) -> Option<Self> {
            None
        }

        pub async fn say(&mut self, _: &str) -> Result<(), Refusal> {
            match *self {}
        }

        pub async fn hear(&mut self) -> Result<Option<String>, Refusal> {
            match *self {}
        }

        pub async fn stop(self, _: Duration) {
            match self {}
        }
    }
}
