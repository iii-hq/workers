//! The `terminal.agent` provider against a real tmux on a private socket:
//! an agent in a pane in each of its three states (screen fixtures of Claude
//! Code and Codex, and Claude Code's session file), the identity of its
//! process, the project of its folder and the "needs you" item. Skips when
//! tmux, bash or sleep are missing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_activity::{
    ActivityRecord, AttentionRecord, Authority, CommandRequest, CommandStatus, MessageRequest,
    ObservedState, RespondRequest, SnapshotPage, SnapshotRequest,
};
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
    server: Server,
    ctx: Ctx,
    provider: Arc<Provider>,
}

impl World {
    /// Another run of the worker on the same tmux: nothing of this one is in its memory.
    fn start_again(&mut self) {
        (self.ctx, self.provider) = worker_on(&self.server.socket, Vec::new(), "tmux");
    }
}

fn world(projects: Vec<ProjectFolders>) -> World {
    world_with(projects, "tmux")
}

fn world_with(projects: Vec<ProjectFolders>, tmux_binary: &str) -> World {
    let socket = format!("iii-tmux-test-{}", uuid::Uuid::new_v4().simple());
    let (ctx, provider) = worker_on(&socket, projects, tmux_binary);
    World {
        server: Server { socket },
        ctx,
        provider,
    }
}

