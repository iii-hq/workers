//! Installing the Claude Code CLI on this computer, for the person's apps
//! (`provider::claude-code::install`, its `::status` and its `::on-changed`).
//!
//! The whole install is Anthropic's own installer, run as its documentation
//! says to: it needs no Node and no sudo, checks the binary it downloads
//! against its checksum, and leaves `~/.local/bin/claude`, which updates itself
//! afterwards. What counts after a run, whatever it said, is whether `claude`
//! is then found and answers `--version`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::watch;

const INSTALL_LIMIT: Duration = Duration::from_secs(10 * 60);
/// macOS checks a new file the first time it runs, which takes a while.
const VERSION_LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct InstallRequest {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    /// No install ran since the worker started.
    #[default]
    Idle,
    /// An install is going on.
    Running,
    /// Claude Code is on this computer.
    Succeeded,
    /// It could not be installed.
    Failed,
}

/// Where an install is. `provider::claude-code::install` and its `::status` answer this, and its `::on-changed` is called with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstallStatus {
    /// `idle` also answers a worker that restarted mid-install.
    pub state: InstallState,
    /// When the running install began, in epoch milliseconds. Null unless the state is `running`.
    pub started_at_ms: Option<i64>,
    /// Where `claude` is, once the state is `succeeded`.
    pub path: Option<String>,
    /// The first line of `claude --version`, once the state is `succeeded`. Null when it could not be read.
    pub version: Option<String>,
    /// Why it failed, one sentence for people.
    pub error: Option<String>,
    /// Empty unless the state is `failed`: the last lines the installer printed.
    pub log: Vec<String>,
}

/// An install that failed: the sentence for people, and what was printed.
struct Failure {
    error: String,
    log: Vec<String>,
}

/// What a run works with. Tests have folders and commands of their own.
#[derive(Clone)]
#[cfg_attr(not(unix), allow(dead_code))]
struct Setup {
    /// The person's folder, which the installer installs into.
    home: Option<PathBuf>,
    /// Where programs are looked for, and the `PATH` of what runs.
    dirs: Vec<PathBuf>,
    /// The command that installs Claude Code with each downloader, the first
    /// one here that this computer has.
    commands: [(&'static str, String); 2],
    limit: Duration,
}

/// The one install of this worker.
pub struct Installer {
    setup: Setup,
    status: watch::Sender<InstallStatus>,
}

impl Installer {
    /// With this computer's `HOME` and `PATH`.
    pub fn from_env() -> Self {
        let curl = "curl -fsSL https://claude.ai/install.sh | bash";
        let wget = "wget -qO- https://claude.ai/install.sh | bash";
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self::with(Setup {
            dirs: program_dirs(home.as_deref()),
            home,
            commands: [("curl", curl.into()), ("wget", wget.into())],
            limit: INSTALL_LIMIT,
        })
    }

    fn with(setup: Setup) -> Self {
        let status = watch::Sender::default();
        Self { setup, status }
    }

    pub fn status(&self) -> InstallStatus {
        self.status.borrow().clone()
    }

    /// Wakes at every change of the status, and has the last one: a run that
    /// ends at once may show only its end.
    pub fn changes(&self) -> watch::Receiver<InstallStatus> {
        self.status.subscribe()
    }

    /// Starts an install, or joins the one that runs, and answers at once. A
    /// `claude` that is already there is `succeeded` in this same answer. After
    /// a failure it has to start: one that does not is installed again.
    pub async fn start(&self) -> InstallStatus {
        let mut failed_before = false;
        let starts = self.status.send_if_modified(|status| {
            if status.state == InstallState::Running {
                return false;
            }
            failed_before = status.state == InstallState::Failed;
            *status = InstallStatus {
                state: InstallState::Running,
                started_at_ms: Some(crate::now_ms()),
                ..InstallStatus::default()
            };
            true
        });
        if !starts {
            return self.status();
        }
        let there = find_claude(&self.setup);
        let (setup, status) = (self.setup.clone(), self.status.clone());
        // Dropped once there is an answer for the caller.
        let (answer, answered) = tokio::sync::oneshot::channel::<()>();
        // A task of its own: a caller that goes away does not end the install.
        tokio::spawn(async move {
            let there = match there {
                Some(path) => match version(&path, &setup.dirs).await {
                    // Starting over must not turn a `claude` that does not
                    // start into a success with nothing changed.
                    Err(_) if failed_before => None,
                    version => Some((path, version.ok())),
                },
                None => None,
            };
            let ended = match there {
                Some(there) => Ok(there),
                None => {
                    drop(answer);
                    install(&setup).await
                }
            };
            status.send_replace(match ended {
                Ok((path, version)) => {
                    tracing::info!(path = %path.display(), ?version, "Claude Code is installed");
                    InstallStatus {
                        state: InstallState::Succeeded,
                        path: Some(path.to_string_lossy().into_owned()),
                        version,
                        ..InstallStatus::default()
                    }
                }
                Err(Failure { error, log }) => {
                    tracing::warn!(%error, ?log, "Claude Code could not be installed");
                    InstallStatus {
                        state: InstallState::Failed,
                        error: Some(error),
                        log,
                        ..InstallStatus::default()
                    }
                }
            });
        });
        let _ = answered.await;
        self.status()
    }
}

/// `PATH`, then the usual folders: a daemon's `PATH` is short. No relative
/// one, which would mean whatever folder the worker runs in.
fn program_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let local_bin = home.map(|home| home.join(".local/bin"));
    let usual = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/home/linuxbrew/.linuxbrew/bin",
        "/opt/local/bin",
        "/usr/bin",
        "/bin",
    ];
    std::env::split_paths(&path)
        .chain(local_bin)
        .chain(usual.map(PathBuf::from))
        .filter(|dir| dir.is_absolute())
        .collect()
}

