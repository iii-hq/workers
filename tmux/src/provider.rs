//! The activity provider of the local control plane (`tmux::activities::*`).
//!
//! An agent (Claude Code, Codex, opencode) open in a tmux pane is a
//! `terminal.agent` activity, `managed` so the control plane's gateway routes
//! `stop` and `message` here. While the control plane observes
//! `tmux::activities::on-changed`, a slow loop looks at the panes every
//! `activity_poll_interval_ms` and publishes what changed; while an agent
//! waits for the person, an attention item offers **Approve**, **Deny**, an
//! **Answer** (text) and **Open pane** (which the Console handles by opening
//! this worker's page on that pane).
//!
//! Control goes through tmux and touches the pane of that agent only
//! ([`crate::keys`] chooses the keys from what the screen shows):
//! `respond` types the option or the text into the prompt, `message` types
//! the text and presses Enter, `command stop` sends the agent's interrupt and,
//! if the agent keeps running, closes the pane.
//!
//! Claude Code and Codex running outside tmux ([`crate::outside`]) are
//! `terminal.agent` activities too, with `where: "outside"`, `observed` and
//! only `inspect` and `stop`: nothing is typed into them, and the control
//! plane stops them by their process. A Claude Code background session also
//! has `open`: its command answers with the argv of
//! `claude::terminal::describe`, which the Console hands to `shell::pty::open`.
//!
//! The records hold only safe parts: the agent's label, the tmux position
//! (`session:window.pane`), the agent's id and the pane id. Never the screen,
//! the title of the pane or the command line.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_activity::{
    ActivityRecord, AttentionAction, AttentionInput, AttentionOpen, AttentionRecord,
    AttentionSeverity, AttentionState, CommandRequest, CommandResponse, CommandStatus, Handlers,
    InspectRequest, InspectResponse, KindManifest, Management, MessageRequest, MessageResponse,
    ObservedState, ProcessIdentity, ProviderManifest, ProviderRuntime, RespondRequest,
    RespondResponse, SnapshotPage, SnapshotRequest,
};
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::agents::{AgentSet, classify};
use crate::collector::Collector;
use crate::keys::{self, Press};
use crate::model::{AgentState, Overview};
use crate::outside::OutsideAgent;
use crate::tmux_cli::Tmux;

pub const PROVIDER_ID: &str = "tmux";
pub const KIND: &str = "terminal.agent";
pub const ON_CHANGED_FN: &str = "tmux::activities::on-changed";
/// The page the "Open pane" action opens.
pub const PAGE_ID: &str = "tmux";
pub const ACTION_OPEN_PANE: &str = "open_pane";
pub const ACTION_APPROVE: &str = "approve";
pub const ACTION_DENY: &str = "deny";
pub const ACTION_ANSWER: &str = "answer";
/// What a terminal agent can do for the person.
pub const CAPABILITIES: [&str; 4] = ["inspect", "open", "message", "stop"];
/// What an agent outside tmux can do: be looked at and be stopped.
pub const OUTSIDE_CAPABILITIES: [&str; 2] = ["inspect", "stop"];
/// Where Claude Code lists its sessions and describes how to open one.
const AGENTS_LIST_FN: &str = "claude::agents::list";
const DESCRIBE_FN: &str = "claude::terminal::describe";
const AGENTS_LIST_TIMEOUT_MS: u64 = 2_000;
/// `describe` may install the plugin in the folder first.
const DESCRIBE_TIMEOUT_MS: u64 = 15_000;
pub const ACTION_OPEN: &str = "open";
/// What the detail of a row says when nothing can open it.
pub const ANOTHER_TERMINAL: &str = "Running in another terminal";
/// How long `stop` waits for the agent to settle after the interrupt.
const STOP_WAIT: Duration = Duration::from_millis(3_000);
const STOP_POLL: Duration = Duration::from_millis(300);
/// Pause between typed text and the Enter that follows it: a terminal UI
/// that reads both at once takes the Enter for part of a paste.
const BEFORE_ENTER: Duration = Duration::from_millis(120);
/// Message ids remembered, so a repeat types nothing new.
const MESSAGE_IDS_KEPT: usize = 512;
pub const REASON_WAITING: &str = "waiting_in_terminal";
/// An agent at its prompt between two turns: its process lives, it takes the
/// next message, and nobody has to answer anything.
pub const REASON_IDLE: &str = "idle";
const PROJECTS_LIST_FN: &str = "harness::projects::list";
const PROJECTS_TIMEOUT_MS: u64 = 1_000;
/// A stopped agent stays in the snapshot this long, so a control plane that
/// restarts still learns that it ended.
const STOPPED_KEPT_MS: i64 = 60 * 60 * 1000;

/// One agent seen in a pane, with the identity of its process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub pane_id: String,
    /// `session:window.pane`.
    pub position: String,
    pub cwd: String,
    /// Matcher id (`claude`).
    pub agent_id: String,
    /// Display name (`Claude Code`).
    pub label: String,
    /// The session title the agent set on its pane; `None` for tmux's
    /// default (the host name) or the agent's own name. Local only.
    pub title: Option<String>,
    pub pid: u32,
    pub start_time: u64,
    pub state: AgentState,
    pub since_ms: u64,
    /// Set for an agent running outside tmux, which has no pane.
    pub outside: Option<OutsideSeen>,
}

/// What is known of an agent outside tmux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideSeen {
    pub cwd: Option<String>,
    /// Claude Code's session id.
    pub session_id: Option<String>,
    /// A Claude Code background session, which can be opened.
    pub background: bool,
}

impl Seen {
    /// `<pane_id>-<pid>-<start_time>`: tmux reuses a pane id, so the agent's
    /// process is part of the identity. Outside tmux: `outside-<pid>-<start_time>`.
    pub fn external_id(&self) -> String {
        if self.outside.is_some() {
            return format!("outside-{}-{}", self.pid, self.start_time);
        }
        format!("{}-{}-{}", self.pane_id, self.pid, self.start_time)
    }
}

/// The agents outside tmux, with their process identity; one whose process
/// cannot be read is left out, as in [`seen_in`]. `background` holds the
/// Claude Code session ids that run in the background.
pub fn seen_outside(
    found: &[OutsideAgent],
    background: &HashSet<String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
) -> Vec<Seen> {
    found
        .iter()
        .filter_map(|agent| {
            let start_time = start_time_of(agent.pid)?;
            Some(Seen {
                pane_id: String::new(),
                position: String::new(),
                cwd: agent.cwd.clone().unwrap_or_default(),
                agent_id: agent.agent_id.clone(),
                label: agent.label.clone(),
                title: None,
                pid: agent.pid,
                start_time,
                state: agent.state,
                since_ms: 0,
                outside: Some(OutsideSeen {
                    cwd: agent.cwd.clone(),
                    background: agent
                        .session_id
                        .as_ref()
                        .is_some_and(|id| agent.agent_id == "claude" && background.contains(id)),
                    session_id: agent.session_id.clone(),
                }),
            })
        })
        .collect()
}

