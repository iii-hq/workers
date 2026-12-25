//! The worker's records, in one JSON file (`<data_dir>/state.json`) written to
//! a temp file and renamed (spec D4). The file holds no secret value. Missing
//! fields default, so a hand-written fixture needs only what it shows.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::error::WorkerError;
use crate::types::*;

/// A pull request this worker merged and has not turned into a deployment yet.
/// Saved right after the merge so a second `deploy` resumes from the pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingMerge {
    pub check_id: String,
    pub pr: u64,
    pub target: String,
    /// When GitHub says the merge happened: deployments before it are not the merge's.
    #[serde(default)]
    pub merged_at: Option<String>,
}

/// What the last local run of a worktree left dirty in it (path to a hash of the content it
/// left): the engine and the workers rewrite seed files and write data there. They are
/// not the agent's changes, as long as their content is still what the run left.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunWrote {
    pub files: std::collections::BTreeMap<String, String>,
    /// The paths of `files` that the run created (untracked, not there when it began).
    #[serde(default)]
    pub created: Vec<String>,
    /// The tracked files the last run rewrote that were put back, and the folder holding their
    /// rewritten versions (inside that run's folder).
    #[serde(default)]
    pub restored: Vec<String>,
    #[serde(default)]
    pub moved: Vec<String>,
    #[serde(default)]
    pub left_dir: Option<String>,
}

/// One `override::choose`, for the values it was made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredChoice {
    pub console_hash: String,
    pub file_hash: String,
    pub choice: OverrideChoice,
}