fn path_var(dirs: &[PathBuf]) -> OsString {
    std::env::join_paths(dirs).unwrap_or_default()
}

fn is_executable(path: &Path) -> bool {
    path.metadata().is_ok_and(|meta| {
        #[cfg(unix)]
        let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
        #[cfg(not(unix))]
        let runs = true;
        meta.is_file() && runs
    })
}

fn find(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    dirs.iter()
        .map(|dir| dir.join(&file))
        .find(|path| is_executable(path))
}

/// Where every worker looks. The tmux worker signs in with the `claude` it
/// finds on `PATH` or in the usual folders, so one that is only at the
/// harness's own `harness.claude` is not there for it.
fn find_claude(setup: &Setup) -> Option<PathBuf> {
    find("claude", &setup.dirs)
}

/// The first line of `claude --version`, or why there is none.
async fn version(claude: &Path, dirs: &[PathBuf]) -> Result<String, String> {
    let output = Command::new(claude)
        .arg("--version")
        .env("PATH", path_var(dirs))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(VERSION_LIMIT, output)
        .await
        .map_err(|_| "claude --version took too long".to_string())?
        .map_err(|error| format!("claude --version: {error}"))?;
    let said = String::from_utf8_lossy(&output.stdout);
    match said.lines().next().map(str::trim) {
        Some(line) if output.status.success() && !line.is_empty() => Ok(line.to_string()),
        _ => Err(format!(
            "claude --version: {} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(not(unix))]
async fn install(_: &Setup) -> Result<(PathBuf, Option<String>), Failure> {
    Err(Failure {
        error: "Claude Code can be installed from here only on Linux and macOS.".into(),
        log: Vec::new(),
    })
}

#[cfg(unix)]
use on_unix::install;

/// Running the installer, on Linux and macOS, as `install.sh` does.
#[cfg(unix)]
mod on_unix {
    use tokio::io::AsyncReadExt;
    use tokio::process::ChildStdout;

    use super::*;

    /// How long the pipe is read after the installer ended: a process it left
    /// running may hold it open.
    const DRAIN_LIMIT: Duration = Duration::from_secs(2);
    const LOG_BYTES: usize = 64 * 1024;
    const LOG_LINES: usize = 200;
    const LINE_CHARS: usize = 500;

    pub(super) async fn install(setup: &Setup) -> Result<(PathBuf, Option<String>), Failure> {
        let fail = |error: String, log: Vec<String>| Err(Failure { error, log });
        // The installer would write under `/.claude`.
        if !setup.home.as_ref().is_some_and(|home| home.is_absolute()) {
            let error = "HOME isn't set for the engine, so there's no folder to put Claude Code in. Set HOME and start the engine again.";
            return fail(error.into(), Vec::new());
        }
        let bash = find("bash", &setup.dirs);
        let command = setup
            .commands
            .iter()
            .find(|(downloader, _)| find(downloader, &setup.dirs).is_some());
        let (bash, command) = match (bash, command) {
            (Some(bash), Some((_, command))) => (bash, command),
            (bash, command) => {
                let missing = match (bash, command) {
                    (None, None) => "bash, and curl or wget",
                    (None, _) => "bash",
                    _ => "curl or wget",
                };
                let error = format!(
                    "Installing Claude Code needs {missing}, which this computer does not have."
                );
                return fail(error, Vec::new());
            }
        };

        let started = Command::new(bash)
            // `pipefail`: without it a download that failed would pass for an
            // install, as the bash it is piped to has nothing to run.
            .args(["-o", "pipefail", "-c", &format!("exec 2>&1; {command}")])
            .env("PATH", path_var(&setup.dirs))
            // A file bash would run first, which could change that `PATH`.
            .env_remove("BASH_ENV")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn();
        let mut child = match started {
            Ok(child) => child,
            Err(error) => {
                let error = format!("The Claude Code installer could not be started: {error}.");
                return fail(error, Vec::new());
            }
        };
        let mut group = Group(child.id());
        let mut pipe = child.stdout.take().expect("stdout is piped");
        let mut said = Vec::new();
        let ended = tokio::time::timeout(setup.limit, async {
            tokio::select! {
                status = child.wait() => return status,
                () = keep_end(&mut pipe, &mut said) => {}
            }
            child.wait().await
        })
        .await;
        match ended {
            Err(_) => {
                group.stop();
                let _ = child.wait().await;
            }
            // Waited for: its id may be another program's from here on.
            Ok(_) => group.0 = None,
        }
        let _ = tokio::time::timeout(DRAIN_LIMIT, keep_end(&mut pipe, &mut said)).await;
        let mut log = lines(&said);

        let Ok(status) = ended else {
            let error = "Installing Claude Code took too long and was stopped.";
            return fail(error.into(), log);
        };
        let Some(claude) = find_claude(setup) else {
            let error = match status {
                Ok(status) if status.success() => {
                    "The Claude Code installer finished, but there is still no `claude` program."
                        .to_string()
                }
                Ok(status) => format!("The Claude Code installer failed ({status})."),
                Err(error) => format!("The Claude Code installer failed ({error})."),
            };
            return fail(error, log);
        };
        match version(&claude, &setup.dirs).await {
            Ok(version) => Ok((claude, Some(version))),
            Err(why) => {
                log.extend(lines(why.as_bytes()));
                // The first one in lookup order, which is the one the tmux
                // worker and the ADE run too: not always the installer's.
                let claude = claude.display();
                fail(
                    format!("The `claude` program at {claude} does not start."),
                    log,
                )
            }
        }
    }

    /// The installer's process group. Dropping it stops every program in it:
    /// a worker that shuts down in the middle of an install must not leave the
    /// download and the installer running with nothing to stop them.
    struct Group(Option<u32>);

    impl Group {
        fn stop(&mut self) {
            if let Some(group) = self.0.take() {
                // SAFETY: a negative pid signals the group `process_group(0)`
                // made for the child, whose id nothing else has until it is
                // waited for.
                unsafe { libc::kill(-(group as i32), libc::SIGKILL) };
            }
        }
    }

    impl Drop for Group {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// Reads `pipe` to its end into `said`, which keeps the last [`LOG_BYTES`].
    /// Dropped halfway, it loses nothing it read.
    async fn keep_end(pipe: &mut ChildStdout, said: &mut Vec<u8>) {
        let mut chunk = [0u8; 4096];
        while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
            said.extend_from_slice(&chunk[..read]);
            said.drain(..said.len().saturating_sub(LOG_BYTES));
        }
    }

    /// The last lines of what a program printed, without colours, and a line
    /// it drew over (a progress bar) as it was left.
    pub(super) fn lines(said: &[u8]) -> Vec<String> {
        let text = crate::cli::background::strip_escapes(&String::from_utf8_lossy(said));
        let mut lines: Vec<String> = text
            .lines()
            .filter_map(|line| line.rsplit('\r').find(|part| !part.trim().is_empty()))
            .map(|line| line.trim_end().chars().take(LINE_CHARS).collect())
            .collect();
        lines.drain(..lines.len().saturating_sub(LOG_LINES));
        lines
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    /// Runs `script` with the system's tools. The tests' programs are written
    /// this way and not by the test itself: a file it holds open for writing
    /// as another test starts a program cannot be run ("text file busy").
    fn sh(dir: &Path, script: &str) {
        let done = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .current_dir(dir)
            .env("PATH", "/usr/bin:/bin")
            .status()
            .unwrap();
        assert!(done.success(), "{script}");
    }

    /// Writes a `claude` that answers `--version`, wherever it runs.
    pub(crate) const PUT_CLAUDE: &str = "printf '#!/bin/sh\\necho \"9.9.9 (Claude Code)\"\\necho more\\n' > claude && chmod +x claude";
    /// Writes one that does not start.
    const PUT_BROKEN_CLAUDE: &str =
        "printf '#!/bin/sh\\necho no such lib >&2; exit 1\\n' > claude && chmod +x claude";

    /// A computer whose only programs are `bash` and a `curl` that must never
    /// run, all in the one folder where programs are looked for. `script`, run
    /// there, stands for the download and the installer.
    pub(crate) fn computer(script: &str, limit: Duration) -> (tempfile::TempDir, Installer) {
        let dir = tempfile::tempdir().unwrap();
        sh(
            dir.path(),
            "ln -s /bin/bash bash; printf '#!/bin/sh\\nexit 99\\n' > curl; chmod +x curl",
        );
        let command = format!(
            "PATH=/usr/bin:/bin; cd '{}'; echo ran >> runs; {script}",
            dir.path().display()
        );
        let installer = Installer::with(Setup {
            home: Some(dir.path().to_path_buf()),
            dirs: vec![dir.path().to_path_buf()],
            commands: [("curl", command.clone()), ("wget", command)],
            limit,
        });
        (dir, installer)
    }

    fn runs(dir: &tempfile::TempDir) -> usize {
        std::fs::read_to_string(dir.path().join("runs")).map_or(0, |runs| runs.lines().count())
    }

    async fn ended(installer: &Installer) -> InstallStatus {
        for _ in 0..1500 {
            let status = installer.status();
            if status.state != InstallState::Running {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the install did not end");
    }

    fn succeeded(path: &Path) -> InstallStatus {
        InstallStatus {
            state: InstallState::Succeeded,
            path: Some(path.display().to_string()),
            version: Some("9.9.9 (Claude Code)".into()),
            ..InstallStatus::default()
        }
    }

    #[tokio::test]
    async fn an_install_ends_with_where_claude_is_and_its_version() {
        let (dir, installer) = computer(&format!("echo Setting up; {PUT_CLAUDE}"), LONG);
        assert_eq!(installer.status(), InstallStatus::default());
        let started = installer.start().await;
        assert_eq!(started.state, InstallState::Running);
        assert!(started.started_at_ms.is_some());
        assert_eq!(
            ended(&installer).await,
            succeeded(&dir.path().join("claude"))
        );
        // Asked again, it finds that one.
        assert_eq!(
            installer.start().await,
            succeeded(&dir.path().join("claude"))
        );
        assert_eq!(runs(&dir), 1);
    }

    #[tokio::test]
    async fn a_failed_install_says_so_with_what_the_installer_printed_and_can_start_over() {
        let (dir, installer) = computer("echo out; echo oops >&2; exit 7", LONG);
        installer.start().await;
        let failed = ended(&installer).await;
        assert_eq!(failed.state, InstallState::Failed);
        let error = failed.error.unwrap();
        assert!(error.contains("failed (exit status: 7)"), "{error}");
        assert_eq!(failed.log, ["out", "oops"]);
        assert_eq!((failed.path, failed.started_at_ms), (None, None));

        assert_eq!(installer.start().await.state, InstallState::Running);
        ended(&installer).await;
        assert_eq!(runs(&dir), 2);

        // A working `claude` that got there another way is the answer at once.
        sh(dir.path(), PUT_CLAUDE);
        assert_eq!(
            installer.start().await,
            succeeded(&dir.path().join("claude"))
        );
        assert_eq!(runs(&dir), 2);
    }

    #[tokio::test]
    async fn a_download_that_fails_fails_the_install() {
        let (_dir, installer) = computer("cat not-there | sh", LONG);
        installer.start().await;
        let failed = ended(&installer).await;
        assert!(failed.error.unwrap().contains("failed (exit status: 1)"));
        assert!(failed.log[0].contains("not-there"), "{:?}", failed.log);
    }

    #[tokio::test]
    async fn an_installer_that_leaves_no_working_claude_failed() {
        let (_dir, installer) = computer("echo done", LONG);
        installer.start().await;
        let failed = ended(&installer).await;
        assert!(failed.error.unwrap().contains("still no `claude`"));
        assert_eq!(failed.log, ["done"]);

        // Starting over installs again, and does not take that `claude` for one.
        let (dir, installer) = computer(PUT_BROKEN_CLAUDE, LONG);
        for run in 1..=2 {
            assert_eq!(installer.start().await.state, InstallState::Running);
            let failed = ended(&installer).await;
            assert_eq!(failed.state, InstallState::Failed);
            assert!(failed.error.unwrap().contains("does not start"));
            assert!(failed.log[0].contains("no such lib"), "{:?}", failed.log);
            assert_eq!(runs(&dir), run);
        }
    }

    #[tokio::test]
    async fn starting_over_replaces_a_claude_that_does_not_start() {
        let script = format!("if [ -e claude ]; then {PUT_CLAUDE}; else {PUT_BROKEN_CLAUDE}; fi");
        let (dir, installer) = computer(&script, LONG);
        installer.start().await;
        assert_eq!(ended(&installer).await.state, InstallState::Failed);
        assert_eq!(installer.start().await.state, InstallState::Running);
        assert_eq!(
            ended(&installer).await,
            succeeded(&dir.path().join("claude"))
        );
        assert_eq!(runs(&dir), 2);
    }

    #[tokio::test]
    async fn an_install_past_its_limit_is_stopped_with_what_it_started() {
        let script = "echo started; (while :; do echo beat >> beats; sleep 0.05; done) & sleep 60";
        let (dir, installer) = computer(script, Duration::from_millis(600));
        installer.start().await;
        let failed = ended(&installer).await;
        assert_eq!(failed.state, InstallState::Failed);
        assert!(failed.error.unwrap().contains("took too long"));
        assert_eq!(failed.log, ["started"]);
        let beats = || std::fs::read_to_string(dir.path().join("beats")).unwrap();
        let at_the_end = beats();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(beats(), at_the_end, "a process of the installer still runs");
    }

    #[tokio::test]
    async fn a_claude_that_does_not_start_and_comes_first_is_named_as_the_failure() {
        let script = format!("if [ -e again ]; then {PUT_CLAUDE}; else touch again; exit 1; fi");
        let (dir, mut installer) = computer(&script, LONG);
        let first = dir.path().join("first");
        std::fs::create_dir(&first).unwrap();
        installer.setup.dirs.insert(0, first.clone());
        installer.start().await;
        assert_eq!(ended(&installer).await.state, InstallState::Failed);

        // Before the folder the installer writes in, as on a `PATH`.
        sh(&first, PUT_BROKEN_CLAUDE);
        installer.start().await;
        let failed = ended(&installer).await;
        assert!(is_executable(&dir.path().join("claude")));
        assert_eq!(
            failed.error.unwrap(),
            format!(
                "The `claude` program at {} does not start.",
                first.join("claude").display()
            )
        );
        assert_eq!(runs(&dir), 2);
    }

    #[test]
    fn a_worker_that_stops_takes_the_installer_with_it() {
        let script = "(while :; do echo beat >> beats; sleep 0.05; done) & sleep 60";
        let (dir, installer) = computer(script, LONG);
        let beats = || std::fs::read_to_string(dir.path().join("beats")).unwrap_or_default();
        let worker = tokio::runtime::Runtime::new().unwrap();
        worker.block_on(async {
            installer.start().await;
            while beats().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        // The worker's end: its tasks are dropped where they wait.
        drop(worker);
        std::thread::sleep(Duration::from_millis(100));
        let at_the_end = beats();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(beats(), at_the_end, "a process of the installer still runs");
    }

    #[tokio::test]
    async fn a_second_start_joins_the_run() {
        let script = format!("until [ -e go ]; do sleep 0.02; done; {PUT_CLAUDE}");
        let (dir, installer) = computer(&script, LONG);
        let first = installer.start().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(installer.start().await, first);
        assert_eq!(installer.status(), first);
        std::fs::write(dir.path().join("go"), "").unwrap();
        assert_eq!(ended(&installer).await.state, InstallState::Succeeded);
        assert_eq!(runs(&dir), 1);
    }

    #[tokio::test]
    async fn every_change_of_the_status_is_told() {
        async fn told(changes: &mut watch::Receiver<InstallStatus>) -> InstallStatus {
            let change = tokio::time::timeout(LONG, changes.changed()).await;
            change.expect("a change is told").unwrap();
            changes.borrow_and_update().clone()
        }

        let script = format!("until [ -e go ]; do sleep 0.02; done; {PUT_CLAUDE}");
        let (dir, installer) = computer(&script, LONG);
        let mut changes = installer.changes();
        let started = installer.start().await;
        assert_eq!(started.state, InstallState::Running);
        assert_eq!(told(&mut changes).await, started);
        // Joining the run changes nothing.
        installer.start().await;
        assert!(!changes.has_changed().unwrap());
        std::fs::write(dir.path().join("go"), "").unwrap();
        let found = succeeded(&dir.path().join("claude"));
        assert_eq!(told(&mut changes).await, found);

        // Already there: the same end, told again.
        installer.start().await;
        assert_eq!(told(&mut changes).await, found);

        let (_dir, installer) = computer("exit 1", LONG);
        let mut changes = installer.changes();
        installer.start().await;
        let failed = ended(&installer).await;
        assert_eq!(failed.state, InstallState::Failed);
        assert_eq!(told(&mut changes).await, failed);
    }

    #[tokio::test]
    async fn a_claude_already_there_is_the_answer_and_nothing_runs() {
        let (dir, installer) = computer("exit 1", LONG);
        sh(dir.path(), PUT_CLAUDE);
        let found = succeeded(&dir.path().join("claude"));
        assert_eq!(installer.start().await, found);

        // One that does not say its version is still there.
        sh(dir.path(), "printf '#!/bin/sh\\nexit 1\\n' > claude");
        let silent = installer.start().await;
        assert_eq!(silent.state, InstallState::Succeeded);
        assert_eq!(silent.version, None);
        assert_eq!(runs(&dir), 0);
    }

    #[tokio::test]
    async fn without_bash_or_a_downloader_nothing_runs_and_the_sentence_names_it() {
        for (gone, missing) in [
            ("curl", "needs curl or wget,"),
            ("bash", "needs bash,"),
            ("bash curl", "needs bash, and curl or wget,"),
        ] {
            let (dir, installer) = computer(PUT_CLAUDE, LONG);
            sh(dir.path(), &format!("rm {gone}"));
            installer.start().await;
            let failed = ended(&installer).await;
            assert_eq!(failed.state, InstallState::Failed);
            let error = failed.error.unwrap();
            assert!(error.contains(missing), "{error}");
            assert_eq!(runs(&dir), 0);
        }
        // With only wget, its command runs.
        let (dir, mut installer) = computer(PUT_CLAUDE, LONG);
        installer.setup.commands[0].1 = "exit 1".into();
        sh(dir.path(), "mv curl wget");
        installer.start().await;
        assert_eq!(ended(&installer).await.state, InstallState::Succeeded);
    }

    #[tokio::test]
    async fn without_a_home_nothing_runs() {
        for home in [None, Some(""), Some("me")] {
            let (dir, mut installer) = computer(PUT_CLAUDE, LONG);
            installer.setup.home = home.map(PathBuf::from);
            installer.start().await;
            let failed = ended(&installer).await;
            assert_eq!(failed.state, InstallState::Failed);
            assert_eq!(
                failed.error.unwrap(),
                "HOME isn't set for the engine, so there's no folder to put Claude Code in. Set HOME and start the engine again."
            );
            assert_eq!(runs(&dir), 0);
        }
    }

    #[test]
    fn the_real_commands_are_anthropics_installer() {
        let installer = Installer::from_env();
        assert_eq!(
            installer.setup.commands,
            [
                (
                    "curl",
                    "curl -fsSL https://claude.ai/install.sh | bash".to_string()
                ),
                (
                    "wget",
                    "wget -qO- https://claude.ai/install.sh | bash".to_string()
                ),
            ]
        );
        assert!(installer.setup.dirs.iter().all(|dir| dir.is_absolute()));
    }

    #[test]
    fn the_log_is_the_last_lines_without_colours_and_progress_bars() {
        assert_eq!(
            on_unix::lines(b"\x1b[1;32mok\x1b[0m\n\n 10%\r 50%\r100%\r\nend"),
            ["ok", "100%", "end"]
        );
        let long = format!("{}\n", "x".repeat(900)).repeat(900);
        let kept = on_unix::lines(long.as_bytes());
        assert_eq!((kept.len(), kept[0].len()), (200, 500));
    }

    #[test]
    fn every_key_of_the_status_is_always_there() {
        assert_eq!(
            serde_json::to_value(InstallStatus::default()).unwrap(),
            serde_json::json!({
                "state": "idle", "started_at_ms": null, "path": null,
                "version": null, "error": null, "log": [],
            })
        );
        let states = [
            InstallState::Running,
            InstallState::Succeeded,
            InstallState::Failed,
        ];
        assert_eq!(
            serde_json::to_value(states).unwrap(),
            serde_json::json!(["running", "succeeded", "failed"])
        );
    }
}