/// The Claude Code session ids `claude::agents::list` says run in the
/// background: a live row of kind `background`, by its id and its Claude
/// Code session id (the rows carry no pid).
pub fn background_sessions(list: &Value) -> HashSet<String> {
    let rows = list.get("agents").and_then(Value::as_array);
    rows.into_iter()
        .flatten()
        .filter(|row| {
            row.get("kind").and_then(Value::as_str) == Some("background")
                && row.get("alive").and_then(Value::as_bool) == Some(true)
        })
        .flat_map(|row| {
            ["id", "claude_session_id"]
                .into_iter()
                .filter_map(|key| row.get(key).and_then(Value::as_str))
        })
        .map(str::to_owned)
        .collect()
}

/// The answer of `open`: what `claude::terminal::describe` said (program,
/// args, cwd, env), as the text of `message`, for the Console to pass to
/// `shell::pty::open`.
pub fn open_answer(described: Result<Value, String>) -> CommandResponse {
    match described {
        Ok(argv) => CommandResponse {
            status: CommandStatus::Completed,
            reason: None,
            message: Some(argv.to_string()),
        },
        Err(error) => CommandResponse::failed("describe_failed", &error),
    }
}

/// Every pane of the overview that runs an agent. `start_time` of an agent's
/// process comes from `start_time_of` (seconds since the epoch); an agent
/// whose process cannot be read is left out: its identity would be a guess.
pub fn seen_in(overview: &Overview, start_time_of: impl Fn(u32) -> Option<u64>) -> Vec<Seen> {
    let mut out = Vec::new();
    for session in &overview.sessions.sessions {
        for window in &session.windows {
            for pane in &window.panes {
                let Some(agent) = pane.agent.as_ref().filter(|_| !pane.dead) else {
                    continue;
                };
                let Some(start_time) = start_time_of(agent.pid) else {
                    continue;
                };
                out.push(Seen {
                    pane_id: pane.id.clone(),
                    position: format!("{}:{}.{}", session.name, window.index, pane.index),
                    cwd: pane.cwd.clone(),
                    agent_id: agent.id.clone(),
                    label: agent.label.clone(),
                    title: agent.title.clone(),
                    pid: agent.pid,
                    start_time,
                    state: agent.state,
                    since_ms: agent.since_ms,
                    outside: None,
                });
            }
        }
    }
    out
}

/// A project of the harness, reduced to what the match needs.
#[derive(Debug, Clone, Deserialize)]
pub struct ProjectFolders {
    pub id: String,
    #[serde(default)]
    pub folders: Vec<String>,
}

fn within(cwd: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    if folder.is_empty() {
        return false;
    }
    cwd == folder
        || cwd
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The project whose folders contain `cwd`: exactly one, else none (a pane
/// in two projects, or in none, belongs to no project).
pub fn project_of<'a>(projects: &'a [ProjectFolders], cwd: &str) -> Option<&'a str> {
    let cwd = cwd.trim_end_matches('/');
    let mut matching = projects
        .iter()
        .filter(|project| project.folders.iter().any(|folder| within(cwd, folder)));
    let first = matching.next()?;
    matching.next().is_none().then_some(first.id.as_str())
}

/// The observed state and reason of an agent's state. An idle agent still
/// runs: it ends (`stopped`) only when its pane or process does.
pub fn state_of(state: AgentState) -> (ObservedState, Option<&'static str>) {
    match state {
        AgentState::Working => (ObservedState::Running, None),
        AgentState::Waiting => (ObservedState::Waiting, Some(REASON_WAITING)),
        AgentState::Idle => (ObservedState::Running, Some(REASON_IDLE)),
    }
}

/// `<label> · <pane title>`, else `<label> · <session:window.pane>`. Local only.
fn name_of(seen: &Seen) -> String {
    if let Some(outside) = &seen.outside {
        let folder = outside
            .cwd
            .as_deref()
            .and_then(|cwd| cwd.trim_end_matches('/').rsplit('/').next())
            .filter(|name| !name.is_empty());
        return format!("{} · {}", seen.label, folder.unwrap_or("another terminal"));
    }
    let what = seen.title.as_deref().unwrap_or(&seen.position);
    format!("{} · {}", seen.label, what)
}

/// The record of an agent, as it is now. `created_at` is kept by the caller
/// for an agent already known.
pub fn record_of(
    namespace: &str,
    seen: &Seen,
    project_id: Option<&str>,
    now: i64,
) -> ActivityRecord {
    let mut record = ActivityRecord::new(
        namespace,
        PROVIDER_ID,
        KIND,
        &seen.external_id(),
        name_of(seen),
    );
    record.label = "Terminal agent".into();
    record.management = if seen.outside.is_some() {
        Management::Observed
    } else {
        Management::Managed
    };
    let (state, reason) = state_of(seen.state);
    record.observed_state = state;
    record.reason = reason.map(str::to_owned);
    record.capabilities = match &seen.outside {
        None => CAPABILITIES.map(str::to_owned).to_vec(),
        Some(outside) => {
            let mut capabilities = OUTSIDE_CAPABILITIES.map(str::to_owned).to_vec();
            if outside.background {
                capabilities.insert(1, "open".to_owned());
            }
            capabilities
        }
    };
    record.process = Some(ProcessIdentity {
        pid: seen.pid,
        start_time: seen.start_time,
        pgid: None,
    });
    record.context.project_id = project_id.map(str::to_owned);
    // A pane of tmux is a terminal of iii; an agent outside tmux was started
    // by nothing of iii, which the Console says as "Outside iii" (D-50).
    if seen.outside.is_none() {
        record.context.started_from = Some("terminal".into());
    }
    record.attributes = match &seen.outside {
        None => BTreeMap::from([
            ("agent".to_owned(), Value::String(seen.agent_id.clone())),
            ("pane".to_owned(), Value::String(seen.pane_id.clone())),
        ]),
        Some(outside) => {
            let mut attributes = BTreeMap::from([
                ("where".to_owned(), Value::String("outside".into())),
                ("agent".to_owned(), Value::String(seen.agent_id.clone())),
            ]);
            if let Some(cwd) = &outside.cwd {
                attributes.insert("cwd".to_owned(), Value::String(cwd.clone()));
            }
            attributes
        }
    };
    record.created_at = now;
    record.started_at = Some(now);
    record.last_seen_at = now;
    record
}

/// The id of the attention item of one wait of an agent: each wait has its
/// own, since the control plane never reopens an item that closed.
pub fn attention_id(external_id: &str, opened: i64) -> String {
    format!("tmux:waiting:{external_id}:{opened}")
}

/// The agent an attention id names (`tmux:waiting:<external id>[:<opened>]`).
pub fn agent_of(attention_id: &str) -> Option<&str> {
    let rest = attention_id.strip_prefix("tmux:waiting:")?;
    Some(rest.rsplit_once(':').map_or(rest, |(agent, _)| agent))
}