/// What the workspace was on when a check was stored: the source branch or ref
/// and the environment's compose file. A deploy of the check is refused when
/// they are not the same any more (`SOURCE_CHANGED`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedFor {
    pub source: Option<String>,
    /// The commit the source pointed at when the workspace took it (a branch
    /// switched in the person's checkout changes it with no name given).
    #[serde(default)]
    pub source_sha: Option<String>,
    /// The source above was read from the selected workspace. A check made while
    /// another environment was selected has none: the source half does not apply.
    #[serde(default)]
    pub workspace: bool,
    pub compose: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// `CheckedFor` by check id (kept with the checks). A check with none (made
    /// before this was recorded) is never refused for it.
    pub check_sources: std::collections::BTreeMap<String, CheckedFor>,
    pub merges: Vec<PendingMerge>,
    /// Ids of the deployments this worker made or adopted from its own merge.
    pub worker_deploys: Vec<String>,
    /// Hand-offs to the agent: one per environment (`in_line`), and beside it a live fix about a moment.
    pub handoffs: Vec<Handoff>,
    /// The fixes that wait for the agent of their environment, in the order they were asked for.
    #[serde(default)]
    pub fix_queue: Vec<QueuedFix>,
    /// The fixes that are ready while the one that began over them works, in the order they became so.
    /// Their `check_id` is the check that says it.
    #[serde(default)]
    pub ready_fixes: Vec<Handoff>,
    /// The newest messages this worker wrote into the agents' chats by itself.
    #[serde(default)]
    pub own_messages: Vec<crate::leave::OwnMessage>,
    /// The pull requests of the fixes that went up with another one, until they are closed.
    #[serde(default)]
    pub pulls_left: Vec<crate::taken_along::PullLeft>,
    /// Where the agent of each work knows it to stand, by hand-off id.
    #[serde(default)]
    pub stands: std::collections::BTreeMap<String, crate::stand::Known>,
    /// What the agent of each conversation knows of the person's commits that are not live, and of the works that they
    /// asked for there, by session.
    #[serde(default)]
    pub talks: std::collections::BTreeMap<String, crate::stand::Talk>,
    /// Whether a folder of this machine is of a project of iii cloud, as was last known: every conversation here hears
    /// how the person's work goes live then (`heard::way`), from the first one after a restart on.
    #[serde(default)]
    pub has_projects: bool,
    /// This machine's part of the names of its fix branches (`branch_part`).
    pub branch_part: String,
    /// The ones another took the place of, newest first (`history`).
    pub past_handoffs: Vec<crate::history::HandoffRow>,
    /// When each fresh worktree was made (key: `<path>\n<branch>`): pull
    /// requests created before are an earlier try's, not this one's.
    pub worktree_started: std::collections::BTreeMap<String, String>,
    /// Failed creates per idempotency key: a retry after a failure is a new key.
    pub create_attempts: std::collections::BTreeMap<String, u32>,
    /// What the last local run left dirty in each worktree (by path).
    /// Worktrees (by path) where a run ended without its leftovers being recorded (a restart, a
    /// failed read): some of what is dirty there may be the run's. Cleared when the worktree is clean.
    #[serde(default)]
    pub run_unrecorded: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub run_wrote: std::collections::BTreeMap<String, RunWrote>,
    /// The compose file this worker last switched each environment to (by id). It
    /// is dropped when a newer check of the environment is kept.
    #[serde(default)]
    pub env_switched: std::collections::BTreeMap<String, String>,
    /// The base branch and sha when each fresh worktree was made (key as `worktree_started`).
    pub worktree_base: std::collections::BTreeMap<String, (String, String)>,
    /// `Workspace.from_head` per worktree path: kept while the worktree is reused.
    pub worktree_from_head: std::collections::BTreeMap<String, String>,
    /// `Workspace.source` per worktree path, kept with `worktree_from_head`.
    pub worktree_source: std::collections::BTreeMap<String, String>,
    /// Where each kept deploy was made from, by deploy id.
    pub deploy_origins: std::collections::BTreeMap<String, DeployOrigin>,
    /// The names the person skipped for now (`values::skip`), per environment
    /// id. Names only, never a value.
    pub skipped_values: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The names the agent had filled (`auto::fill`), per environment id. Names only; a
    /// save of the name by the person drops the mark.
    pub auto_filled:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, AutoHow>>,
    /// When a value last reached iii cloud from here (`values::save`, `secret::provide`,
    /// `auto::fill`), per environment id. iii cloud's plan says which names are set, so a check
    /// made before it is not the plan a deploy would get (`values_changed_since`).
    pub values_saved_at: std::collections::BTreeMap<String, String>,
    /// The compose file of each environment, as iii cloud said it last (empty: none), by environment id. The `.env`
    /// of what runs here is next to it, so two projects of one repository may each have their own.
    pub compose_files: std::collections::BTreeMap<String, String>,
    /// The warning codes the person skipped for now (`problem::skip`), per
    /// environment id.
    pub skipped_problems: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The person's override choices (`override::choose`), per environment id
    /// and setting, with the hashes of the console and file values they were
    /// made for: a changed pair no longer counts.
    pub override_choices:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, StoredChoice>>,
    /// `Workspace.source_sha` per worktree path, kept with `worktree_from_head`.
    pub worktree_source_sha: std::collections::BTreeMap<String, String>,
    pub connection: Option<Connection>,
    /// The device sign-in being polled: its code and interval, so a restart can resume it.
    /// The cloud removed the selected project or environment (soft delete).
    pub project_deleted: bool,
    pub environment_deleted: bool,
    pub pending_device: Option<(String, u64)>,
    /// What the machine has in use. For a call of a screen, what that screen is on (`in_use.rs`).
    pub project: Option<Project>,
    /// What the machine left and a screen may still be on, by environment.
    pub on_screen: std::collections::BTreeMap<String, crate::in_use::InUse>,
    /// What the machine has in use, while a call of a screen has another one in its place.
    #[serde(skip)]
    pub aside: Option<Box<crate::in_use::InUse>>,
    /// A folder `project::resolve` read while another project is selected:
    /// Setup's add-project steps show it. `project::use` selects it and clears this.
    pub candidate: Option<Project>,
    /// The selected environment's latest check.
    pub check: Option<Check>,
    /// Earlier checks, newest first, at most 20 (a deploy points at one).
    pub checks: Vec<Check>,
    /// What each run was made from (a hash of the commit, compose file, engine
    /// and run environment), by run id: a passed run with the same key is reused.
    /// Only runs some kept check holds.
    pub run_keys: std::collections::BTreeMap<String, String>,
    pub secrets: Vec<SecretRequest>,
    pub variables: Vec<VariableRow>,
    pub pr: Option<PullRequest>,
    pub pr_error: Option<WorkerError>,
    pub deploys: Vec<Deploy>,
    pub refreshed_at: Option<String>,
    /// The last refresh could not reach iii cloud.
    pub refresh_error: Option<WorkerError>,
    /// What the last refresh read: `iii --version` here, the cloud's engine.
    pub iii_version: Option<String>,
    pub cloud_engine: Option<String>,
    /// The projects `project::use` selected, newest first, at most 8.
    pub recent_projects: Vec<RecentProject>,
    /// The alerts the person dismissed, oldest first, at most `MAX_DISMISSED`: one does not come back for its event.
    #[serde(default)]
    pub dismissed_alerts: Vec<String>,
    /// The link of this machine's control plane to iii cloud (`fleet.rs`).
    #[serde(default)]
    pub fleet: crate::fleet::FleetRecord,
    /// Set when the file was opened and some records could not be read (kept in `file`).
    /// Optional, so older builds still parse a file that has it.
    pub reset: Option<StateReset>,
}

