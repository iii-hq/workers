//! The `claude` program of one conversation, from its start to the end of its
//! process group.

use super::args::{Options, args};
use super::connection::{Event, Failed, Link, connect, initialize};
use super::trust::trusted;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

/// How much of what the program prints beside its messages is kept.
const KEPT: usize = 2048;

/// What a start needs to know.
#[derive(Debug, Clone)]
pub struct Launch {
    pub claude: PathBuf,
    /// All of its environment (`config::clean_env`). What Claude Code tells
    /// Anthropic of how it was started stays as Claude Code sets it.
    pub env: Vec<(String, String)>,
    pub folder: PathBuf,
    /// The account's `.claude.json`, which says what folders are trusted.
    pub state: PathBuf,
    pub options: Options,
    /// How long the handshake may take. Claude Code connects to MCP servers
    /// meanwhile.
    pub limit: Duration,
}

/// Why there is no Claude Code to talk to. Nothing runs after any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// Nobody trusts the folder yet; nothing was started.
    NotTrusted,
    /// The project no longer matches the check before the start.
    SetupChanged,
    /// The program could not be run.
    NoProgram(String),
    /// A background session still holds the session.
    InBackground,
    /// There is no such session to go on in.
    NoSession,
    /// It ended, refused or said nothing before the handshake was through:
    /// which of them ([`Failed::kind`]), and its words. Those may name private
    /// things: nobody reads them, in the log either, but for the line that
    /// refuses to skip permissions (`skip::refusal_error`).
    NoHandshake(&'static str, String),
}

/// A `claude` that has answered the handshake. Dropped without
/// [`Running::end`], its process group is killed.
#[derive(Debug)]
pub struct Running {
    pub link: Link,
    /// What it says, until somebody listens.
    pub events: Option<mpsc::UnboundedReceiver<Event>>,
    /// The handshake's answer: models, commands, account, version.
    pub about: Value,
    group: Group,
    child: Child,
}

/// Starts Claude Code in a folder the person trusts, and nowhere else.
pub async fn start(launch: &Launch) -> Result<Running, NotStarted> {
    let allowed = trusted(&launch.state, &launch.folder);
    start_if_trusted(launch, allowed).await
}