/// "Needs you": the agent waits in its pane since `opened`. The title carries
/// the agent's label and the tmux position only, never what the screen says.
pub fn attention_of(record: &ActivityRecord, seen: &Seen, opened: i64) -> AttentionRecord {
    let mut approve = AttentionAction::new(ACTION_APPROVE, "Approve");
    approve.style = Some("primary".into());
    let mut deny = AttentionAction::new(ACTION_DENY, "Deny");
    deny.style = Some("danger".into());
    let mut answer = AttentionAction::new(ACTION_ANSWER, "Answer");
    answer.input = Some(AttentionInput {
        kind: "text".into(),
        options: Vec::new(),
        multiple: false,
    });
    let mut open = AttentionAction::new(ACTION_OPEN_PANE, "Open pane");
    open.open = Some(AttentionOpen {
        page_id: PAGE_ID.into(),
        context: json!({ "pane": seen.pane_id }),
    });
    AttentionRecord {
        id: attention_id(&seen.external_id(), opened),
        activity_id: Some(record.id.clone()),
        project_id: record.context.project_id.clone(),
        source: PROVIDER_ID.into(),
        kind: "action_required".into(),
        severity: AttentionSeverity::Warning,
        title: format!("{} waits for you in {}", seen.label, seen.position),
        description: String::new(),
        subject: None,
        actions: vec![approve, deny, answer, open],
        state: AttentionState::Open,
        created_at: opened,
        resolved_at: None,
        resolved_by: None,
    }
}

/// The pane option that says since when the agent of a pane waits, as
/// `<external id>:<opened>`: a worker that starts again raises the same item,
/// with the time of the first.
const MARK_WAITS: &str = "@iii_waits_since";

/// What the provider remembers of an agent between two looks.
struct Tracked {
    record: ActivityRecord,
    seen: Seen,
    /// When the item "needs you" opened; `None` while none is open.
    attention: Option<i64>,
}

/// The part of a record that, when it changes, is worth an event.
fn same_content(a: &ActivityRecord, b: &ActivityRecord) -> bool {
    a.name == b.name
        && a.observed_state == b.observed_state
        && a.reason == b.reason
        && a.capabilities == b.capabilities
        && a.attributes == b.attributes
        && a.process == b.process
        && a.context == b.context
}

/// Where the projects of the harness come from.
pub type ProjectsSource =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Vec<ProjectFolders>> + Send>> + Send + Sync>;

/// The projects `harness::projects::list` answers; none when the harness is
/// not there or does not answer in time.
pub fn harness_projects(iii: IIIClient) -> ProjectsSource {
    Arc::new(move || {
        let iii = iii.clone();
        Box::pin(async move {
            let request = CallRequest {
                function_id: PROJECTS_LIST_FN.to_owned(),
                payload: json!({ "version": 2 }),
                action: None,
                timeout_ms: Some(PROJECTS_TIMEOUT_MS),
            };
            let Ok(answer) = iii.call(request).await else {
                return Vec::new();
            };
            answer
                .get("projects")
                .and_then(|projects| serde_json::from_value(projects.clone()).ok())
                .unwrap_or_default()
        })
    })
}

pub struct Provider {
    runtime: ProviderRuntime,
    projects: ProjectsSource,
    iii: IIIClient,
    collector: Arc<Collector>,
    namespace: String,
    /// Locked for a whole look at the panes and the events it emits, so
    /// events leave in the order the states were seen.
    tracked: Mutex<BTreeMap<String, Tracked>>,
    /// Ids of the messages already typed, oldest first.
    sent: std::sync::Mutex<VecDeque<String>>,
}

fn start_time_of(pid: u32) -> Option<u64> {
    ProcessIdentity::of(pid).map(|identity| identity.start_time)
}

impl Provider {
    /// One look at the panes: updates the memory, then emits what changed.
    pub async fn look(&self) {
        let mut tracked = self.tracked.lock().await;
        self.look_with(&mut tracked).await;
    }

    /// [`Self::look`] with the memory already locked, so two looks never
    /// apply what they saw out of order.
    async fn look_with(&self, tracked: &mut BTreeMap<String, Tracked>) {
        let overview = self.collector.overview().await;
        let tmux = &overview.sessions.tmux;
        if tmux.available && tmux.error.is_some() {
            // tmux did not answer this time: what was there is not gone.
            return;
        }
        let outside = self.collector.outside();
        let background = self.background(&outside).await;
        let seen = tokio::task::spawn_blocking(move || {
            let mut seen = seen_in(&overview, start_time_of);
            seen.extend(seen_outside(&outside, &background, start_time_of));
            seen
        })
        .await
        .unwrap_or_default();
        let projects = if seen.is_empty() {
            Vec::new()
        } else {
            (self.projects)().await
        };
        self.apply(tracked, &seen, &projects, iii_activity::now_ms())
            .await;
    }

    /// Brings the memory to `seen` and publishes every difference. The memory
    /// changes first (a snapshot taken meanwhile waits for the lock), the
    /// events go out after.
    async fn apply(
        &self,
        tracked: &mut BTreeMap<String, Tracked>,
        seen: &[Seen],
        projects: &[ProjectFolders],
        now: i64,
    ) {
        let mut upserts = Vec::new();
        let mut sets = Vec::new();
        let mut clears = Vec::new();

        for agent in seen {
            let id = agent.external_id();
            let mut record = record_of(
                &self.namespace,
                agent,
                project_of(projects, &agent.cwd),
                now,
            );
            // Nobody answers an agent outside tmux from here: no item.
            let waiting = agent.state == AgentState::Waiting && agent.outside.is_none();
            match tracked.get_mut(&id) {
                Some(known) => {
                    record.created_at = known.record.created_at;
                    record.started_at = known.record.started_at;
                    let changed = !same_content(&known.record, &record);
                    known.record = record.clone();
                    known.seen = agent.clone();
                    if changed {
                        upserts.push(record.clone());
                    }
                    match (waiting, known.attention) {
                        (true, None) => {
                            known.attention = Some(now);
                            self.mark_wait(agent, Some(now)).await;
                            sets.push(attention_of(&record, agent, now));
                        }
                        (true, Some(opened)) if changed => {
                            // The project or the position changed: refresh the item.
                            sets.push(attention_of(&record, agent, opened));
                        }
                        (false, Some(opened)) => {
                            known.attention = None;
                            self.mark_wait(agent, None).await;
                            clears.push(attention_id(&id, opened));
                        }
                        _ => {}
                    }
                }
                None => {
                    upserts.push(record.clone());
                    let mut opened = None;
                    if waiting {
                        let marked = self.marked_wait(agent).await;
                        if marked.is_none() {
                            self.mark_wait(agent, Some(now)).await;
                        }
                        let since = marked.unwrap_or(now);
                        sets.push(attention_of(&record, agent, since));
                        opened = Some(since);
                    }
                    tracked.insert(
                        id,
                        Tracked {
                            record,
                            seen: agent.clone(),
                            attention: opened,
                        },
                    );
                }
            }
        }

        let live: std::collections::HashSet<String> = seen.iter().map(Seen::external_id).collect();
        for (id, known) in tracked.iter_mut() {
            if live.contains(id) || known.record.observed_state == ObservedState::Stopped {
                continue;
            }
            known.record.observed_state = ObservedState::Stopped;
            known.record.reason = None;
            known.record.finished_at = Some(now);
            known.record.last_seen_at = now;
            upserts.push(known.record.clone());
            if let Some(opened) = known.attention.take() {
                clears.push(attention_id(id, opened));
            }
        }
        tracked.retain(|_, known| {
            known.record.observed_state != ObservedState::Stopped
                || known
                    .record
                    .finished_at
                    .is_none_or(|at| now - at < STOPPED_KEPT_MS)
        });

        for record in upserts {
            self.runtime.emit_upsert(record).await;
        }
        for item in sets {
            self.runtime.emit_attention_set(item).await;
        }
        for id in clears {
            self.runtime.emit_attention_clear(&id).await;
        }
    }