const MAX_CHECKS: usize = 20;
const MAX_DEPLOYS: usize = 20;
// ponytail: Home reads every recent project (no cap there), so this is the ceiling of what it shows; raise with care
// (each one costs iii cloud reads on Home).
const MAX_RECENT_PROJECTS: usize = 30;

/// Not stopped, and not a finished one that has been quiet for 30 minutes (retired).
fn handoff_going(h: &Handoff) -> bool {
    if h.agent.state == AgentPhase::Stopped {
        return false;
    }
    let quiet = h
        .agent
        .last_activity_at
        .as_deref()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis())
        .unwrap_or(h.asked_at_ms);
    h.agent.state != AgentPhase::Done
        || chrono::Utc::now().timestamp_millis() - quiet <= 30 * 60 * 1000
}

/// `state.json.bad-<UTC time>`, with a counter if that name is taken: a backup is never overwritten.
fn backup_name(path: &Path) -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut n = 1;
    loop {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let file = path.with_extension(format!("json.bad-{stamp}{suffix}"));
        if !file.exists() {
            return file;
        }
        n += 1;
    }
}

impl State {
    /// The hand-off of an environment that its page and its line of fixes go by. A live fix about a moment goes beside
    /// it, and is none of them.
    pub fn in_line(&self, env: &str) -> Option<&Handoff> {
        let mut all = self.handoffs.iter();
        all.find(|h| h.environment_id == env && !crate::live::of_a_moment(h))
    }

    /// The hand-off a screen shows for an environment: with a live fix about a moment beside another, the one at work
    /// or that waits for the person, and else the newest.
    pub fn shown(&self, env: &str) -> Option<&Handoff> {
        let open = |h: &Handoff| crate::fix::at_work(h) || crate::fix::asks_the_person(h);
        let beside = |h: &&Handoff| h.environment_id == env && crate::live::of_a_moment(h);
        match (self.in_line(env), self.handoffs.iter().find(beside)) {
            (Some(line), Some(live)) if !open(line) => {
                let newer = live.asked_at_ms > line.asked_at_ms;
                Some(if open(live) || newer { live } else { line })
            }
            (line, live) => line.or(live),
        }
    }

