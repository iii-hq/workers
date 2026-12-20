//! The `terminal.agent` provider against a real tmux on a private socket:
//! an agent in a pane in each of its three states (screen fixtures of Claude
//! Code and Codex, and Claude Code's session file), the identity of its
//! process, the project of its folder and the "needs you" item. Skips when
//! tmux, bash or sleep are missing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_activity::{ActivityRecord, AttentionRecord, ObservedState, SnapshotPage, SnapshotRequest};
use tmux::collector::{Collector, ConsoleClients};
use tmux::config::WorkerConfig;
use tmux::functions::{Ctx, sessions};
use tmux::provider::{self, ProjectFolders, Provider};

struct Server {
    socket: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .args(["-L", &self.socket, "kill-server"])
            .env_remove("TMUX")
            .output();
        let dir = std::env::var("TMUX_TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        let _ = std::fs::remove_file(format!("{dir}/tmux-{uid}/{}", self.socket));
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let base = std::env::var_os("CARGO_TARGET_TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("terminal-agent-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn installed(program: &str, flag: &str) -> bool {
    std::process::Command::new(program)
        .arg(flag)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

struct World {
    _server: Server,
    ctx: Ctx,
    provider: Arc<Provider>,
}

fn world(projects: Vec<ProjectFolders>) -> World {
    let socket = format!("iii-tmux-test-{}", uuid::Uuid::new_v4().simple());
    let config = WorkerConfig {
        socket_name: Some(socket.clone()),
        busy_window_ms: 250,
        ..WorkerConfig::default()
    }
    .into_shared();
    let collector = Arc::new(Collector::sandboxed(config, ConsoleClients::default()));
    assert!(!collector.accounts().can_fetch());
    let iii = iii_sdk::IIIClient::new("ws://stub-not-connected:0");
    let monitor = tmux::events::Monitor::new(iii.clone(), collector.clone());
    let provider = provider::build(
        &iii,
        collector.clone(),
        "test".to_owned(),
        Arc::new(move || {
            let projects = projects.clone();
            Box::pin(async move { projects })
        }),
    );
    World {
        _server: Server { socket },
        ctx: Ctx {
            collector,
            monitor,
            transcripts: Default::default(),
        },
        provider,
    }
}

/// A session whose only pane prints `screen` and then runs a process named
/// `agent` (`exec -a`), so the worker takes it for that agent.
async fn open_agent(w: &World, name: &str, cwd: &str, screen: &Path, agent: &str, config: &Path) {
    let command = format!(
        "env CLAUDE_CONFIG_DIR={config} bash -c \"cat {screen}; exec -a {agent} sleep 120\"",
        config = config.display(),
        screen = screen.display(),
    );
    sessions::create(
        &w.ctx,
        sessions::CreateSessionInput {
            name: Some(name.into()),
            cwd: Some(cwd.into()),
            command: Some(command),
            window_name: None,
            remain_on_exit: false,
            claude: None,
        },
    )
    .await
    .unwrap();
}

async fn eventually<T>(
    what: &str,
    w: &World,
    mut pick: impl FnMut(&SnapshotPage) -> Option<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let page = w.provider.snapshot(SnapshotRequest::default()).await;
        if let Some(value) = pick(&page) {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn named<'a>(page: &'a SnapshotPage, text: &str) -> Option<&'a ActivityRecord> {
    page.activities.iter().find(|a| a.name.contains(text))
}

fn item_of<'a>(page: &'a SnapshotPage, activity: &ActivityRecord) -> Option<&'a AttentionRecord> {
    page.attention
        .iter()
        .find(|item| item.activity_id.as_deref() == Some(activity.id.as_str()))
}

#[tokio::test]
async fn agents_in_panes_are_activities_in_their_three_states() {
    if !installed("tmux", "-V")
        || !installed("bash", "--version")
        || !installed("sleep", "--version")
    {
        eprintln!("tmux, bash or sleep missing; skipping");
        return;
    }
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    let work = work.canonicalize().unwrap();
    let w = world(vec![ProjectFolders {
        id: "project-1".into(),
        folders: vec![work.to_string_lossy().into_owned()],
    }]);
    let config = scratch.0.join("claude-config");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    let inside = work.join("src");

    open_agent(
        &w,
        "cw",
        inside.to_str().unwrap(),
        &fixture("claude-working.txt"),
        "claude",
        &config,
    )
    .await;
    open_agent(
        &w,
        "cp",
        "/",
        &fixture("claude-permission.txt"),
        "claude",
        &config,
    )
    .await;
    open_agent(
        &w,
        "ci",
        "/",
        &fixture("claude-idle.txt"),
        "claude",
        &config,
    )
    .await;
    open_agent(
        &w,
        "xw",
        "/",
        &fixture("codex-working.txt"),
        "codex",
        &config,
    )
    .await;
    open_agent(
        &w,
        "xp",
        "/",
        &fixture("codex-permission.txt"),
        "codex",
        &config,
    )
    .await;
    open_agent(&w, "xi", "/", &fixture("codex-idle.txt"), "codex", &config).await;

    let page = eventually("six agents in their states", &w, |page| {
        let states: Vec<(&str, ObservedState)> = [
            ("Claude Code · cw:", ObservedState::Running),
            ("Claude Code · cp:", ObservedState::Waiting),
            ("Claude Code · ci:", ObservedState::Completed),
            ("Codex · xw:", ObservedState::Running),
            ("Codex · xp:", ObservedState::Waiting),
            ("Codex · xi:", ObservedState::Completed),
        ]
        .into();
        states
            .iter()
            .all(|(name, state)| named(page, name).is_some_and(|a| a.observed_state == *state))
            .then(|| page.clone())
    })
    .await;

    for record in &page.activities {
        assert_eq!(record.kind, "terminal.agent");
        assert_eq!(record.provider, "tmux");
        assert_eq!(record.management, iii_activity::Management::Observed);
        assert_eq!(record.context.started_from.as_deref(), Some("terminal"));
        let process = record.process.as_ref().expect("the agent's process");
        assert_eq!(
            record.external_id,
            format!(
                "{}-{}-{}",
                record.attributes["pane"].as_str().unwrap(),
                process.pid,
                process.start_time
            )
        );
    }

    // The folder of the pane picks the project; a pane elsewhere has none.
    assert_eq!(
        named(&page, "Claude Code · cw:")
            .unwrap()
            .context
            .project_id
            .as_deref(),
        Some("project-1")
    );
    assert_eq!(
        named(&page, "Claude Code · cp:")
            .unwrap()
            .context
            .project_id,
        None
    );

    // Only the agents that wait have an item, and it opens their pane.
    assert_eq!(page.attention.len(), 2);
    for name in ["Claude Code · cp:", "Codex · xp:"] {
        let record = named(&page, name).unwrap();
        assert_eq!(record.reason.as_deref(), Some("waiting_in_terminal"));
        let item = item_of(&page, record).expect("an item for the waiting agent");
        assert_eq!(item.source, "tmux");
        assert_eq!(item.kind, "action_required");
        assert_eq!(item.actions.len(), 1);
        let open = item.actions[0].open.as_ref().expect("opens a page");
        assert_eq!(open.page_id, "tmux");
        assert_eq!(open.context["pane"], record.attributes["pane"]);
        assert!(
            !item.title.contains("rm -rf"),
            "the screen is never in the item"
        );
    }
    for name in [
        "Claude Code · cw:",
        "Claude Code · ci:",
        "Codex · xw:",
        "Codex · xi:",
    ] {
        assert!(item_of(&page, named(&page, name).unwrap()).is_none());
    }
}

#[tokio::test]
async fn the_session_file_of_claude_code_wins_over_a_quiet_screen() {
    if !installed("tmux", "-V")
        || !installed("bash", "--version")
        || !installed("sleep", "--version")
    {
        eprintln!("tmux, bash or sleep missing; skipping");
        return;
    }
    let scratch = Scratch::new();
    let config = scratch.0.join("claude-config");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    let w = world(Vec::new());
    open_agent(
        &w,
        "quiet",
        "/",
        &fixture("claude-idle.txt"),
        "claude",
        &config,
    )
    .await;

    let idle = eventually("the idle agent", &w, |page| {
        named(page, "Claude Code · quiet:")
            .filter(|a| a.observed_state == ObservedState::Completed)
            .cloned()
    })
    .await;
    let pid = idle.process.as_ref().unwrap().pid;

    // Claude Code records that it asks for the person; its screen says nothing.
    let file = config.join("sessions").join(format!("{pid}.json"));
    std::fs::write(
        &file,
        format!(
            r#"{{"pid":{pid},"sessionId":"s1","status":"waiting","waitingFor":"approve Bash"}}"#
        ),
    )
    .unwrap();
    let waiting = eventually("the session file to ask for the person", &w, |page| {
        let record = named(page, "Claude Code · quiet:")?;
        (record.observed_state == ObservedState::Waiting)
            .then(|| (record.clone(), item_of(page, record).cloned()))
    })
    .await;
    assert_eq!(
        waiting.0.external_id, idle.external_id,
        "same process, same activity"
    );
    assert!(waiting.1.is_some(), "the item opens");

    // The file says idle again: the item closes.
    std::fs::write(
        &file,
        format!(r#"{{"pid":{pid},"sessionId":"s1","status":"idle"}}"#),
    )
    .unwrap();
    eventually("the item to close", &w, |page| {
        let record = named(page, "Claude Code · quiet:")?;
        (record.observed_state == ObservedState::Completed && page.attention.is_empty())
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_new_process_in_a_pane_is_another_activity_and_the_old_one_stops() {
    if !installed("tmux", "-V")
        || !installed("bash", "--version")
        || !installed("sleep", "--version")
    {
        eprintln!("tmux, bash or sleep missing; skipping");
        return;
    }
    let scratch = Scratch::new();
    let config = scratch.0.join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    let w = world(Vec::new());
    open_agent(
        &w,
        "gone",
        "/",
        &fixture("claude-permission.txt"),
        "claude",
        &config,
    )
    .await;
    let first = eventually("the agent", &w, |page| {
        named(page, "Claude Code · gone:").cloned()
    })
    .await;
    assert_eq!(first.observed_state, ObservedState::Waiting);

    // The agent ends: its session goes with it.
    let status = std::process::Command::new("tmux")
        .args(["-L", &w._server.socket, "kill-session", "-t", "gone"])
        .env_remove("TMUX")
        .status()
        .unwrap();
    assert!(status.success());
    let stopped = eventually("the agent to stop", &w, |page| {
        page.activities
            .iter()
            .find(|a| {
                a.external_id == first.external_id && a.observed_state == ObservedState::Stopped
            })
            .cloned()
    })
    .await;
    assert!(stopped.finished_at.is_some());
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    assert!(page.attention.is_empty(), "the item closes with the agent");

    // Another agent in a new pane is another activity, never the old one.
    open_agent(
        &w,
        "again",
        "/",
        &fixture("claude-permission.txt"),
        "claude",
        &config,
    )
    .await;
    let second = eventually("the new agent", &w, |page| {
        named(page, "Claude Code · again:").cloned()
    })
    .await;
    assert_ne!(second.external_id, first.external_id);
}