    /// Since when the agent waits, as a worker before this one marked it on the
    /// pane; `None` for another agent's mark, or none.
    async fn marked_wait(&self, agent: &Seen) -> Option<i64> {
        let tmux = self.collector.tmux().await.ok()?;
        let pane = agent.pane_id.as_str();
        let mark = tmux
            .run(["show-options", "-p", "-v", "-t", pane, MARK_WAITS])
            .await
            .ok()?;
        let (waits, opened) = mark.trim().rsplit_once(':')?;
        (waits == agent.external_id()).then(|| opened.parse().ok())?
    }

    /// Marks the pane, or takes the mark out. Before tmux 3.0 a pane has no
    /// options, and a worker that starts again raises another item.
    async fn mark_wait(&self, agent: &Seen, opened: Option<i64>) {
        let Ok(tmux) = self.collector.tmux().await else {
            return;
        };
        let pane = agent.pane_id.as_str();
        let marked = match opened {
            Some(opened) => {
                let mark = format!("{}:{opened}", agent.external_id());
                tmux.run(["set-option", "-p", "-t", pane, MARK_WAITS, mark.as_str()])
                    .await
            }
            None => {
                tmux.run(["set-option", "-p", "-u", "-t", pane, MARK_WAITS])
                    .await
            }
        };
        if let Err(error) = marked {
            tracing::debug!(%pane, error = %error.sentence(), "the wait was not marked on the pane");
        }
    }

    /// The Claude Code session ids running in the background, asked of the
    /// `claude-code` worker when it is installed and some Claude Code runs
    /// outside tmux; none otherwise.
    async fn background(&self, outside: &[OutsideAgent]) -> HashSet<String> {
        if !outside
            .iter()
            .any(|agent| agent.agent_id == "claude" && agent.session_id.is_some())
        {
            return HashSet::new();
        }
        let request = CallRequest {
            function_id: AGENTS_LIST_FN.to_owned(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(AGENTS_LIST_TIMEOUT_MS),
        };
        match self.iii.call(request).await {
            Ok(list) => background_sessions(&list),
            Err(_) => HashSet::new(),
        }
    }

    /// Looks at the panes, then answers like `tmux::activities::snapshot`.
    pub async fn snapshot(&self, req: SnapshotRequest) -> SnapshotPage {
        let mut tracked = self.tracked.lock().await;
        self.look_with(&mut tracked).await;
        let mut page = SnapshotPage::default();
        for known in tracked.values() {
            let stopped = known.record.observed_state == ObservedState::Stopped;
            let recent = known
                .record
                .finished_at
                .is_some_and(|at| req.since_ms.is_none_or(|since| at >= since));
            if !stopped || recent {
                page.activities.push(known.record.clone());
            }
            if let Some(opened) = known.attention {
                page.attention
                    .push(attention_of(&known.record, &known.seen, opened));
            }
        }
        page
    }

    pub async fn inspect(&self, req: InspectRequest) -> InspectResponse {
        let tracked = self.tracked.lock().await;
        let details = tracked
            .get(&req.external_id)
            .map(|known| {
                if let Some(outside) = &known.seen.outside {
                    let mut details = json!({
                        "where": "outside",
                        "agent": known.seen.agent_id,
                        "since_ms": known.seen.since_ms,
                    });
                    if let Some(cwd) = &outside.cwd {
                        details["cwd"] = json!(cwd);
                    }
                    if !outside.background {
                        details["detail"] = json!(ANOTHER_TERMINAL);
                    }
                    return details;
                }
                json!({
                    "agent": known.seen.agent_id,
                    "pane": known.seen.pane_id,
                    "position": known.seen.position,
                    "cwd": known.seen.cwd,
                    "since_ms": known.seen.since_ms,
                })
            })
            .unwrap_or(Value::Null);
        InspectResponse { details }
    }
}

/// An agent that can be controlled right now: its pane, what it is and how
/// to reach tmux.
struct Live {
    tmux: Tmux,
    seen: Seen,
}

/// Why a control action does not go ahead.
type Refusal = (&'static str, &'static str);

const NOT_KNOWN: Refusal = ("unknown_activity", "This terminal agent is not known here.");
const NOT_RUNNING: Refusal = ("not_running", "The agent is not running any more.");
const OUTSIDE: Refusal = (
    "not_supported",
    "This agent runs outside tmux: it can be stopped, nothing more.",
);
const NO_TMUX: Refusal = ("tmux_unavailable", "tmux can't be reached.");

impl Provider {
    /// The agent named by `external_id`, checked against its process and its
    /// pane: the pane id alone is never trusted, tmux reuses it.
    async fn live(&self, external_id: &str) -> Result<Live, Refusal> {
        let seen = {
            let tracked = self.tracked.lock().await;
            let known = tracked.get(external_id).ok_or(NOT_KNOWN)?;
            if known.record.observed_state == ObservedState::Stopped {
                return Err(NOT_RUNNING);
            }
            known.seen.clone()
        };
        if seen.outside.is_some() {
            return Err(OUTSIDE);
        }
        let (pid, start_time) = (seen.pid, seen.start_time);
        let same = tokio::task::spawn_blocking(move || start_time_of(pid) == Some(start_time))
            .await
            .unwrap_or(false);
        if !same {
            return Err(NOT_RUNNING);
        }
        let tmux = self.collector.tmux().await.map_err(|_| NO_TMUX)?;
        match tmux.pane_fields(&seen.pane_id, &["#{pane_dead}"]).await {
            Ok(fields) if fields[0].trim() != "1" => Ok(Live { tmux, seen }),
            _ => Err(NOT_RUNNING),
        }
    }

    async fn screen(live: &Live) -> Result<String, String> {
        live.tmux
            .run(["capture-pane", "-p", "-t", live.seen.pane_id.as_str()])
            .await
            .map_err(|error| error.sentence())
    }

    /// The state the screen of the agent shows now.
    fn state_on(&self, live: &Live, screen: &str) -> AgentState {
        let config = self.collector.config();
        AgentSet::compile(&config.agents)
            .ok()
            .and_then(|set| {
                (0..config.agents.len())
                    .filter_map(|index| set.get(index))
                    .find(|agent| agent.id == live.seen.agent_id)
                    .map(|agent| classify(agent, screen, false))
            })
            .unwrap_or(AgentState::Working)
    }