    /// Parse a state file. A section (top-level key) that does not parse is dropped alone and
    /// named in the second part; the rest is kept. Unknown keys are ignored (a newer build's).
    /// Fails only when the file is not a JSON object.
    pub fn load(bytes: &[u8]) -> Result<(State, Vec<String>), serde_json::Error> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        if let Ok(state) = serde_json::from_value::<State>(value.clone()) {
            return Ok((state, vec![]));
        }
        let serde_json::Value::Object(mut map) = value else {
            return serde_json::from_value::<State>(serde_json::Value::Null).map(|s| (s, vec![]));
        };
        let bad: Vec<String> = map
            .iter()
            .filter(|(k, v)| {
                serde_json::from_value::<State>(serde_json::json!({ (*k): v })).is_err()
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in &bad {
            map.remove(k);
        }
        serde_json::from_value(serde_json::Value::Object(map)).map(|s| (s, bad))
    }

    /// What tells this machine's fix branches from a colleague's on GitHub, the same for as long as
    /// this state is kept. It is drawn, so it says nothing of the person or the machine.
    pub fn branch_part(&mut self) -> String {
        if self.branch_part.is_empty() {
            self.branch_part = crate::ctx::new_id()[..5].to_string();
        }
        self.branch_part.clone()
    }

    /// A value reached iii cloud for the check's environment after the check: its plan read
    /// another set of names than iii cloud's plan now (`VALUES_CHANGED`). The times are to the
    /// millisecond: a value saved in the check's own millisecond may be missing from its plan, so
    /// it counts as after.
    pub fn values_changed_since(&self, check_id: &str) -> bool {
        self.find_check(check_id).is_some_and(|c| {
            self.values_saved_at
                .get(&c.environment_id)
                .is_some_and(|at| at.as_str() >= c.checked_at.as_str())
        })
    }

    pub fn find_check(&self, id: &str) -> Option<&Check> {
        self.check
            .iter()
            .chain(self.checks.iter())
            .find(|c| c.id == id)
    }

    /// The compose file `env_id`'s work is on: its newest check's, else none
    /// (the caller falls back to the environment's own). One answer for every
    /// caller; naming a file in a request is how it changes. `current` is the
    /// file iii cloud has for the environment now: when it is not the one the
    /// environment had when that check was made, the file was changed in the
    /// console, and the check's file is not kept (it would undo that change).
    pub fn work_file(&self, env_id: &str, current: Option<&str>) -> Option<String> {
        let c = self.checks.iter().find(|c| c.environment_id == env_id)?;
        // This worker switched the environment after that check: the check's file is
        // kept only while the environment still has the file it was switched to.
        if let Some(switched) = self.env_switched.get(env_id) {
            return (current.is_none() || current == Some(switched.as_str()))
                .then(|| c.manifest.clone())
                .flatten();
        }
        let at_check = self
            .check_sources
            .get(&c.id)
            .and_then(|r| r.compose.as_deref());
        if at_check.is_some() && current.is_some() && at_check != current {
            return None;
        }
        c.manifest.clone()
    }

    /// The environment's file is `file` now (this worker just switched it): a later
    /// change back in the console is seen as a change by `work_file`. What the
    /// older checks were made for (`check_sources`) is left as it was.
    pub fn env_file_is(&mut self, env_id: &str, file: &str) {
        self.env_switched
            .insert(env_id.to_string(), file.to_string());
    }

    /// Keep a check in the history; it is also the environment's latest when `latest`.
    /// A check something still points at (a merge, a hand-off, an open PR, a
    /// deploy of its commit) is never dropped by the cap.
    pub fn put_check_for(&mut self, check: Check, latest: bool) {
        let new = !self.checks.iter().any(|c| c.id == check.id);
        self.checks.retain(|c| c.id != check.id);
        self.checks.insert(0, check.clone());
        // A check made now is of the file the environment has now (a kept check's
        // update is not a new one).
        if new {
            self.env_switched.remove(&check.environment_id);
        }
        // Recorded once, when the check is first kept: a later update of its run is not a new source.
        if let Some(now) = self.checked_for_now(&check.environment_id) {
            self.check_sources.entry(check.id.clone()).or_insert(now);
        }
        let referenced = |s: &State, c: &Check| {
            s.merges.iter().any(|m| m.check_id == c.id)
                || s.handoffs
                    .iter()
                    .chain(&s.ready_fixes)
                    .any(|h| h.check_id.as_deref() == Some(c.id.as_str()))
                // The checks of a hand-off that is still going: its agent's passed run is among them.
                || s.handoffs.iter().any(|h| {
                    c.handoff_id.as_deref() == Some(h.id.as_str()) && handoff_going(h)
                })
                || s.pr.as_ref().is_some_and(|p| p.head_sha == c.commit)
                || s.deploys.iter().any(|d| d.commit.sha == c.commit)
                // The run going is held by this check: pruning it would lose the run's record.
                || c.run.as_ref().is_some_and(|r| r.status == RunStatus::Running)
        };
        let mut kept = 0;
        let all = std::mem::take(&mut self.checks);
        let mut environments = std::collections::BTreeSet::new();
        // What a screen stays on shows the newest check of its environment.
        let mut on_a_screen = |s: &State, c: &Check| {
            let newest = environments.insert(c.environment_id.clone());
            let its_call = s.aside.is_some() && s.environment_id() == Some(&c.environment_id);
            newest && (its_call || s.on_screen.contains_key(&c.environment_id))
        };
        self.checks = all
            .into_iter()
            .filter(|c| {
                kept += 1;
                on_a_screen(self, c) || kept <= MAX_CHECKS || referenced(self, c)
            })
            .collect();
        let kept: std::collections::BTreeSet<&str> =
            self.checks.iter().map(|c| c.id.as_str()).collect();
        self.check_sources
            .retain(|id, _| kept.contains(id.as_str()));
        if latest {
            self.check = Some(check);
        }
    }

    /// What the selected workspace is on now, when it is of environment `env_id`:
    /// `check` reads it when it starts, so a `use` that lands while it runs is not its source.
    pub fn checked_for_now(&self, env_id: &str) -> Option<CheckedFor> {
        let p = self.project.as_ref()?;
        let e = p.environment.as_ref().filter(|e| e.id == env_id)?;
        let w = p.workspace.as_ref();
        Some(CheckedFor {
            source: w.and_then(|w| w.source.clone()),
            source_sha: w.and_then(|w| w.source_sha.clone()),
            workspace: true,
            compose: e.manifest.clone(),
        })
    }

    /// The copy has the folder's commits up to `tip`. Whether it is the one in use.
    pub fn took_from_source(&mut self, copy: &str, tip: &str) -> bool {
        self.worktree_source_sha.insert(copy.into(), tip.into());
        // A copy can be in use on more than one screen.
        for used in self.projects_in_use_mut() {
            let used = used.workspace.as_mut().filter(|w| w.path == copy);
            if let Some(used) = used {
                used.source_sha = Some(tip.into());
            }
        }
        let used = self.project.as_ref().and_then(|p| p.workspace.as_ref());
        used.is_some_and(|w| w.path == copy)
    }

    /// Whether the workspace is on what `check_id` was made for. A check with
    /// no record (or of another environment than the selected one) passes.
    pub fn source_unchanged(&self, check_id: &str) -> bool {
        let (Some(rec), Some(p)) = (self.check_sources.get(check_id), self.project.as_ref()) else {
            return true;
        };
        let (Some(env), Some(check)) = (p.environment.as_ref(), self.find_check(check_id)) else {
            return true;
        };
        if env.id != check.environment_id {
            return true;
        }
        let now = self.checked_for_now(&env.id);
        let Some(now) = now else {
            return true;
        };
        // The compose file is compared in `deploy`, against the cloud's current one:
        // this cache is only as new as the last refresh.
        !rec.workspace || (now.source == rec.source && now.source_sha == rec.source_sha)
    }

    /// Put a used project first; one entry per folder and cloud project.
    pub fn remember_project(&mut self, recent: RecentProject) {
        self.recent_projects
            .retain(|r| !(r.path == recent.path && r.cloud_project_id == recent.cloud_project_id));
        self.recent_projects.insert(0, recent);
        self.recent_projects.truncate(MAX_RECENT_PROJECTS);
    }

    /// Every folder the records name.
    pub fn folders(&self) -> std::collections::HashSet<String> {
        let started = self.worktree_started.keys();
        let started = started.map(|k| k.split('\n').next().unwrap_or_default());
        let own = self.projects_in_use().map(|p| p.path.as_str());
        own.chain(self.recent_projects.iter().map(|r| r.path.as_str()))
            .chain(self.handoffs.iter().map(|h| h.workspace_path.as_str()))
            .chain(self.deploy_origins.values().map(|o| o.path.as_str()))
            .chain(started)
            .chain(self.worktree_base.keys().map(String::as_str))
            .chain(self.worktree_from_head.keys().map(String::as_str))
            .chain(self.worktree_source.keys().map(String::as_str))
            .chain(self.worktree_source_sha.keys().map(String::as_str))
            .chain(self.run_wrote.keys().map(String::as_str))
            .chain(self.run_unrecorded.iter().map(String::as_str))
            .map(str::to_owned)
            .collect()
    }

    pub fn note_compose_file(&mut self, environment: &str, manifest: Option<&str>) {
        let manifest = manifest.unwrap_or_default().to_string();
        self.compose_files.insert(environment.to_string(), manifest);
    }

    /// A deployment made in the console: a manual one this worker did not make
    /// or adopt (a teammate's push deployment is not).
    pub fn from_console(&self, deploy: &Deploy) -> bool {
        deploy.kind == "manual" && !self.worker_deploys.contains(&deploy.id)
    }

    pub fn put_deploy(&mut self, deploy: Deploy) {
        match self.deploys.iter_mut().find(|d| d.id == deploy.id) {
            Some(slot) => *slot = deploy,
            None => self.deploys.insert(0, deploy),
        }
        self.deploys.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        // The newest ones, every one still moving, whatever its project, and what became of each fix in hand.
        let of_fixes = crate::fix::deploys(self);
        let of_fixes: std::collections::BTreeSet<String> =
            of_fixes.into_iter().map(|d| d.id.clone()).collect();
        let mut kept = 0;
        self.deploys.retain(|d| {
            kept += 1;
            kept <= MAX_DEPLOYS || d.is_moving() || of_fixes.contains(&d.id)
        });
        let ids: std::collections::BTreeSet<&str> =
            self.deploys.iter().map(|d| d.id.as_str()).collect();
        self.deploy_origins
            .retain(|id, _| ids.contains(id.as_str()));
    }

    /// The number of a deployment, when it is one of the last ones read.
    pub fn deployment_number(&self, id: &str) -> Option<u64> {
        let deploy = self.deploys.iter().find(|d| d.id == id)?;
        Some(deploy.number)
    }

    pub fn environment_id(&self) -> Option<&str> {
        self.project
            .as_ref()
            .and_then(|p| p.environment.as_ref())
            .map(|e| e.id.as_str())
    }
}

pub struct Store {
    path: PathBuf,
    state: Mutex<State>,
    /// The unreadable `state.json` could not be set aside: never write over it.
    keep_original: bool,
    /// Who hears that a queue of fixes changed.
    hears: Mutex<Option<Hears>>,
    /// For who listens to what is written in the conversations of this machine (`heard`).
    listens: watch::Sender<Listens>,
}

/// The chats of every hand-off this worker keeps, the ready ones too.
pub(crate) fn chats_of_works(state: &State) -> BTreeSet<String> {
    let all = state.handoffs.iter().chain(&state.ready_fixes);
    all.filter_map(|h| h.agent.session_id.clone()).collect()
}

/// Which conversations of this machine this worker has to do with.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Listens {
    /// The ones whose every turn is heard: the chats of the works, and the ones in which this worker spoke of a project.
    pub chats: BTreeSet<String>,
    /// The chats of the works alone.
    pub works: BTreeSet<String>,
    /// `State::has_projects`.
    pub has_projects: bool,
}

