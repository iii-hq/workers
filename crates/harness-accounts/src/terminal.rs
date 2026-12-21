//! A CLI's sign-in command in a pseudo-terminal of its own. The sign-in's
//! task owns the terminal: it alone reaps, signals and writes, so no lock
//! guards a reused pid (acp-client's `terminal.rs` works the same way).
//!
//! Unix only. On Windows [`SUPPORTED`] is `false` and an owner offers no
//! sign-in: ending every process a CLI started needs a job object, which
//! nothing here has tried on a Windows machine.

use std::ffi::OsString;
use std::path::PathBuf;

/// Whether a sign-in can run in a hidden terminal here.
pub const SUPPORTED: bool = cfg!(unix);

/// The names a CLI inherits from the worker's environment (acp-client's
/// list, and what reaches a provider from behind a proxy). Everything else
/// stays out: `III_*`, other CLIs' settings and keys, tmux, the display.
/// What a CLI needs beyond this goes in [`Command::env`].
#[cfg(unix)]
const INHERITED: [&str; 25] = [
    "HOME",
    "LOGNAME",
    "SHELL",
    "USER",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "CURL_CA_BUNDLE",
    "REQUESTS_CA_BUNDLE",
];

/// How a CLI reaches the session's bus, where the keyring lives, and also
/// what opens a browser: only for a CLI that needs it ([`Command::keyring`]).
#[cfg(unix)]
const SESSION_BUS: [&str; 2] = ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"];

/// The command that signs an account in. It runs in the home folder, with
/// `PATH`, the locale, the home and XDG folders and the proxy settings of the
/// worker, and nothing else but what is set here. `open`, `xdg-open` and
/// `$BROWSER` are stand-ins that open nothing on this computer.
#[derive(Clone, Default)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Set over what it inherits, `None` for not at all: the account's
    /// folder (`CODEX_HOME`). `BROWSER` is never the adapter's, and a `PATH`
    /// comes after the stand-ins.
    pub env: Vec<(String, Option<OsString>)>,
    /// Whether it may reach this session's keyring.
    pub keyring: bool,
}

impl Command {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    pub fn args<S: Into<String>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, name: impl Into<String>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), Some(value.into())));
        self
    }

    /// Leave out a variable it would inherit.
    pub fn unset(mut self, name: impl Into<String>) -> Self {
        self.env.push((name.into(), None));
        self
    }

    /// Let it reach the keyring of this user's session (Linux; macOS needs
    /// nothing). Through the same bus it could have a browser opened.
    pub fn keyring(mut self) -> Self {
        self.keyring = true;
        self
    }
}

#[cfg(unix)]
pub(crate) use pty::Terminal;
#[cfg(not(unix))]
pub(crate) use unsupported::Terminal;

/// Our own words for any failure to start: the crate's name the whole PATH.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DidNotStart;

