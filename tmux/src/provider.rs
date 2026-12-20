//! The activity provider of the local control plane (`tmux::activities::*`).
//!
//! An agent (Claude Code, Codex, opencode) open in a tmux pane is a
//! `terminal.agent` activity: shown, never controlled (`management:
//! observed`, `adoptable: false`). While the control plane observes
//! `tmux::activities::on-changed`, a slow loop looks at the panes every
//! `activity_poll_interval_ms` and publishes what changed; while an agent
//! waits for the person, an attention item with one action, "Open pane",
//! which the Console handles by opening this worker's page on that pane.
//!
//! The records hold only safe parts: the agent's label, the tmux position
//! (`session:window.pane`), the agent's id and the pane id. Never the screen,
//! the title of the pane or the command line.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_activity::{
    ActivityRecord, AttentionAction, AttentionOpen, AttentionRecord, AttentionSeverity,
    AttentionState, Handlers, InspectRequest, InspectResponse, KindManifest, Management,
    ObservedState, ProcessIdentity, ProviderManifest, ProviderRuntime, SnapshotPage,
    SnapshotRequest,
};
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::collector::Collector;
use crate::model::{AgentState, Overview};

pub const PROVIDER_ID: &str = "tmux";
pub const KIND: &str = "terminal.agent";
pub const ON_CHANGED_FN: &str = "tmux::activities::on-changed";
/// The page the "Open pane" action opens.
pub const PAGE_ID: &str = "tmux";
pub const ACTION_OPEN_PANE: &str = "open_pane";
pub const REASON_WAITING: &str = "waiting_in_terminal";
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
}