fn listens_to(state: &State) -> Listens {
    let works = chats_of_works(state);
    let mut chats = works.clone();
    chats.extend(state.talks.keys().cloned());
    Listens {
        chats,
        works,
        has_projects: state.has_projects,
    }
}

type Hears = Box<dyn Fn(ChangeEvent) + Send>;

impl Store {
    /// Open `<dir>/state.json`. A missing file starts empty. A file that does not parse whole is
    /// loaded section by section: only the sections that do not parse fall back to empty, the
    /// original is kept whole under a dated name, and the reset is recorded in `State::reset`.
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("state.json");
        let (mut state, dropped) = match std::fs::read(&path) {
            Ok(bytes) => match State::load(&bytes) {
                Ok(loaded) => loaded,
                Err(e) => {
                    tracing::error!(error = %e, "state.json does not parse at all");
                    (State::default(), vec!["everything".to_string()])
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (State::default(), vec![]),
            Err(e) => {
                tracing::error!(error = %e, "state.json is unreadable");
                (State::default(), vec!["everything".to_string()])
            }
        };
        crate::queue::adopt(&mut state);
        let mut store = Self {
            path: path.clone(),
            state: Mutex::new(State::default()),
            keep_original: false,
            hears: Mutex::new(None),
            listens: watch::Sender::new(listens_to(&state)),
        };
        if !dropped.is_empty() {
            let file = backup_name(&path);
            // Rename first: it needs no read access and no free space. Copy only when it fails.
            let renamed = std::fs::rename(&path, &file).is_ok();
            let kept = renamed || std::fs::copy(&path, &file).is_ok();
            if kept {
                tracing::error!(file = %file.display(), sections = ?dropped, "records set aside");
            } else {
                // Nothing may be written over what could not be kept: this run stays in memory.
                tracing::error!(sections = ?dropped, "could not keep the unreadable state.json; it is left as it is");
                store.keep_original = true;
            }
            state.reset = Some(StateReset {
                at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                sections: dropped,
                file: if kept {
                    file.display().to_string()
                } else {
                    String::new()
                },
            });
            // Written now, so the next start does not find the same file and keep it again.
            if let Err(e) = store.persist(&state) {
                tracing::warn!(error = %e, "could not write state.json");
                // No state.json left would make the next start begin empty with no word: put the original back.
                if renamed && std::fs::rename(&file, &path).is_ok() {
                    store.keep_original = true;
                    if let Some(r) = state.reset.as_mut() {
                        r.file = String::new();
                    }
                }
            }
        }
        *store.state.lock().unwrap() = state;
        store
    }

    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    pub fn read<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        let mut state = self.state.lock().unwrap();
        state.as_used(false, |state| f(state))
    }