#[cfg(unix)]
pub(crate) mod pty {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};
    use tempfile::TempDir;
    use tokio::sync::mpsc;

    use super::{Command, DidNotStart, INHERITED, SESSION_BUS};
    use crate::group::{GONE, Group, runs, signal};
    use crate::printed::Exit;

    /// Wide enough for any link on one line, so nothing is wrapped for us.
    const SIZE: PtySize = PtySize {
        rows: 50,
        cols: 2000,
        pixel_width: 0,
        pixel_height: 0,
    };
    const REAP_EVERY: Duration = Duration::from_millis(50);
    /// What CLIs open a page with, on Linux and macOS.
    const OPENERS: [&str; 4] = ["open", "xdg-open", "sensible-browser", "x-www-browser"];

    pub struct Terminal {
        child: Box<dyn Child + Send + Sync>,
        input: std::sync::mpsc::Sender<Vec<u8>>,
        /// Tells the thread that writes to leave what the CLI did not read.
        gone: Arc<AtomicBool>,
        /// The CLI leads a session and a group of its own, under this id.
        pid: libc::pid_t,
        exit: Option<Exit>,
        _openers: TempDir,
    }

    /// Waits until `fd` can be read or written, at most about a second.
    /// Where poll takes no terminal (macOS), a short sleep stands in for it.
    fn until_ready(fd: &impl AsRawFd, events: libc::c_short) {
        let mut ready = libc::pollfd {
            fd: fd.as_raw_fd(),
            events,
            revents: 0,
        };
        // SAFETY: one pollfd, on a descriptor the caller holds.
        unsafe { libc::poll(&mut ready, 1, 1000) };
        if ready.revents & events == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A folder with stand-ins for what opens a browser: they open nothing.
    pub fn openers() -> std::io::Result<TempDir> {
        let folder = tempfile::Builder::new().prefix("iii-sign-in-").tempdir()?;
        for name in OPENERS {
            let path = folder.path().join(name);
            std::fs::write(&path, "#!/bin/sh\nexit 0\n")?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(folder)
    }

    /// The stand-ins first, then `path`, then the program's own folder: a
    /// script installed by npm finds its `node` beside it.
    fn path(first: &Path, path: &OsStr, program: &Path) -> Option<OsString> {
        let beside = program.parent().filter(|_| program.is_absolute());
        let folders = std::iter::once(first.to_path_buf())
            .chain(std::env::split_paths(path))
            .chain(beside.map(Path::to_path_buf));
        std::env::join_paths(folders).ok()
    }

    /// All that `command` sees of this worker's environment, and what it sets.
    pub fn environment(command: &Command, openers: &Path) -> Option<BTreeMap<OsString, OsString>> {
        let bus = SESSION_BUS.iter().filter(|_| command.keyring);
        let mut all: BTreeMap<OsString, OsString> = INHERITED
            .iter()
            .chain(bus)
            .filter_map(|name| Some((name.into(), std::env::var_os(name)?)))
            .collect();
        all.insert("TERM".into(), "xterm-256color".into());
        all.extend(std::env::var_os("PATH").map(|path| ("PATH".into(), path)));
        for (name, value) in &command.env {
            match value {
                Some(value) => all.insert(name.into(), value.clone()),
                None => all.remove(OsStr::new(name)),
            };
        }
        let theirs = all.remove(OsStr::new("PATH")).unwrap_or_default();
        let path = path(openers, &theirs, &command.program)?;
        all.insert("PATH".into(), path);
        all.insert("BROWSER".into(), openers.join(OPENERS[0]).into());
        Some(all)
    }

    /// Where it runs.
    pub fn home() -> OsString {
        std::env::var_os("HOME").unwrap_or_else(|| "/".into())
    }

    fn build(command: Command, openers: &Path) -> Option<CommandBuilder> {
        let mut built = CommandBuilder::new(&command.program);
        built.args(&command.args);
        // `new` copies the worker's whole environment.
        built.env_clear();
        for (name, value) in environment(&command, openers)? {
            built.env(name, value);
        }
        built.cwd(home());
        Some(built)
    }

    impl Terminal {
        /// Blocking. The receiver ends when no process holds the terminal
        /// any more.
        pub fn open(command: Command) -> Result<(Terminal, mpsc::Receiver<Vec<u8>>), DidNotStart> {
            let openers = openers().map_err(|_| DidNotStart)?;
            let command = build(command, openers.path()).ok_or(DidNotStart)?;
            let pair = native_pty_system().openpty(SIZE).map_err(|_| DidNotStart)?;
            let master = pair.master.as_raw_fd().ok_or(DidNotStart)?;
            // SAFETY: the master is open while `pair` lives.
            let master = unsafe { BorrowedFd::borrow_raw(master) };
            // Every copy of the master shares this flag: no thread may hang
            // in a call.
            // SAFETY: two calls on an open descriptor, with no pointer.
            let set = unsafe {
                let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK)
            };
            if set < 0 {
                return Err(DidNotStart);
            }
            let copy = || master.try_clone_to_owned().map_err(|_| DidNotStart);
            let mut reader = std::fs::File::from(copy()?);
            // Not the crate's writer, which types an end of input when it is
            // dropped.
            let mut writer = std::fs::File::from(copy()?);
            let (printed, output) = mpsc::channel(16);
            std::thread::Builder::new()
                .name("sign-in-output".into())
                .spawn(move || {
                    let mut chunk = [0u8; 8192];
                    // A quiet process that left the group may hold the
                    // terminal for long: look at the receiver at least once
                    // a second.
                    while !printed.is_closed() {
                        match reader.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) if printed.blocking_send(chunk[..n].to_vec()).is_err() => break,
                            Ok(_) => {}
                            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                                until_ready(&reader, libc::POLLIN)
                            }
                            Err(e) if e.kind() == ErrorKind::Interrupted => {}
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|_| DidNotStart)?;
            let (input, typed) = std::sync::mpsc::channel::<Vec<u8>>();
            let gone = Arc::new(AtomicBool::new(false));
            let over = gone.clone();
            std::thread::Builder::new()
                .name("sign-in-input".into())
                .spawn(move || {
                    // A thread: the CLI may not read for long.
                    for data in typed {
                        let mut left = data.as_slice();
                        while !left.is_empty() {
                            if over.load(Ordering::Relaxed) {
                                return;
                            }
                            match writer.write(left) {
                                Ok(0) => return,
                                Ok(n) => left = &left[n..],
                                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                                    until_ready(&writer, libc::POLLOUT)
                                }
                                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                                Err(_) => return,
                            }
                        }
                    }
                })
                .map_err(|_| DidNotStart)?;
            let mut child = pair.slave.spawn_command(command).map_err(|_| DidNotStart)?;
            // Else the output would not end with the CLI's last process.
            drop(pair.slave);
            let Some(pid) = child.process_id() else {
                // Nothing to end it by later.
                let _ = child.kill();
                return Err(DidNotStart);
            };
            let pid = pid as libc::pid_t;
            let terminal = Terminal {
                child,
                input,
                gone,
                pid,
                exit: None,
                _openers: openers,
            };
            Ok((terminal, output))
        }

        /// The CLI's group, to write down.
        pub fn group(&self) -> Option<Group> {
            Group::of(self.pid)
        }

        /// Type `keys` as they are.
        pub fn press(&self, keys: &str) {
            let _ = self.input.send(keys.as_bytes().to_vec());
        }

        /// How it ended; ends what is left of its group too. It takes as long
        /// as the CLI does.
        pub async fn wait(&mut self) -> Exit {
            loop {
                if let Some(exit) = self.ended() {
                    return exit;
                }
                tokio::time::sleep(REAP_EVERY).await;
            }
        }

        /// After [`Self::ended`]: until no process of the group is left.
        async fn gone(&self) {
            while runs(self.pid) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }

        fn ended(&mut self) -> Option<Exit> {
            if self.exit.is_none() {
                let code = match self.child.try_wait() {
                    Ok(None) => return None,
                    Ok(Some(status)) => status.signal().is_none().then(|| status.exit_code()),
                    Err(_) => None,
                };
                // The leader is reaped, but the number stays the group's while
                // the group has a member.
                signal(self.pid, libc::SIGKILL);
                self.exit = Some(Exit { code });
            }
            self.exit
        }

        /// SIGTERM to the group, `grace` to go, then SIGKILL to the group;
        /// answers once the whole group is gone. One that is gone already
        /// only says how. A killed process the system can't let go of yet is
        /// not waited for without end: it runs no more of its own code.
        pub async fn stop(mut self, grace: Duration) -> Exit {
            self.signal(libc::SIGTERM);
            if tokio::time::timeout(grace, self.wait()).await.is_err() {
                self.signal(libc::SIGKILL);
            }
            let left = async {
                let exit = self.wait().await;
                self.gone().await;
                exit
            };
            let gone = tokio::time::timeout(GONE, left).await;
            gone.unwrap_or_else(|_| {
                tracing::warn!(
                    pid = self.pid,
                    "a sign-in's CLI was killed and is still there"
                );
                self.exit.unwrap_or(Exit { code: None })
            })
        }

        /// To the whole group: the crate's `kill` is one SIGHUP to one
        /// process.
        fn signal(&self, what: libc::c_int) {
            // Its leader is not reaped, so the number is not another
            // process's.
            if self.exit.is_none() {
                signal(self.pid, what);
            }
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            self.gone.store(true, Ordering::Relaxed);
            self.signal(libc::SIGKILL);
            // Reaped here, as nobody waits for it any more.
            for _ in 0..50 {
                if self.ended().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[cfg(not(unix))]
mod unsupported {
    use std::time::Duration;

    use tokio::sync::mpsc;

    use super::{Command, DidNotStart};
    use crate::group::Group;
    use crate::printed::Exit;

    /// Never opened.
    pub enum Terminal {}

    impl Terminal {
        pub fn open(_: Command) -> Result<(Terminal, mpsc::Receiver<Vec<u8>>), DidNotStart> {
            Err(DidNotStart)
        }

        pub fn group(&self) -> Option<Group> {
            match *self {}
        }

        pub fn press(&self, _: &str) {
            match *self {}
        }

        pub async fn wait(&mut self) -> Exit {
            match *self {}
        }

        pub async fn stop(self, _: Duration) -> Exit {
            match self {}
        }
    }
}