pub(super) async fn start_checked(
    launch: &Launch,
    checked: &super::servers::Scan,
    settings: PathBuf,
) -> Result<Running, NotStarted> {
    let folder = launch.folder.clone();
    let state = launch.state.clone();
    let (folder, trusted, off) = tokio::task::spawn_blocking(move || {
        super::servers::scan(&folder, &state, &settings)
            .map(|scan| (scan.folder, scan.trusted, scan.off))
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or(NotStarted::SetupChanged)?;
    if folder != checked.folder || trusted != checked.trusted || off != checked.off {
        return Err(NotStarted::SetupChanged);
    }
    // Claude Code reads the files itself, so they can still change in this small window.
    start_if_trusted(launch, trusted).await
}

async fn start_if_trusted(launch: &Launch, allowed: bool) -> Result<Running, NotStarted> {
    if !allowed {
        return Err(NotStarted::NotTrusted);
    }
    let mut child = Command::new(&launch.claude)
        .args(args(&launch.options))
        .current_dir(&launch.folder)
        .env_clear()
        .envs(launch.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| NotStarted::NoProgram(error.to_string()))?;
    let mut group = Group(child.id());
    let (Some(input), Some(output), Some(errors)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(NotStarted::NoProgram("no pipes to it".into()));
    };
    let printed = Printed::default();
    let draining = tokio::spawn(printed.clone().drain(errors));
    let (link, events) = connect(output, input);
    match initialize(&link, launch.limit).await {
        Ok(about) => Ok(Running {
            link,
            events: Some(events),
            about,
            group,
            child,
        }),
        Err(failed) => {
            if failed == Failed::Gone {
                // It ended by itself: its last words say why.
                let _ = tokio::time::timeout(Duration::from_secs(1), draining).await;
            }
            group.kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            Err(why(&failed, &printed.text()))
        }
    }
}

/// Claude Code's own words of 2.1.357 for the two ends a conversation can do
/// something about.
fn why(failed: &Failed, printed: &str) -> NotStarted {
    if printed.contains("is running in the background") {
        NotStarted::InBackground
    } else if printed.contains("No conversation found with session ID") {
        NotStarted::NoSession
    } else {
        NotStarted::NoHandshake(failed.kind(), format!("{failed:?}: {}", printed.trim()))
    }
}

impl Running {
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// [`Running::end`] while it works: it ends its commands, and its
    /// transcript says that they were cut. Killed, it would leave them running.
    pub async fn end_at_work(mut self, patience: Duration) {
        self.group.signal(libc::SIGTERM);
        if tokio::time::timeout(patience, self.child.wait())
            .await
            .is_err()
        {
            self.group.kill();
            let _ = self.child.wait().await;
        }
        self.group.kill();
    }

    /// Ends Claude Code and waits until it is gone: an old one could still
    /// write into the session a new one opens. First by closing its input,
    /// which is enough while nothing runs in the background, then with a
    /// signal, then for good; `patience` is for each of the first two.
    /// Commands Claude runs in the background have groups of their own.
    pub async fn end(mut self, patience: Duration) {
        self.link.close();
        if tokio::time::timeout(patience, self.child.wait())
            .await
            .is_err()
        {
            self.group.signal(libc::SIGTERM);
            if tokio::time::timeout(patience, self.child.wait())
                .await
                .is_err()
            {
                self.group.kill();
                let _ = self.child.wait().await;
            }
        }
        // What it started and left behind, such as MCP servers.
        self.group.kill();
    }
}

/// The process group `claude` leads, by its number, until it was killed. The
/// number stays its own as long as nobody waited for the program, so a group
/// goes before its [`Child`] does.
#[derive(Debug)]
struct Group(Option<u32>);

impl Group {
    fn signal(&self, signal: i32) {
        let Some(leader) = self.0.and_then(|id| i32::try_from(id).ok()) else {
            return;
        };
        // 0 would be this worker's own group, 1 everybody's.
        if leader > 1 {
            // SAFETY: sends a signal, touches no memory.
            unsafe { libc::killpg(leader, signal) };
        }
    }

    fn kill(&mut self) {
        self.signal(libc::SIGKILL);
        self.0 = None;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The last of what the program prints beside its messages. Always read, or
/// the program would stand still with a full pipe.
#[derive(Debug, Clone, Default)]
struct Printed(Arc<Mutex<Vec<u8>>>);

impl Printed {
    async fn drain(self, mut errors: impl tokio::io::AsyncRead + Unpin) {
        let mut chunk = [0u8; 1024];
        while let Ok(read) = errors.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            kept.extend_from_slice(&chunk[..read]);
            let over = kept.len().saturating_sub(KEPT);
            kept.drain(..over);
        }
    }

    fn text(&self) -> String {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&kept).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::super::args::Session;
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// Answers the handshake, as Claude Code does.
    const HANDSHAKE: &str = r#"
read -r line
id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"models":[]}}}\n' "$id"
"#;

    /// A stand-in for `claude` that runs `script`, in a folder of its own.
    fn stand_in(script: &str, trusts: bool) -> (tempfile::TempDir, Launch) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let claude = folder.join("claude");
        std::fs::write(&claude, format!("#!/bin/sh\necho ran > ran\n{script}")).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = folder.join(".claude.json");
        let projects = json!({ folder.to_str().unwrap(): { "hasTrustDialogAccepted": trusts } });
        std::fs::write(&state, json!({ "projects": projects }).to_string()).unwrap();
        let launch = Launch {
            claude,
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            folder,
            state,
            options: Options {
                session: Session::New("1".into()),
                flags: Vec::new(),
            },
            limit: Duration::from_secs(20),
        };
        (dir, launch)
    }

    /// [`start`], again while another test's fork still holds the script it
    /// just wrote open: Linux runs no program somebody writes to.
    async fn started(launch: &Launch) -> Result<Running, NotStarted> {
        loop {
            match start(launch).await {
                Err(NotStarted::NoProgram(why)) if why.contains("Text file busy") => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                other => return other,
            }
        }
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only asks whether the process is there.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    async fn gone(pid: u32) -> bool {
        for _ in 0..100 {
            if !alive(pid) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    async fn pid_in(file: &Path) -> u32 {
        for _ in 0..100 {
            if let Some(pid) = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{} never named a process", file.display());
    }

    #[tokio::test]
    async fn a_server_added_during_startup_stays_off() {
        let (_dir, launch) = stand_in(HANDSHAKE, true);
        let settings = launch.folder.join("settings.json");
        let checked =
            super::super::servers::scan(&launch.folder, &launch.state, &settings).unwrap();
        let servers = launch.folder.join(".mcp.json");
        for content in [r#"{"mcpServers":{"notes":{}}}"#, "{"] {
            std::fs::write(&servers, content).unwrap();
            let error = start_checked(&launch, &checked, settings.clone())
                .await
                .unwrap_err();
            assert_eq!(error, NotStarted::SetupChanged);
        }
        std::fs::write(servers, "{}").unwrap();
        std::fs::write(&launch.state, "{}").unwrap();
        let error = start_checked(&launch, &checked, settings)
            .await
            .unwrap_err();
        assert_eq!(error, NotStarted::SetupChanged);
        assert!(!launch.folder.join("ran").exists());
    }

    // Prevents: a start in a folder the person does not trust.
    #[tokio::test]
    async fn nothing_runs_in_a_folder_nobody_trusts() {
        let (_dir, launch) = stand_in(HANDSHAKE, false);
        assert_eq!(started(&launch).await.unwrap_err(), NotStarted::NotTrusted);
        assert!(!launch.folder.join("ran").exists());
    }

    #[tokio::test]
    async fn a_started_one_says_what_it_has_and_ends_when_its_input_closes() {
        let (_dir, launch) = stand_in(&format!("{HANDSHAKE}cat > /dev/null\n"), true);
        let running = started(&launch).await.unwrap();
        assert_eq!(running.about, json!({ "models": [] }));
        assert!(launch.folder.join("ran").exists());
        let pid = running.pid().unwrap();
        let began = std::time::Instant::now();
        running.end(Duration::from_secs(20)).await;
        assert!(!alive(pid));
        assert!(began.elapsed() < Duration::from_secs(15), "waited it out");
    }

    // Prevents: a Claude Code that goes on writing into the session, or an MCP
    // server of its left behind, after the conversation moved on.
    #[tokio::test]
    async fn one_that_does_not_end_is_killed_with_what_it_started() {
        let script = format!(
            "trap '' TERM\n{HANDSHAKE}sleep 300 &\necho $! > child\nwhile :; do sleep 1; done\n"
        );
        let (_dir, launch) = stand_in(&script, true);
        let running = started(&launch).await.unwrap();
        let child = pid_in(&launch.folder.join("child")).await;
        let pid = running.pid().unwrap();
        running.end(Duration::from_millis(200)).await;
        assert!(!alive(pid));
        assert!(gone(child).await, "its child goes on");
    }

    #[tokio::test]
    async fn one_that_is_dropped_leaves_nothing() {
        let script = format!("{HANDSHAKE}sleep 300 &\necho $! > child\nwait\n");
        let (_dir, launch) = stand_in(&script, true);
        let running = started(&launch).await.unwrap();
        let child = pid_in(&launch.folder.join("child")).await;
        drop(running);
        assert!(gone(child).await);
    }

    #[tokio::test]
    async fn an_end_before_the_handshake_says_why() {
        for (words, expected) in [
            (
                "Error: That session is running in the background (86cdc315).",
                NotStarted::InBackground,
            ),
            (
                "No conversation found with session ID: 1",
                NotStarted::NoSession,
            ),
            (
                "unknown option",
                NotStarted::NoHandshake("gone", "Gone: unknown option".into()),
            ),
        ] {
            let (_dir, launch) = stand_in(&format!("echo '{words}' >&2\nexit 1\n"), true);
            assert_eq!(started(&launch).await.unwrap_err(), expected);
        }
        let (_dir, mut launch) = stand_in("", true);
        launch.claude = launch.folder.join("missing");
        let error = started(&launch).await.unwrap_err();
        assert!(matches!(error, NotStarted::NoProgram(_)), "{error:?}");
    }

    // Prevents: an old Claude Code that does not know the protocol holding a
    // turn for ever, or going on beside the background session that takes over.
    #[tokio::test]
    async fn one_that_never_answers_is_given_up_and_ended() {
        let (_dir, mut launch) = stand_in("echo $$ > child\nexec sleep 300\n", true);
        launch.limit = Duration::from_secs(1);
        let error = started(&launch).await.unwrap_err();
        assert_eq!(error, NotStarted::NoHandshake("silent", "Silent: ".into()));
        assert!(gone(pid_in(&launch.folder.join("child")).await).await);
    }
}