    /// Change the state and persist it atomically.
    pub fn update<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap();
        let queues = crate::queue::seen(&state);
        let ended = state.handoffs.iter().filter(|h| crate::leave::has_ended(h));
        let ended: Vec<String> = ended.map(|h| h.id.clone()).collect();
        let out = state.as_used(true, f);
        crate::leave::close(&mut state.handoffs, &ended);
        if let Err(e) = self.persist(&state) {
            tracing::warn!(error = %e, "could not write state.json");
        }
        let news = crate::queue::news(&queues, &state);
        let listens = listens_to(&state);
        self.listens.send_if_modified(|now| {
            let other = *now != listens;
            *now = listens;
            other
        });
        drop(state);
        if let Some(tell) = self.hears.lock().unwrap().as_ref() {
            news.into_iter().for_each(tell);
        }
        out
    }

    pub(crate) fn listens(&self) -> watch::Receiver<Listens> {
        self.listens.subscribe()
    }

    /// Says to `tell` every change of a queue of fixes, from wherever it comes.
    pub(crate) fn tells(&self, tell: impl Fn(ChangeEvent) + Send + 'static) {
        *self.hears.lock().unwrap() = Some(Box::new(tell));
    }

    /// Change the state only when that reaches the disk: `Err` leaves it as it was, in memory too.
    pub fn save<T, E>(
        &self,
        f: impl FnOnce(&mut State) -> Result<T, E>,
    ) -> std::io::Result<Result<T, E>> {
        let mut state = self.state.lock().unwrap();
        let mut next = state.clone();
        let out = next.as_used(true, f);
        if out.is_ok() {
            self.persist(&next)?;
            *state = next;
        }
        Ok(out)
    }

    fn persist(&self, state: &State) -> std::io::Result<()> {
        if self.keep_original {
            return Err(std::io::Error::other("state.json is left as it is"));
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
        std::fs::rename(&tmp, &self.path)
    }
}
