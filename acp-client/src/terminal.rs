//! An agent's sign-in command in a pseudo-terminal of its own (unix only),
//! and the end of what it printed. The sign-in's task owns the terminal: it
//! alone reaps, signals, writes and resizes, so no lock guards a reused pid.

use std::collections::VecDeque;

#[cfg(unix)]
pub use pty::Terminal;

/// How much of what a command printed is kept.
pub const KEPT: usize = 256 * 1024;

/// The last 256 KiB a command printed, and where they start in all of it.
#[derive(Default)]
pub struct Screen {
    bytes: VecDeque<u8>,
    start: u64,
}

impl Screen {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let over = self.bytes.len().saturating_sub(KEPT);
        self.bytes.drain(..over);
        self.start += over as u64;
    }

    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    /// What came after `offset`, with its position; from the start of what is
    /// kept when `offset` is older than that or past the end. `None`: nothing new.
    pub fn since(&self, offset: u64) -> Option<(u64, Vec<u8>)> {
        let from = if (self.start..=self.end()).contains(&offset) {
            offset
        } else {
            self.start
        };
        let skip = (from - self.start) as usize;
        (from < self.end()).then(|| (from, self.bytes.range(skip..).copied().collect()))
    }
}

#[cfg(unix)]
mod pty {
    use std::io::{Error, ErrorKind, Read, Write};
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::time::Duration;

    use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
    use tokio::sync::{OwnedSemaphorePermit, mpsc};

    use crate::process::{SpawnSpec, env_of};

    const REAP_EVERY: Duration = Duration::from_millis(50);
    /// Our own words for any failure: the crate's errors name the whole PATH.
    const DID_NOT_START: &str = "The sign-in command did not start.";

    pub struct Terminal {
        child: Box<dyn Child + Send + Sync>,
        master: Box<dyn MasterPty + Send>,
        /// With the part of the sign-in's budget it holds until it is written.
        input: std::sync::mpsc::Sender<(String, OwnedSemaphorePermit)>,
        /// The command leads a session and a group of its own, under this id.
        pid: libc::pid_t,
        /// Its exit code once it was reaped; `None` inside when a signal ended it.
        exit: Option<Option<u32>>,
    }