impl Seen {
    /// `<pane_id>-<pid>-<start_time>`: tmux reuses a pane id, so the agent's
    /// process is part of the identity.
    pub fn external_id(&self) -> String {
        format!("{}-{}-{}", self.pane_id, self.pid, self.start_time)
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

/// The observed state and reason of an agent's state.
pub fn state_of(state: AgentState) -> (ObservedState, Option<&'static str>) {
    match state {
        AgentState::Working => (ObservedState::Running, None),
        AgentState::Waiting => (ObservedState::Waiting, Some(REASON_WAITING)),
        AgentState::Idle => (ObservedState::Completed, None),
    }
}

/// `<label> · <pane title>`, else `<label> · <session:window.pane>`. Local only.
fn name_of(seen: &Seen) -> String {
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
    record.management = Management::Observed;
    let (state, reason) = state_of(seen.state);
    record.observed_state = state;
    record.reason = reason.map(str::to_owned);
    record.capabilities = vec!["inspect".into()];
    record.process = Some(ProcessIdentity {
        pid: seen.pid,
        start_time: seen.start_time,
        pgid: None,
    });
    record.context.project_id = project_id.map(str::to_owned);
    record.context.started_from = Some("terminal".into());
    record.attributes = BTreeMap::from([
        ("agent".to_owned(), Value::String(seen.agent_id.clone())),
        ("pane".to_owned(), Value::String(seen.pane_id.clone())),
    ]);
    record.created_at = now;
    record.started_at = Some(now);
    record.last_seen_at = now;
    record
}

/// The id of the attention item of an agent.
pub fn attention_id(external_id: &str) -> String {
    format!("tmux:waiting:{external_id}")
}

/// "Needs you": the agent waits in its pane. The title carries the agent's
/// label and the tmux position only, never what the screen says.
pub fn attention_of(record: &ActivityRecord, seen: &Seen, now: i64) -> AttentionRecord {
    let mut action = AttentionAction::new(ACTION_OPEN_PANE, "Open pane");
    action.open = Some(AttentionOpen {
        page_id: PAGE_ID.into(),
        context: json!({ "pane": seen.pane_id }),
    });
    AttentionRecord {
        id: attention_id(&seen.external_id()),
        activity_id: Some(record.id.clone()),
        project_id: record.context.project_id.clone(),
        source: PROVIDER_ID.into(),
        kind: "action_required".into(),
        severity: AttentionSeverity::Warning,
        title: format!("{} waits for you in {}", seen.label, seen.position),
        description: String::new(),
        subject: None,
        actions: vec![action],
        state: AttentionState::Open,
        created_at: now,
        resolved_at: None,
        resolved_by: None,
    }
}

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
        let seen = tokio::task::spawn_blocking(move || seen_in(&overview, start_time_of))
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
            let waiting = agent.state == AgentState::Waiting;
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
                            sets.push(attention_of(&record, agent, now));
                        }
                        (true, Some(opened)) if changed => {
                            // The project or the position changed: refresh the item.
                            sets.push(attention_of(&record, agent, opened));
                        }
                        (false, Some(_)) => {
                            known.attention = None;
                            clears.push(attention_id(&id));
                        }
                        _ => {}
                    }
                }
                None => {
                    upserts.push(record.clone());
                    if waiting {
                        sets.push(attention_of(&record, agent, now));
                    }
                    tracked.insert(
                        id,
                        Tracked {
                            record,
                            seen: agent.clone(),
                            attention: waiting.then_some(now),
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
            if known.attention.take().is_some() {
                clears.push(attention_id(id));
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

/// Registers `tmux::activities::{snapshot,on-changed,inspect}` and starts the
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
            .capabilities(["inspect"])
            .attributes(["agent", "pane"])
            .not_adoptable(),
    );
    // The handlers need the provider, which needs the runtime they are
    // registered with: they reach it through the cell.
    let cell: Arc<OnceLock<Arc<Provider>>> = Arc::new(OnceLock::new());
    let for_snapshot = cell.clone();
    let for_inspect = cell.clone();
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
    });
    let runtime = ProviderRuntime::register(iii, manifest, handlers);
    let provider = Arc::new(Provider {
        runtime,
        projects,
        iii: iii.clone(),
        collector,
        namespace,
        tracked: Mutex::new(BTreeMap::new()),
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
    fn the_three_states_map_to_running_waiting_and_completed() {
        let working = record_of("ns", &one(AgentState::Working), None, 1);
        assert_eq!(working.observed_state, ObservedState::Running);
        assert_eq!(working.reason, None);
        let waiting = record_of("ns", &one(AgentState::Waiting), None, 1);
        assert_eq!(waiting.observed_state, ObservedState::Waiting);
        assert_eq!(waiting.reason.as_deref(), Some("waiting_in_terminal"));
        let idle = record_of("ns", &one(AgentState::Idle), None, 1);
        assert_eq!(idle.observed_state, ObservedState::Completed);
    }

    #[test]
    fn the_record_is_observed_and_holds_only_safe_parts() {
        let seen = one(AgentState::Working);
        let record = record_of("ns", &seen, Some("proj"), 9);
        assert_eq!(record.id, "ns:tmux:terminal.agent:%5-42-420");
        assert_eq!(record.management, Management::Observed);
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
    fn the_manifest_is_not_adoptable_and_names_the_kind() {
        let manifest = ProviderManifest::new(PROVIDER_ID, "0")
            .kind(
                KindManifest::new(KIND, "Terminal agent")
                    .with_process()
                    .capabilities(["inspect"])
                    .attributes(["agent", "pane"])
                    .not_adoptable(),
            )
            .to_metadata();
        let kind = &manifest["iii.activity_provider"]["kinds"][0];
        assert_eq!(kind["kind"], "terminal.agent");
        assert_eq!(kind["adoptable"], false);
        assert_eq!(kind["process"], true);
        assert_eq!(kind["snapshot_complete"], true);
        assert_eq!(kind["capabilities"], json!(["inspect"]));
        assert_eq!(kind["attributes"], json!(["agent", "pane"]));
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
    fn the_item_opens_the_pane_and_names_the_agent_without_the_screen() {
        let seen = one(AgentState::Waiting);
        let record = record_of("ns", &seen, Some("proj"), 3);
        let item = attention_of(&record, &seen, 3);
        assert_eq!(item.id, "tmux:waiting:%5-42-420");
        assert_eq!(item.source, "tmux");
        assert_eq!(item.kind, "action_required");
        assert_eq!(item.severity, AttentionSeverity::Warning);
        assert_eq!(item.state, AttentionState::Open);
        assert_eq!(item.title, "Claude Code waits for you in work:2.1");
        assert_eq!(item.project_id.as_deref(), Some("proj"));
        assert_eq!(item.actions.len(), 1);
        let action = serde_json::to_value(&item.actions[0]).unwrap();
        assert_eq!(
            action,
            json!({
                "id": "open_pane",
                "label": "Open pane",
                "open": { "page_id": "tmux", "context": { "pane": "%5" } }
            })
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
}