    /// Types what `plan` says into the pane of the agent, nothing else.
    async fn type_into(live: &Live, plan: &[Press]) -> Result<(), String> {
        let pane = live.seen.pane_id.as_str();
        for step in plan {
            match step {
                Press::Text(text) if text.contains('\n') => {
                    // Several lines are one paste: a newline typed would send.
                    let buffer = format!("iii-tmux-{}", uuid::Uuid::new_v4().simple());
                    live.tmux
                        .run(["set-buffer", "-b", buffer.as_str(), "--", text.as_str()])
                        .await
                        .map_err(|error| error.sentence())?;
                    live.tmux
                        .run([
                            "paste-buffer",
                            "-p",
                            "-d",
                            "-b",
                            buffer.as_str(),
                            "-t",
                            pane,
                        ])
                        .await
                        .map_err(|error| error.sentence())?;
                }
                Press::Text(text) => {
                    live.tmux
                        .run(["send-keys", "-t", pane, "-l", "--", text.as_str()])
                        .await
                        .map_err(|error| error.sentence())?;
                }
                Press::Key(key) => {
                    if *key == "Enter" {
                        tokio::time::sleep(BEFORE_ENTER).await;
                    }
                    live.tmux
                        .run(["send-keys", "-t", pane, key])
                        .await
                        .map_err(|error| error.sentence())?;
                }
            }
        }
        Ok(())
    }

    /// `stop`: the agent's interrupt; if the agent is still not idle after
    /// [`STOP_WAIT`] (or was idle, with nothing to interrupt), its pane is
    /// closed. The answer says which one happened.
    pub async fn command(&self, req: CommandRequest) -> CommandResponse {
        let outside = self
            .tracked
            .lock()
            .await
            .get(&req.external_id)
            .filter(|known| known.record.observed_state != ObservedState::Stopped)
            .and_then(|known| known.seen.outside.clone().map(|o| (known.seen.clone(), o)));
        if let Some((seen, outside)) = outside {
            return self.command_outside(&req.action, &seen, &outside).await;
        }
        if req.action != "stop" {
            return CommandResponse::refused(
                "unsupported_action",
                "A terminal agent can be stopped; open its pane, answer it or message it for the rest.",
            );
        }
        let live = match self.live(&req.external_id).await {
            Ok(live) => live,
            Err((reason, message)) => return CommandResponse::refused(reason, message),
        };
        let done = |reason: &str, message: &str| CommandResponse {
            status: CommandStatus::Completed,
            reason: Some(reason.to_owned()),
            message: Some(message.to_owned()),
        };
        let key = keys::interrupt(&live.seen.agent_id);
        let busy = match Self::screen(&live).await {
            Ok(screen) => self.state_on(&live, &screen) != AgentState::Idle,
            Err(error) => return CommandResponse::failed("tmux_failed", &error),
        };
        let mut settled = false;
        if busy {
            if let Err(error) = Self::type_into(&live, &[Press::Key(key)]).await {
                return CommandResponse::failed("tmux_failed", &error);
            }
            let deadline = tokio::time::Instant::now() + STOP_WAIT;
            while tokio::time::Instant::now() < deadline {
                tokio::time::sleep(STOP_POLL).await;
                match Self::screen(&live).await {
                    Ok(screen) if self.state_on(&live, &screen) == AgentState::Idle => {
                        settled = true;
                        break;
                    }
                    Ok(_) => {}
                    // The pane went with the agent.
                    Err(_) => {
                        settled = true;
                        break;
                    }
                }
            }
        }
        let answer = if settled {
            let key = if key == "C-c" { "Ctrl-C" } else { key };
            done(
                "interrupted",
                &format!("Interrupted with {key}; the agent stopped its turn."),
            )
        } else {
            let pane = live.seen.pane_id.as_str();
            if let Err(error) = live.tmux.run(["kill-pane", "-t", pane]).await {
                return CommandResponse::failed("tmux_failed", &error.sentence());
            }
            done(
                "pane_closed",
                if busy {
                    "The agent kept running after the interrupt; its pane was closed."
                } else {
                    "The agent was idle, so there was nothing to interrupt; its pane was closed."
                },
            )
        };
        self.look().await;
        answer
    }

    /// The commands of an agent outside tmux: `open` for a Claude Code
    /// background session, which answers with the argv to attach it. `stop`
    /// is not done here: the control plane stops an observed record that has
    /// a process and `stop`, by that process.
    async fn command_outside(
        &self,
        action: &str,
        seen: &Seen,
        outside: &OutsideSeen,
    ) -> CommandResponse {
        match action {
            ACTION_OPEN => {}
            "stop" => {
                return CommandResponse::refused(
                    "stopped_by_the_control_plane",
                    "An agent outside tmux is stopped through its process, not through this worker.",
                );
            }
            _ => {
                return CommandResponse::refused(
                    "unsupported_action",
                    "An agent outside tmux can be stopped, and a background session opened.",
                );
            }
        }
        let Some(session) = outside.session_id.as_ref().filter(|_| outside.background) else {
            return CommandResponse::refused("not_openable", ANOTHER_TERMINAL);
        };
        let (pid, start_time) = (seen.pid, seen.start_time);
        let same = tokio::task::spawn_blocking(move || start_time_of(pid) == Some(start_time))
            .await
            .unwrap_or(false);
        if !same {
            return CommandResponse::refused(NOT_RUNNING.0, NOT_RUNNING.1);
        }
        let request = CallRequest {
            function_id: DESCRIBE_FN.to_owned(),
            payload: json!({ "session": session }),
            action: None,
            timeout_ms: Some(DESCRIBE_TIMEOUT_MS),
        };
        open_answer(
            self.iii
                .call(request)
                .await
                .map_err(|error| error.to_string()),
        )
    }