fn worker_on(
    socket: &str,
    projects: Vec<ProjectFolders>,
    tmux_binary: &str,
) -> (Ctx, Arc<Provider>) {
    let config = WorkerConfig {
        socket_name: Some(socket.to_owned()),
        busy_window_ms: 250,
        tmux_binary: tmux_binary.to_owned(),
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
    let ctx = Ctx {
        collector,
        monitor,
        transcripts: Default::default(),
        projects: Default::default(),
        codex_homes: Default::default(),
    };
    (ctx, provider)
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
            ..Default::default()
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
            ("Claude Code · ci:", ObservedState::Running),
            ("Codex · xw:", ObservedState::Running),
            ("Codex · xp:", ObservedState::Waiting),
            ("Codex · xi:", ObservedState::Running),
        ]
        .into();
        states
            .iter()
            .all(|(name, state)| named(page, name).is_some_and(|a| a.observed_state == *state))
            .then(|| page.clone())
    })
    .await;

    // Agents of other work on this machine show too, outside tmux.
    for record in page
        .activities
        .iter()
        .filter(|record| record.attributes.contains_key("pane"))
    {
        assert_eq!(record.kind, "terminal.agent");
        assert_eq!(record.provider, "tmux");
        assert_eq!(record.management, iii_activity::Management::Managed);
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

    // An idle agent still runs, at its prompt: it is not finished.
    for name in ["Claude Code · ci:", "Codex · xi:"] {
        let record = named(&page, name).unwrap();
        assert_eq!(record.reason.as_deref(), Some("idle"), "{name}");
        assert_eq!(record.finished_at, None, "{name}");
    }

    // Only the agents that wait have an item, and it opens their pane.
    assert_eq!(page.attention.len(), 2);
    for name in ["Claude Code · cp:", "Codex · xp:"] {
        let record = named(&page, name).unwrap();
        assert_eq!(record.reason.as_deref(), Some("waiting_in_terminal"));
        let item = item_of(&page, record).expect("an item for the waiting agent");
        assert_eq!(item.source, "tmux");
        assert_eq!(item.kind, "action_required");
        let ids: Vec<&str> = item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny", "answer", "open_pane"]);
        let open = item
            .actions
            .iter()
            .find(|a| a.id == "open_pane")
            .and_then(|a| a.open.as_ref())
            .expect("opens a page");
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
            .filter(|a| {
                a.observed_state == ObservedState::Running && a.reason.as_deref() == Some("idle")
            })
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
        (record.observed_state == ObservedState::Running
            && record.reason.as_deref() == Some("idle")
            && page.attention.is_empty())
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
        .args(["-L", &w.server.socket, "kill-session", "-t", "gone"])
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

// --- control through tmux ------------------------------------------------------

/// A pane whose "agent" (a process named `agent`) shows `screen` and then runs
/// `script` with `$OUT` set: what it reads from the keyboard ends up in `out`.
async fn open_scripted(
    w: &World,
    name: &str,
    screen: &Path,
    agent: &str,
    script: &str,
    out: &Path,
) {
    let body = out.with_extension("sh");
    std::fs::write(&body, script).unwrap();
    let command = format!(
        "env OUT={out} SCREEN={screen} bash -c 'cat \"$SCREEN\"; exec -a {agent} bash {body}'",
        out = out.display(),
        screen = screen.display(),
        body = body.display(),
    );
    sessions::create(
        &w.ctx,
        sessions::CreateSessionInput {
            name: Some(name.into()),
            cwd: Some("/".into()),
            command: Some(command),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

fn respond_request(
    item: &AttentionRecord,
    record: &ActivityRecord,
    action: &str,
    input: Option<&str>,
) -> RespondRequest {
    RespondRequest {
        attention_id: item.id.clone(),
        activity_id: Some(record.id.clone()),
        external_id: Some(record.external_id.clone()),
        action_id: action.into(),
        input: input.map(|text| serde_json::Value::String(text.into())),
        by: Authority::local_user(),
    }
}

fn stop_request(record: &ActivityRecord, action: &str) -> CommandRequest {
    CommandRequest {
        command_id: "c1".into(),
        activity_id: record.id.clone(),
        external_id: record.external_id.clone(),
        kind: "terminal.agent".into(),
        action: action.into(),
        args: serde_json::Value::Null,
        keep_external_ids: Vec::new(),
        lease_id: None,
        authority: Authority::local_user(),
    }
}

async fn read_out(out: &Path, what: &str) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(bytes) = std::fs::read(out)
            && !bytes.is_empty()
        {
            return bytes;
        }
        assert!(Instant::now() < deadline, "nothing typed: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn tools() -> bool {
    installed("tmux", "-V") && installed("bash", "--version") && installed("sleep", "--version")
}

/// The waiting agent `name` (a Claude Code showing its permission prompt that
/// writes the first key it receives to `out`), and its item.
async fn waiting_agent(
    w: &World,
    name: &str,
    out: &Path,
    script: &str,
) -> (ActivityRecord, AttentionRecord) {
    open_scripted(
        w,
        name,
        &fixture("claude-permission.txt"),
        "claude",
        script,
        out,
    )
    .await;
    let label = format!("Claude Code · {name}:");
    eventually("the waiting agent and its item", w, |page| {
        let record = named(page, &label).filter(|a| a.observed_state == ObservedState::Waiting)?;
        Some((record.clone(), item_of(page, record)?.clone()))
    })
    .await
}

#[tokio::test]
async fn approve_and_deny_type_the_keys_the_prompt_expects() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let one_key = r#"read -rsn1 k; printf %s "$k" > $OUT; sleep 120"#;

    let yes_out = scratch.0.join("yes");
    let (record, item) = waiting_agent(&w, "yes", &yes_out, one_key).await;
    let answer = w
        .provider
        .respond(respond_request(&item, &record, "approve", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    assert_eq!(read_out(&yes_out, "approve").await, b"1");

    // "No, and tell Claude ..." opens a feedback field: deny is Escape.
    let no_out = scratch.0.join("no");
    let (record, item) = waiting_agent(&w, "no", &no_out, one_key).await;
    let answer = w
        .provider
        .respond(respond_request(&item, &record, "deny", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    assert_eq!(read_out(&no_out, "deny").await, b"\x1b");
}

/// An agent that waits, goes idle at its prompt, then waits again (a Claude
/// Code that asks for a second permission) opens a second item, under its own
/// id: the control plane never reopens an item that closed.
#[tokio::test]
async fn an_agent_that_waits_again_after_idling_opens_a_new_item() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let out = scratch.0.join("again");
    let script = format!(
        r#"read -rsn1 k; printf %s "$k" > $OUT; clear; cat {idle}; read -rsn1 k; clear; cat "$SCREEN"; sleep 120"#,
        idle = fixture("claude-idle.txt").display(),
    );
    let (record, first) = waiting_agent(&w, "again", &out, &script).await;
    let answer = w
        .provider
        .respond(respond_request(&first, &record, "approve", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    eventually("the agent idle at its prompt, with no item", &w, |page| {
        let now = named(page, "Claude Code · again:")?;
        (now.observed_state == ObservedState::Running
            && now.reason.as_deref() == Some("idle")
            && item_of(page, now).is_none())
        .then_some(())
    })
    .await;
    // A message (any key) makes it ask again.
    let typed = w
        .provider
        .message(MessageRequest {
            external_id: record.external_id.clone(),
            message_id: "m-again".into(),
            text: "go".into(),
            by: Authority::local_user(),
        })
        .await;
    assert_eq!(typed.status, CommandStatus::Completed, "{typed:?}");
    let second = eventually("a new item for the second wait", &w, |page| {
        let now = named(page, "Claude Code · again:")?;
        item_of(page, now).cloned()
    })
    .await;
    assert_ne!(second.id, first.id, "each wait is its own item");
    assert!(second.created_at > first.created_at);
    assert_eq!(
        provider::agent_of(&second.id),
        Some(record.external_id.as_str())
    );
}

/// D-59: every start of the worker raised the same wait as another item.
#[tokio::test]
async fn a_worker_that_starts_again_raises_the_same_item_with_the_time_of_the_first() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let mut w = world(Vec::new());
    let script = format!(
        r#"read -rsn1 k; printf %s "$k" > $OUT; clear; cat {idle}; read -rsn1 k; clear; cat "$SCREEN"; sleep 120"#,
        idle = fixture("claude-idle.txt").display(),
    );
    let (record, first) = waiting_agent(&w, "same", &scratch.0.join("same"), &script).await;
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        w.start_again();
        let page = w.provider.snapshot(SnapshotRequest::default()).await;
        let again = item_of(&page, &record).expect("it still waits");
        assert_eq!(again.id, first.id);
        assert_eq!(again.created_at, first.created_at);
    }
    // Answered, and asking again: that is another wait, for this worker and the next.
    let answer = w
        .provider
        .respond(respond_request(&first, &record, "approve", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    eventually("the agent idle at its prompt, with no item", &w, |page| {
        item_of(page, &record).is_none().then_some(())
    })
    .await;
    let typed = w
        .provider
        .message(MessageRequest {
            external_id: record.external_id.clone(),
            message_id: "m-same".into(),
            text: "go".into(),
            by: Authority::local_user(),
        })
        .await;
    assert_eq!(typed.status, CommandStatus::Completed, "{typed:?}");
    let second = eventually("a new item for the second wait", &w, |page| {
        item_of(page, &record).cloned()
    })
    .await;
    assert_ne!(second.id, first.id);
    w.start_again();
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    assert_eq!(item_of(&page, &record).map(|i| &i.id), Some(&second.id));
}

/// A look tmux does not answer finds no pane; the agents in them are not gone for that.
#[tokio::test]
async fn a_look_tmux_did_not_answer_closes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let busy = scratch.0.join("busy");
    let binary = scratch.0.join("tmux");
    let script = format!(
        "#!/bin/sh\nif [ -e '{}' ] && [ \"$1\" != -V ]; then echo busy >&2; exit 1; fi\nexec tmux \"$@\"\n",
        busy.display()
    );
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let w = world_with(Vec::new(), binary.to_str().unwrap());
    let (record, first) = waiting_agent(&w, "busy", &scratch.0.join("out"), "sleep 120").await;
    std::fs::write(&busy, "").unwrap();
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    assert_eq!(item_of(&page, &record).map(|i| &i.id), Some(&first.id));
    std::fs::remove_file(&busy).unwrap();
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    let after = named(&page, "Claude Code · busy:").expect("the agent");
    assert_eq!(after.observed_state, ObservedState::Waiting);
    assert_eq!(item_of(&page, &record).map(|i| &i.id), Some(&first.id));
}

#[tokio::test]
async fn an_answer_is_an_option_number_or_the_text_and_enter() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());

    let number_out = scratch.0.join("number");
    let (record, item) = waiting_agent(
        &w,
        "number",
        &number_out,
        r#"read -rsn1 k; printf %s "$k" > $OUT; sleep 120"#,
    )
    .await;
    let answer = w
        .provider
        .respond(respond_request(&item, &record, "answer", Some("2")))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    assert_eq!(read_out(&number_out, "option number").await, b"2");

    let text_out = scratch.0.join("text");
    let (record, item) = waiting_agent(
        &w,
        "text",
        &text_out,
        r#"read -r line; printf %s "$line" > $OUT; sleep 120"#,
    )
    .await;
    let empty = w
        .provider
        .respond(respond_request(&item, &record, "answer", Some("  ")))
        .await;
    assert_eq!(empty.status, CommandStatus::Refused);
    assert_eq!(empty.reason.as_deref(), Some("invalid_input"));
    let answer = w
        .provider
        .respond(respond_request(
            &item,
            &record,
            "answer",
            Some("use the staging database"),
        ))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    assert_eq!(
        read_out(&text_out, "typed text").await,
        b"use the staging database"
    );
}

#[tokio::test]
async fn a_response_only_reaches_the_pane_that_waits() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let one_key = r#"read -rsn1 k; printf %s "$k" > $OUT; sleep 120"#;
    let target_out = scratch.0.join("target");
    let other_out = scratch.0.join("other");
    let (record, item) = waiting_agent(&w, "target", &target_out, one_key).await;
    let _other = waiting_agent(&w, "other", &other_out, one_key).await;

    let unknown = RespondRequest {
        external_id: Some("%99-1-1".into()),
        ..respond_request(&item, &record, "approve", None)
    };
    let refused = w.provider.respond(unknown).await;
    assert_eq!(refused.status, CommandStatus::Refused);
    assert_eq!(refused.reason.as_deref(), Some("unknown_activity"));
    let open = w
        .provider
        .respond(respond_request(&item, &record, "open_pane", None))
        .await;
    assert_eq!(open.reason.as_deref(), Some("action_not_allowed"));

    let answer = w
        .provider
        .respond(respond_request(&item, &record, "approve", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Completed);
    read_out(&target_out, "the target pane").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!other_out.exists(), "the other agent's pane got nothing");
}

#[tokio::test]
async fn an_agent_that_does_not_wait_is_not_answered() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let out = scratch.0.join("idle");
    open_scripted(
        &w,
        "idle",
        &fixture("claude-idle.txt"),
        "claude",
        r#"read -rsn1 k; printf %s "$k" > $OUT; sleep 120"#,
        &out,
    )
    .await;
    let record = eventually("the idle agent", &w, |page| {
        named(page, "Claude Code · idle:").cloned()
    })
    .await;
    let item = waiting_item_for(&record);
    let answer = w
        .provider
        .respond(respond_request(&item, &record, "approve", None))
        .await;
    assert_eq!(answer.status, CommandStatus::Refused);
    assert_eq!(answer.reason.as_deref(), Some("not_waiting"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!out.exists());
}

fn waiting_item_for(record: &ActivityRecord) -> AttentionRecord {
    let mut seen_item = provider::attention_of(
        record,
        &provider::Seen {
            pane_id: record.attributes["pane"].as_str().unwrap().into(),
            position: String::new(),
            cwd: String::new(),
            agent_id: "claude".into(),
            label: "Claude Code".into(),
            title: None,
            pid: 0,
            start_time: 0,
            state: tmux::model::AgentState::Waiting,
            since_ms: 0,
            outside: None,
        },
        0,
    );
    seen_item.id = format!("tmux:waiting:{}", record.external_id);
    seen_item
}

#[tokio::test]
async fn a_message_is_typed_with_enter_once_per_id() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let out = scratch.0.join("messages");
    open_scripted(
        &w,
        "chat",
        &fixture("claude-idle.txt"),
        "claude",
        r#"while read -r line; do printf '%s\n' "$line" >> $OUT; done"#,
        &out,
    )
    .await;
    let record = eventually("the agent", &w, |page| {
        named(page, "Claude Code · chat:").cloned()
    })
    .await;
    let send = |id: &str, text: &str| MessageRequest {
        external_id: record.external_id.clone(),
        message_id: id.into(),
        text: text.into(),
        by: Authority::local_user(),
    };
    let first = w.provider.message(send("m1", "run the tests")).await;
    assert_eq!(first.status, CommandStatus::Completed, "{first:?}");
    assert_eq!(read_out(&out, "message").await, b"run the tests\n");
    // The same id again types nothing; another id does.
    let again = w.provider.message(send("m1", "run the tests")).await;
    assert_eq!(again.status, CommandStatus::Completed);
    let second = w.provider.message(send("m2", "and then lint")).await;
    assert_eq!(second.status, CommandStatus::Completed);
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read(&out).unwrap_or_default() != b"run the tests\nand then lint\n" {
        assert!(
            Instant::now() < deadline,
            "got {:?}",
            std::fs::read_to_string(&out)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let empty = w.provider.message(send("m3", "   ")).await;
    assert_eq!(empty.reason.as_deref(), Some("invalid_input"));
    let unknown = w
        .provider
        .message(MessageRequest {
            external_id: "%99-1-1".into(),
            ..send("m4", "hi")
        })
        .await;
    assert_eq!(unknown.reason.as_deref(), Some("unknown_activity"));
}

#[tokio::test]
async fn stop_interrupts_and_says_so_when_the_agent_settles() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let out = scratch.0.join("stop");
    // Works until it gets Escape, then shows its idle screen.
    let script = format!(
        r#"read -rsn1 k; printf %s "$k" > $OUT; printf "\\033c"; cat {}; sleep 120"#,
        fixture("claude-idle.txt").display()
    );
    open_scripted(
        &w,
        "work",
        &fixture("claude-working.txt"),
        "claude",
        &script,
        &out,
    )
    .await;
    let record = eventually("the working agent", &w, |page| {
        named(page, "Claude Code · work:")
            .filter(|a| a.observed_state == ObservedState::Running)
            .cloned()
    })
    .await;
    let answer = w.provider.command(stop_request(&record, "stop")).await;
    assert_eq!(answer.status, CommandStatus::Completed, "{answer:?}");
    assert_eq!(answer.reason.as_deref(), Some("interrupted"));
    assert!(answer.message.unwrap().contains("Escape"));
    assert_eq!(read_out(&out, "interrupt").await, b"\x1b");
    // The pane is still there: only the turn stopped.
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    assert!(
        named(&page, "Claude Code · work:")
            .is_some_and(|a| a.observed_state != ObservedState::Stopped)
    );
    let other = w.provider.command(stop_request(&record, "pause")).await;
    assert_eq!(other.reason.as_deref(), Some("unsupported_action"));
}

#[tokio::test]
async fn stop_closes_the_pane_when_the_agent_keeps_running_or_is_idle() {
    if !tools() {
        return;
    }
    let scratch = Scratch::new();
    let w = world(Vec::new());
    let ignore = r#"trap '' INT; sleep 120"#;
    open_scripted(
        &w,
        "stuck",
        &fixture("claude-working.txt"),
        "claude",
        ignore,
        &scratch.0.join("a"),
    )
    .await;
    open_scripted(
        &w,
        "quiet",
        &fixture("claude-idle.txt"),
        "claude",
        ignore,
        &scratch.0.join("b"),
    )
    .await;
    let stuck = eventually("the stuck agent", &w, |page| {
        named(page, "Claude Code · stuck:")
            .filter(|a| a.observed_state == ObservedState::Running)
            .cloned()
    })
    .await;
    let quiet = eventually("the idle agent", &w, |page| {
        named(page, "Claude Code · quiet:")
            .filter(|a| {
                a.observed_state == ObservedState::Running && a.reason.as_deref() == Some("idle")
            })
            .cloned()
    })
    .await;

    let answer = w.provider.command(stop_request(&stuck, "stop")).await;
    assert_eq!(answer.reason.as_deref(), Some("pane_closed"), "{answer:?}");
    assert!(answer.message.unwrap().contains("kept running"));
    let answer = w.provider.command(stop_request(&quiet, "stop")).await;
    assert_eq!(answer.reason.as_deref(), Some("pane_closed"), "{answer:?}");
    assert!(answer.message.unwrap().contains("idle"));

    for record in [&stuck, &quiet] {
        eventually("the closed pane to be stopped", &w, |page| {
            page.activities
                .iter()
                .find(|a| a.external_id == record.external_id)
                .filter(|a| a.observed_state == ObservedState::Stopped)
                .map(|_| ())
        })
        .await;
        let again = w.provider.command(stop_request(record, "stop")).await;
        assert_eq!(again.status, CommandStatus::Refused);
    }
}

#[tokio::test]
async fn an_agent_outside_tmux_is_observed_with_its_folder_and_ends_with_its_process() {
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
    // A process named `claude` that no pane holds, with the session file
    // Claude Code writes for itself.
    let mut child = std::process::Command::new("bash")
        .args(["-c", "exec -a claude sleep 120"])
        .env("CLAUDE_CONFIG_DIR", &config)
        .current_dir("/")
        .spawn()
        .unwrap();
    let session = format!(
        r#"{{"pid":{pid},"sessionId":"s-live","cwd":"{cwd}","status":"waiting","waitingFor":"permission prompt"}}"#,
        pid = child.id(),
        cwd = work.join("src").display(),
    );
    std::fs::write(
        config.join("sessions").join(format!("{}.json", child.id())),
        session,
    )
    .unwrap();

    let record = eventually("the agent outside tmux", &w, |page| {
        page.activities
            .iter()
            .find(|a| a.process.as_ref().is_some_and(|p| p.pid == child.id()))
            .cloned()
    })
    .await;
    assert_eq!(record.kind, "terminal.agent");
    assert_eq!(record.management, iii_activity::Management::Observed);
    assert_eq!(record.capabilities, ["inspect", "stop"].map(str::to_owned));
    assert_eq!(record.observed_state, ObservedState::Waiting);
    assert_eq!(record.name, "Claude Code · src");
    assert_eq!(record.attributes["where"], "outside");
    assert_eq!(record.attributes["agent"], "claude");
    assert_eq!(record.context.project_id.as_deref(), Some("project-1"));
    // Nobody answers it from here: no "needs you" item.
    let page = w.provider.snapshot(SnapshotRequest::default()).await;
    assert!(
        page.attention
            .iter()
            .all(|item| { item.activity_id.as_deref() != Some(record.id.as_str()) })
    );
    // It is not a pane: no typing, and stopping goes through its process.
    let answer = w.provider.command(stop_request(&record, "stop")).await;
    assert_eq!(answer.status, CommandStatus::Refused);
    let answer = w.provider.command(stop_request(&record, "open")).await;
    assert_eq!(answer.status, CommandStatus::Refused);
    assert_eq!(answer.reason.as_deref(), Some("not_openable"));

    child.kill().unwrap();
    child.wait().unwrap();
    let stopped = eventually("the agent outside tmux to end", &w, |page| {
        page.activities
            .iter()
            .find(|a| a.external_id == record.external_id)
            .filter(|a| a.observed_state == ObservedState::Stopped)
            .cloned()
    })
    .await;
    assert!(stopped.finished_at.is_some());
}