    fn size(cols: u16, rows: u16) -> PtySize {
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    impl Terminal {
        /// The receiver ends when no process holds the terminal any more.
        pub fn open(
            spec: &SpawnSpec,
            cols: u16,
            rows: u16,
        ) -> Result<(Terminal, mpsc::Receiver<Vec<u8>>), String> {
            let failed = |_| DID_NOT_START.to_string();
            let pair = native_pty_system()
                .openpty(size(cols, rows))
                .map_err(failed)?;
            let fd = pair.master.as_raw_fd().ok_or(DID_NOT_START)?;
            // SAFETY: the master is open while `pair` lives; ours is a copy of it.
            let mut reader = std::fs::File::from(
                unsafe { BorrowedFd::borrow_raw(fd) }
                    .try_clone_to_owned()
                    .map_err(|_| DID_NOT_START)?,
            );
            let mut writer = pair.master.take_writer().map_err(failed)?;
            let (printed, output) = mpsc::channel(16);
            std::thread::Builder::new()
                .name("acp-sign-in-output".into())
                .spawn(move || {
                    let mut chunk = [0u8; 8192];
                    // A quiet process that left the group may hold the terminal for
                    // long: look at the receiver at least once a second. Not
                    // O_NONBLOCK: the writer shares the flag.
                    while !printed.is_closed() {
                        let mut ready = libc::pollfd {
                            fd: reader.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        // SAFETY: one pollfd, on a descriptor this thread owns.
                        let found = unsafe { libc::poll(&mut ready, 1, 1000) };
                        let woken = || Error::last_os_error().kind() == ErrorKind::Interrupted;
                        // Anything else reads, also where poll takes no terminal:
                        // there the read waits as long as it must.
                        if found == 0 || (found < 0 && woken()) {
                            continue;
                        }
                        match reader.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) if printed.blocking_send(chunk[..n].to_vec()).is_err() => break,
                            Ok(_) => {}
                            Err(e) if e.kind() == ErrorKind::Interrupted => {}
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|_| DID_NOT_START.to_string())?;
            let (input, typed) = std::sync::mpsc::channel::<(String, OwnedSemaphorePermit)>();
            std::thread::Builder::new()
                .name("acp-sign-in-input".into())
                .spawn(move || {
                    // A thread: a write blocks while the program does not read.
                    for (data, _permit) in typed {
                        let wrote = writer.write_all(data.as_bytes());
                        if wrote.and_then(|()| writer.flush()).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|_| DID_NOT_START.to_string())?;
            let mut command = CommandBuilder::new(spec.command);
            command.args(spec.args);
            // `new` copies the worker's whole environment.
            command.env_clear();
            for (key, value) in env_of(spec) {
                command.env(key, value);
            }
            command.cwd(spec.cwd);
            let child = pair.slave.spawn_command(command).map_err(failed)?;
            // Else the output would not end with the command's last process.
            drop(pair.slave);
            let pid = child.process_id().expect("a started process has an id") as libc::pid_t;
            let terminal = Terminal {
                child,
                master: pair.master,
                input,
                pid,
                exit: None,
            };
            Ok((terminal, output))
        }

        pub fn write(&self, data: String, permit: OwnedSemaphorePermit) {
            let _ = self.input.send((data, permit));
        }

        pub fn resize(&self, cols: u16, rows: u16) {
            let _ = self.master.resize(size(cols, rows));
        }

        /// The exit code, `None` when a signal ended it; kills what is left of its group.
        pub async fn wait(&mut self) -> Option<u32> {
            loop {
                if let Some(exit) = self.reap() {
                    return exit;
                }
                tokio::time::sleep(REAP_EVERY).await;
            }
        }

        fn reap(&mut self) -> Option<Option<u32>> {
            if self.exit.is_none() {
                let exit = match self.child.try_wait() {
                    Ok(None) => return None,
                    Ok(Some(status)) => status.signal().is_none().then(|| status.exit_code()),
                    Err(_) => None,
                };
                // SAFETY: the leader is reaped, but the number stays the
                // group's while the group has a member, as for `ChildGuard`.
                unsafe { libc::kill(-self.pid, libc::SIGKILL) };
                self.exit = Some(exit);
            }
            self.exit
        }

        /// SIGTERM to the group, `grace` to exit, then SIGKILL to the group.
        pub async fn stop(mut self, grace: Duration) {
            self.signal(libc::SIGTERM);
            if tokio::time::timeout(grace, self.wait()).await.is_err() {
                self.signal(libc::SIGKILL);
                self.wait().await;
            }
        }

        /// To the whole group: the crate's `kill` is one SIGHUP to one process.
        fn signal(&self, signal: libc::c_int) {
            if self.exit.is_none() {
                // SAFETY: the group the command leads; its leader is not reaped,
                // so the number is not another process's.
                unsafe { libc::kill(-self.pid, signal) };
            }
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            self.signal(libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_gives_what_is_new_and_where_it_starts() {
        let mut screen = Screen::default();
        screen.push(b"abc");
        screen.push(b"def");
        assert_eq!(screen.since(0), Some((0, b"abcdef".to_vec())));
        assert_eq!(screen.since(4), Some((4, b"ef".to_vec())));
        assert_eq!(screen.since(6), None);
        assert_eq!(screen.since(99), Some((0, b"abcdef".to_vec())));
        screen.push(&vec![b'x'; KEPT + 10]);
        let (start, bytes) = screen.since(0).unwrap();
        assert_eq!((start, bytes.len()), (16, KEPT));
        assert_eq!(screen.end(), 16 + KEPT as u64);
    }

    /// The only test in this binary that opens a terminal: it counts threads by name.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_output_thread_ends_when_nobody_listens() {
        let dir = tempfile::tempdir().unwrap();
        let away = dir.path().join("away");
        // A quiet process of its own session keeps the terminal; it writes its pid when it has one.
        let script = r#"setsid sh -c 'echo $$ > "$1.new"; mv "$1.new" "$1"; exec sleep 10' sh "$0" &
            while [ ! -e "$0" ]; do sleep 0.01; done"#;
        let args = ["-c".to_string(), script.into(), away.display().to_string()];
        let spec = crate::process::SpawnSpec {
            command: "/bin/sh",
            args: &args,
            env: &Default::default(),
            engine_url: None,
            iii_env: &[],
            session: None,
            path: Some("/usr/bin:/bin"),
            cwd: dir.path(),
            also: &[],
        };
        let (mut terminal, output) = Terminal::open(&spec, 80, 24).unwrap();
        terminal.wait().await;
        let pid: libc::pid_t = std::fs::read_to_string(&away)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The kernel keeps 15 bytes of a thread's name.
        let reading = || {
            std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
                .any(|name| name.trim() == "acp-sign-in-out")
        };
        assert!(reading());
        drop(output);
        let at = std::time::Instant::now();
        while reading() && at.elapsed() < std::time::Duration::from_millis(2500) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let gone = !reading();
        // SAFETY: the quiet process outlives the test's few seconds, so the number is still its own.
        let still = unsafe { libc::kill(pid, 0) } == 0;
        unsafe { libc::kill(pid, libc::SIGKILL) };
        assert!(gone, "the thread still reads after {:?}", at.elapsed());
        assert!(still, "the process that holds the terminal ended first");
    }
}