    /// `respond`: approve, deny or answer the prompt the agent waits at.
    pub async fn respond(&self, req: RespondRequest) -> RespondResponse {
        let refuse = |(reason, message): Refusal| RespondResponse::refused(reason, message);
        if req.action_id == ACTION_OPEN_PANE {
            return refuse((
                "action_not_allowed",
                "Open pane is handled by the Console, not here.",
            ));
        }
        let Some(external_id) = req
            .external_id
            .clone()
            .or_else(|| agent_of(&req.attention_id).map(str::to_owned))
        else {
            return refuse(NOT_KNOWN);
        };
        let live = match self.live(&external_id).await {
            Ok(live) => live,
            Err(refusal) => return refuse(refusal),
        };
        let screen = match Self::screen(&live).await {
            Ok(screen) => screen,
            Err(error) => {
                return RespondResponse {
                    status: CommandStatus::Failed,
                    reason: Some("tmux_failed".into()),
                    message: Some(error),
                    standing: None,
                };
            }
        };
        if self.state_on(&live, &screen) != AgentState::Waiting {
            return refuse((
                "not_waiting",
                "The agent is not waiting for an answer any more.",
            ));
        }
        let (plan, what) = match req.action_id.as_str() {
            ACTION_APPROVE => (keys::approve(&screen), "Approved"),
            ACTION_DENY => (keys::deny(&screen), "Denied"),
            ACTION_ANSWER => {
                let text = match &req.input {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Array(items)) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    Some(Value::Object(map)) => map
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    _ => String::new(),
                };
                if text.trim().is_empty() {
                    return refuse(("invalid_input", "Write the answer."));
                }
                (Some(keys::answer(&screen, &text)), "Answered")
            }
            _ => {
                return refuse((
                    "action_not_allowed",
                    "That action does not exist for this item.",
                ));
            }
        };
        let Some(plan) = plan else {
            return refuse((
                "prompt_unreadable",
                "The options on the screen could not be told; answer with text instead.",
            ));
        };
        if let Err(error) = Self::type_into(&live, &plan).await {
            return RespondResponse {
                status: CommandStatus::Failed,
                reason: Some("tmux_failed".into()),
                message: Some(error),
                standing: None,
            };
        }
        // The item is answered: what this agent waits for next is another one.
        self.mark_wait(&live.seen, None).await;
        self.look().await;
        RespondResponse {
            status: CommandStatus::Completed,
            reason: None,
            message: Some(format!("{what} in the pane.")),
            standing: None,
        }
    }

    /// `message`: the text typed at the agent's prompt, then Enter. A repeat
    /// of the same `message_id` types nothing.
    pub async fn message(&self, req: MessageRequest) -> MessageResponse {
        let refuse = |reason: &str| MessageResponse {
            status: CommandStatus::Refused,
            reason: Some(reason.to_owned()),
        };
        let seen_before = {
            let sent = self.sent.lock().unwrap_or_else(|p| p.into_inner());
            sent.contains(&req.message_id)
        };
        if seen_before {
            return MessageResponse {
                status: CommandStatus::Completed,
                reason: None,
            };
        }
        if req.text.trim().is_empty() {
            return refuse("invalid_input");
        }
        let live = match self.live(&req.external_id).await {
            Ok(live) => live,
            Err((reason, _)) => return refuse(reason),
        };
        {
            let mut sent = self.sent.lock().unwrap_or_else(|p| p.into_inner());
            if sent.len() >= MESSAGE_IDS_KEPT {
                sent.pop_front();
            }
            sent.push_back(req.message_id.clone());
        }
        if Self::type_into(&live, &keys::message(&req.text))
            .await
            .is_err()
        {
            let mut sent = self.sent.lock().unwrap_or_else(|p| p.into_inner());
            sent.retain(|id| id != &req.message_id);
            return refuse("tmux_failed");
        }
        MessageResponse {
            status: CommandStatus::Completed,
            reason: None,
        }
    }
}

/// Registers `tmux::activities::{snapshot,on-changed,inspect,command,respond,message}` and starts the
/// slow loop.
pub fn register(iii: &IIIClient, collector: Arc<Collector>) {
    let namespace = std::env::var("III_NAMESPACE")
        .ok()
        .filter(|namespace| !namespace.is_empty())
        .unwrap_or_else(|| "default".to_owned());
    let provider = build(iii, collector, namespace, harness_projects(iii.clone()));
    tokio::spawn(async move {
        loop {
            if provider.iii.is_observed(ON_CHANGED_FN) {
                provider.look().await;
            }
            let interval = provider.collector.config().activity_poll_interval_ms;
            tokio::time::sleep(Duration::from_millis(interval)).await;
        }
    });
}

/// Registers the provider's functions and returns it, without the loop.
pub fn build(
    iii: &IIIClient,
    collector: Arc<Collector>,
    namespace: String,
    projects: ProjectsSource,
) -> Arc<Provider> {
    let manifest = ProviderManifest::new(PROVIDER_ID, env!("CARGO_PKG_VERSION")).kind(
        KindManifest::new(KIND, "Terminal agent")
            .with_process()
            .capabilities(CAPABILITIES)
            .attributes(["agent", "pane", "where", "cwd"]),
    );
    // The handlers need the provider, which needs the runtime they are
    // registered with: they reach it through the cell.
    let cell: Arc<OnceLock<Arc<Provider>>> = Arc::new(OnceLock::new());
    let for_snapshot = cell.clone();
    let for_inspect = cell.clone();
    let for_command = cell.clone();
    let for_respond = cell.clone();
    let for_message = cell.clone();
    let handlers = Handlers::new(move |req: SnapshotRequest| {
        let provider = for_snapshot.get().cloned();
        async move {
            match provider {
                Some(provider) => Ok(provider.snapshot(req).await),
                None => Ok(SnapshotPage::default()),
            }
        }
    })
    .inspect(move |req: InspectRequest| {
        let provider = for_inspect.get().cloned();
        async move {
            match provider {
                Some(provider) => Ok(provider.inspect(req).await),
                None => Ok(InspectResponse::default()),
            }
        }
    })
    .command(move |req: CommandRequest| {
        let provider = for_command.get().cloned();
        async move {
            match provider {
                Some(provider) => Ok(provider.command(req).await),
                None => Ok(CommandResponse::refused(
                    "not_ready",
                    "Try again in a moment.",
                )),
            }
        }
    })
    .respond(move |req: RespondRequest| {
        let provider = for_respond.get().cloned();
        async move {
            match provider {
                Some(provider) => Ok(provider.respond(req).await),
                None => Ok(RespondResponse::refused(
                    "not_ready",
                    "Try again in a moment.",
                )),
            }
        }
    })
    .message(move |req: MessageRequest| {
        let provider = for_message.get().cloned();
        async move {
            match provider {
                Some(provider) => Ok(provider.message(req).await),
                None => Ok(MessageResponse {
                    status: CommandStatus::Refused,
                    reason: Some("not_ready".into()),
                }),
            }
        }
    });
    let runtime = ProviderRuntime::register(iii, manifest, handlers);
    let provider = Arc::new(Provider {
        runtime,
        projects,
        iii: iii.clone(),
        collector,
        namespace,
        tracked: Mutex::new(BTreeMap::new()),
        sent: std::sync::Mutex::new(VecDeque::new()),
    });
    let _ = cell.set(provider.clone());
    provider
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AgentStatus, Pane, PortsSnapshot, Session, SessionsSnapshot, TmuxInfo, Window,
    };

    fn pane(id: &str, index: u32, cwd: &str, agent: Option<(u32, AgentState)>) -> Pane {
        Pane {
            id: id.into(),
            index,
            active: true,
            pid: 100,
            command: "claude".into(),
            cwd: cwd.into(),
            title: "secret title".into(),
            width: 80,
            height: 24,
            dead: false,
            agent: agent.map(|(pid, state)| AgentStatus {
                id: "claude".into(),
                label: "Claude Code".into(),
                pid,
                state,
                since_ms: 5,
                title: Some("secret title".into()),
                subagents: vec![],
            }),
            compose: None,
            ports: vec![],
            claude: None,
        }
    }

    fn overview(panes: Vec<Pane>) -> Overview {
        Overview {
            sessions: SessionsSnapshot {
                tmux: TmuxInfo::default(),
                sessions: vec![Session {
                    id: "$1".into(),
                    name: "work".into(),
                    created_at_ms: 0,
                    activity_at_ms: 0,
                    attached: 0,
                    console_attached: 0,
                    windows: vec![Window {
                        id: "@1".into(),
                        index: 2,
                        name: "w".into(),
                        active: true,
                        activity_at_ms: 0,
                        bell: false,
                        zoomed: false,
                        panes,
                    }],
                }],
                generated_at_ms: 0,
            },
            ports: PortsSnapshot {
                supported: true,
                error: None,
                composes: vec![],
                listeners: vec![],
                generated_at_ms: 0,
            },
            usage: None,
        }
    }

    fn project(id: &str, folders: &[&str]) -> ProjectFolders {
        ProjectFolders {
            id: id.into(),
            folders: folders.iter().map(|folder| folder.to_string()).collect(),
        }
    }

    fn one(state: AgentState) -> Seen {
        let overview = overview(vec![pane("%5", 1, "/work/app/src", Some((42, state)))]);
        seen_in(&overview, |pid| Some(u64::from(pid) * 10)).remove(0)
    }

    #[test]
    fn a_pane_with_an_agent_is_seen_with_its_position_and_process() {
        let seen = one(AgentState::Working);
        assert_eq!(seen.position, "work:2.1");
        assert_eq!(seen.external_id(), "%5-42-420");
        assert_eq!(seen.label, "Claude Code");
    }

    #[test]
    fn panes_without_an_agent_or_a_readable_process_are_left_out() {
        let overview = overview(vec![
            pane("%1", 0, "/x", None),
            pane("%2", 1, "/x", Some((7, AgentState::Idle))),
        ]);
        assert!(seen_in(&overview, |_| None).is_empty());
        assert_eq!(seen_in(&overview, |_| Some(1)).len(), 1);
    }

    #[test]
    fn a_new_process_in_the_same_pane_is_another_activity() {
        let first = seen_in(
            &overview(vec![pane("%5", 1, "/a", Some((42, AgentState::Idle)))]),
            |_| Some(100),
        )
        .remove(0);
        let restarted_pid = seen_in(
            &overview(vec![pane("%5", 1, "/a", Some((43, AgentState::Idle)))]),
            |_| Some(100),
        )
        .remove(0);
        let reused_pid = seen_in(
            &overview(vec![pane("%5", 1, "/a", Some((42, AgentState::Idle)))]),
            |_| Some(200),
        )
        .remove(0);
        assert_ne!(first.external_id(), restarted_pid.external_id());
        assert_ne!(first.external_id(), reused_pid.external_id());
    }

    #[test]
    fn the_three_states_map_to_running_waiting_and_running_idle() {
        let working = record_of("ns", &one(AgentState::Working), None, 1);
        assert_eq!(working.observed_state, ObservedState::Running);
        assert_eq!(working.reason, None);
        let waiting = record_of("ns", &one(AgentState::Waiting), None, 1);
        assert_eq!(waiting.observed_state, ObservedState::Waiting);
        assert_eq!(waiting.reason.as_deref(), Some("waiting_in_terminal"));
        // Idle at its prompt is not the end: it takes the next message.
        let idle = record_of("ns", &one(AgentState::Idle), None, 1);
        assert_eq!(idle.observed_state, ObservedState::Running);
        assert_eq!(idle.reason.as_deref(), Some("idle"));
        assert!(!idle.observed_state.is_terminal());
    }

    #[test]
    fn the_record_is_managed_and_holds_only_safe_parts() {
        let seen = one(AgentState::Working);
        let record = record_of("ns", &seen, Some("proj"), 9);
        assert_eq!(record.id, "ns:tmux:terminal.agent:%5-42-420");
        assert_eq!(record.management, Management::Managed);
        assert_eq!(
            record.capabilities,
            ["inspect", "open", "message", "stop"].map(str::to_owned)
        );
        assert_eq!(record.name, "Claude Code · secret title");
        assert_eq!(record.label, "Terminal agent");
        assert_eq!(record.context.started_from.as_deref(), Some("terminal"));
        assert_eq!(record.context.project_id.as_deref(), Some("proj"));
        assert_eq!(
            record.process,
            Some(ProcessIdentity {
                pid: 42,
                start_time: 420,
                pgid: None
            })
        );
        let text = serde_json::to_string(&record).unwrap();
        assert!(!text.contains("/work/app"));
    }

    #[test]
    fn the_name_is_the_pane_title_or_else_the_position() {
        let titled = one(AgentState::Working);
        assert_eq!(
            record_of("ns", &titled, None, 1).name,
            "Claude Code · secret title"
        );
        let mut untitled = titled.clone();
        untitled.title = None;
        assert_eq!(
            record_of("ns", &untitled, None, 1).name,
            "Claude Code · work:2.1"
        );
        // The item title keeps the position, never the pane title.
        let item = attention_of(&record_of("ns", &titled, None, 1), &titled, 1);
        assert_eq!(item.title, "Claude Code waits for you in work:2.1");
    }

    #[test]
    fn the_manifest_is_adoptable_and_declares_what_can_be_done() {
        let manifest = ProviderManifest::new(PROVIDER_ID, "0")
            .kind(
                KindManifest::new(KIND, "Terminal agent")
                    .with_process()
                    .capabilities(CAPABILITIES)
                    .attributes(["agent", "pane", "where", "cwd"]),
            )
            .to_metadata();
        let kind = &manifest["iii.activity_provider"]["kinds"][0];
        assert_eq!(kind["kind"], "terminal.agent");
        assert!(kind.get("adoptable").is_none());
        assert_eq!(kind["process"], true);
        assert_eq!(kind["snapshot_complete"], true);
        assert_eq!(
            kind["capabilities"],
            json!(["inspect", "open", "message", "stop"])
        );
        assert_eq!(kind["attributes"], json!(["agent", "pane", "where", "cwd"]));
    }

    #[test]
    fn each_wait_has_its_own_item_and_names_its_agent() {
        assert_ne!(attention_id("%5-42-420", 3), attention_id("%5-42-420", 9));
        assert_eq!(agent_of("tmux:waiting:%5-42-420:9"), Some("%5-42-420"));
        // An item of an older worker, before each wait had its own id.
        assert_eq!(agent_of("tmux:waiting:%5-42-420"), Some("%5-42-420"));
        assert_eq!(agent_of("harness:ask:x"), None);
    }

    #[test]
    fn the_project_is_the_only_one_whose_folder_holds_the_pane() {
        let projects = [
            project("a", &["/work/app"]),
            project("b", &["/work/other/", "/elsewhere"]),
        ];
        assert_eq!(project_of(&projects, "/work/app"), Some("a"));
        assert_eq!(project_of(&projects, "/work/app/src/x"), Some("a"));
        assert_eq!(project_of(&projects, "/work/other"), Some("b"));
        assert_eq!(project_of(&projects, "/work/application"), None);
        assert_eq!(project_of(&projects, "/home"), None);
    }

    #[test]
    fn a_pane_in_two_projects_belongs_to_none() {
        let projects = [project("a", &["/work"]), project("b", &["/work/app"])];
        assert_eq!(project_of(&projects, "/work/app/src"), None);
        assert_eq!(project_of(&projects, "/work/docs"), Some("a"));
    }

    #[test]
    fn the_item_offers_approve_deny_answer_and_open_without_the_screen() {
        let seen = one(AgentState::Waiting);
        let record = record_of("ns", &seen, Some("proj"), 3);
        let item = attention_of(&record, &seen, 3);
        assert_eq!(item.id, "tmux:waiting:%5-42-420:3");
        assert_eq!(item.created_at, 3);
        assert_eq!(item.source, "tmux");
        assert_eq!(item.kind, "action_required");
        assert_eq!(item.severity, AttentionSeverity::Warning);
        assert_eq!(item.state, AttentionState::Open);
        assert_eq!(item.title, "Claude Code waits for you in work:2.1");
        assert_eq!(item.project_id.as_deref(), Some("proj"));
        let actions = serde_json::to_value(&item.actions).unwrap();
        assert_eq!(
            actions,
            json!([
                { "id": "approve", "label": "Approve", "style": "primary" },
                { "id": "deny", "label": "Deny", "style": "danger" },
                { "id": "answer", "label": "Answer", "input": { "type": "text" } },
                {
                    "id": "open_pane",
                    "label": "Open pane",
                    "open": { "page_id": "tmux", "context": { "pane": "%5" } }
                }
            ])
        );
        assert!(
            !serde_json::to_string(&item)
                .unwrap()
                .contains("secret title")
        );
    }

    #[test]
    fn an_unchanged_agent_is_not_a_change_and_a_new_state_is() {
        let working = record_of("ns", &one(AgentState::Working), None, 1);
        let later = record_of("ns", &one(AgentState::Working), None, 99);
        assert!(same_content(&working, &later));
        let waiting = record_of("ns", &one(AgentState::Waiting), None, 99);
        assert!(!same_content(&working, &waiting));
        let moved = record_of("ns", &one(AgentState::Working), Some("p"), 99);
        assert!(!same_content(&working, &moved));
    }

    fn outside_agent(agent_id: &str, session: Option<&str>) -> OutsideAgent {
        OutsideAgent {
            pid: 77,
            agent_id: agent_id.into(),
            label: if agent_id == "claude" {
                "Claude Code".into()
            } else {
                "Codex".into()
            },
            state: AgentState::Working,
            cwd: Some("/work/app/".into()),
            session_id: session.map(str::to_owned),
        }
    }

    fn outside_seen(agent: &OutsideAgent, background: &[&str]) -> Seen {
        let background = background.iter().map(|id| id.to_string()).collect();
        seen_outside(std::slice::from_ref(agent), &background, |pid| {
            Some(u64::from(pid) * 10)
        })
        .remove(0)
    }

    #[test]
    fn an_agent_outside_tmux_is_observed_with_inspect_and_stop_only() {
        let seen = outside_seen(&outside_agent("codex", None), &[]);
        let record = record_of("ns", &seen, Some("proj"), 9);
        assert_eq!(record.id, "ns:tmux:terminal.agent:outside-77-770");
        assert_eq!(record.management, Management::Observed);
        assert_eq!(record.capabilities, ["inspect", "stop"].map(str::to_owned));
        assert_eq!(record.observed_state, ObservedState::Running);
        assert_eq!(record.name, "Codex · app");
        assert_eq!(record.context.project_id.as_deref(), Some("proj"));
        assert_eq!(
            record.context.started_from, None,
            "nothing of iii started it"
        );
        assert_eq!(
            record.process,
            Some(ProcessIdentity {
                pid: 77,
                start_time: 770,
                pgid: None
            })
        );
        assert_eq!(
            serde_json::to_value(&record.attributes).unwrap(),
            json!({ "where": "outside", "agent": "codex", "cwd": "/work/app/" })
        );
    }

    #[test]
    fn open_exists_only_for_a_claude_background_session() {
        let claude = outside_agent("claude", Some("s-1"));
        let background = outside_seen(&claude, &["s-1"]);
        assert_eq!(
            record_of("ns", &background, None, 1).capabilities,
            ["inspect", "open", "stop"].map(str::to_owned)
        );
        // An interactive session of the same agent, or one not listed.
        let interactive = outside_seen(&claude, &["s-2"]);
        assert_eq!(
            record_of("ns", &interactive, None, 1).capabilities,
            ["inspect", "stop"].map(str::to_owned)
        );
        // Codex is never opened, whatever the list holds.
        let codex = outside_seen(&outside_agent("codex", Some("s-1")), &["s-1"]);
        assert_eq!(
            record_of("ns", &codex, None, 1).capabilities,
            ["inspect", "stop"].map(str::to_owned)
        );
        // Learning that it is a background session is a change worth an event.
        assert!(!same_content(
            &record_of("ns", &background, None, 1),
            &record_of("ns", &interactive, None, 1)
        ));
    }

    #[test]
    fn background_sessions_are_the_live_background_rows() {
        let list = json!({ "agents": [
            { "id": "a", "kind": "background", "alive": true, "claude_session_id": "ca" },
            { "id": "b", "kind": "background", "alive": false },
            { "id": "c", "kind": "interactive", "alive": true },
            { "id": "d", "kind": "headless", "alive": true }
        ]});
        assert_eq!(
            background_sessions(&list),
            HashSet::from(["a".to_owned(), "ca".to_owned()])
        );
        assert!(background_sessions(&json!({})).is_empty());
    }

    #[test]
    fn open_answers_with_the_describe_argv_or_why_not() {
        let described = json!({
            "program": "/bin/claude", "args": ["attach", "ab12cd34"], "cwd": "/work", "env": {}
        });
        let answer = open_answer(Ok(described.clone()));
        assert_eq!(answer.status, CommandStatus::Completed);
        let argv: Value = serde_json::from_str(answer.message.as_deref().unwrap()).unwrap();
        assert_eq!(argv, described);
        let failed = open_answer(Err("external_sessions is off".into()));
        assert_eq!(failed.status, CommandStatus::Failed);
        assert_eq!(failed.reason.as_deref(), Some("describe_failed"));
    }

    #[test]
    fn an_agent_outside_tmux_whose_process_cannot_be_read_is_left_out() {
        let found = [outside_agent("claude", None)];
        assert!(seen_outside(&found, &HashSet::new(), |_| None).is_empty());
    }

    #[test]
    fn outside_the_project_is_the_folder_with_exactly_one_match() {
        let seen = outside_seen(&outside_agent("claude", None), &[]);
        let one = [project("a", &["/work"])];
        assert_eq!(project_of(&one, &seen.cwd), Some("a"));
        let two = [project("a", &["/work"]), project("b", &["/work/app"])];
        assert_eq!(project_of(&two, &seen.cwd), None);
    }
}
