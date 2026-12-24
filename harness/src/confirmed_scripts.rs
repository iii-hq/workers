//! Which of a project's scripts a person said yes to
//! (`harness::projects::confirm-scripts`).
//!
//! No script runs before a person has seen its command, and a changed command
//! is asked about again. So is one that now runs by itself, in each new
//! worktree or when a chat is archived. The yes is a digest of all that, kept
//! in a private state scope, not in the project's record. The projects' answers
//! carry `confirmed: true` on the scripts that have it, worked out as they are
//! read. A `confirmed` in a record or a request counts for nothing.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::{Project, not_found};
use crate::state::prompt_digest;

pub const CONFIRM_ID: &str = "harness::projects::confirm-scripts";
pub const CONFIRM_DESC: &str = "Internal control-plane, the person's only: they saw these commands of a project's scripts and \
     said yes to them, { project_id, scripts: [{ id, command, on_worktree_create?, on_done? }] }. The \
     command and both flags (absent: false) have to be exactly what the project holds now; \
     otherwise nothing is stored (scripts_changed, with the ids that differ in `scripts`). Answers \
     { project }, whose scripts carry confirmed: true where the yes holds. A change of the command \
     or a flag loses it. person_only for a call that comes from none of the person's own clients \
     (the ADE's pages, the iii apps).";

/// `harness_confirmed_scripts/<project id>`: a [`Confirmed`]. Private, so that
/// no agent's state call says yes for the person.
pub(crate) const SCOPE: &str = "harness_confirmed_scripts";

/// The key an answer's script carries, never a stored one.
const FLAG: &str = "confirmed";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ConfirmScriptsRequest {
    pub project_id: String,
    /// The scripts the person said yes to. The project's others keep what
    /// they have.
    pub scripts: Vec<SeenScript>,
}

/// A script as the person saw it.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct SeenScript {
    pub id: String,
    /// The whole command, as the project's record has it.
    pub command: String,
    /// Whether it runs in each new worktree, as the project's record has it.
    #[serde(default)]
    pub on_worktree_create: bool,
    /// Whether it runs when a chat is archived, as the project's record has it.
    #[serde(default)]
    pub on_done: bool,
}

impl SeenScript {
    /// `script` of a project's record, as a person would see it.
    fn of(script: &Value) -> Option<Self> {
        Some(Self {
            id: script["id"].as_str()?.to_string(),
            command: script["command"].as_str()?.to_string(),
            on_worktree_create: script["on_worktree_create"] == json!(true),
            on_done: script["on_done"] == json!(true),
        })
    }

    fn digest(&self) -> String {
        let covered = json!([self.command, self.on_worktree_create, self.on_done]);
        prompt_digest(&covered.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmScriptsResponse {
    pub project: Project,
}

/// The digests of what a person said yes to, by script id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Confirmed {
    project_id: String,
    scripts: BTreeMap<String, String>,
}

impl Confirmed {
    fn has(&self, script: &Value) -> bool {
        SeenScript::of(script).is_some_and(|now| self.scripts.get(&now.id) == Some(&now.digest()))
    }

    /// Drop every yes `project` has no such script for any more.
    fn keep_only(&mut self, project: &Project) {
        let kept = project.scripts.iter().filter(|script| self.has(script));
        let kept: Vec<String> = kept
            .filter_map(|script| script["id"].as_str().map(str::to_string))
            .collect();
        self.scripts.retain(|id, _| kept.contains(id));
    }
}

/// Keep the person's yes. Answers the projects' revision, and the project as
/// its record has it with the yeses marked.
pub(crate) async fn confirm(
    deps: &Deps,
    request: ConfirmScriptsRequest,
) -> Result<(u64, Project), HarnessError> {
    if !by_a_person() {
        return Err(HarnessError::rejected(
            "person_only",
            "Only a person can say yes to a script's command: this call comes from an agent's \
             turn, a program or a command. Ask the person to confirm it in the project's settings.",
            json!({}),
        ));
    }
    let file_path = deps.cfg().await.projects_file_path.clone();
    let document = deps.projects.list(&file_path).await?;
    let mut project = document
        .projects
        .into_iter()
        .find(|project| project.id == request.project_id)
        .ok_or_else(|| not_found(&request.project_id))?;
    let held: Vec<SeenScript> = project.scripts.iter().filter_map(SeenScript::of).collect();
    let changed: Vec<&str> = request
        .scripts
        .iter()
        .filter(|seen| !held.contains(seen))
        .map(|seen| seen.id.as_str())
        .collect();
    if !changed.is_empty() {
        return Err(HarnessError::rejected(
            "scripts_changed",
            "These scripts changed since they were shown. Look at their commands again.",
            json!({ "scripts": changed }),
        ));
    }
    write(deps, &project.id, |confirmed| {
        for seen in &request.scripts {
            confirmed.scripts.insert(seen.id.clone(), seen.digest());
        }
        confirmed.keep_only(&project);
    })
    .await?;
    mark(deps, std::slice::from_mut(&mut project)).await;
    Ok((document.revision, project))
}

/// The person's own clients, by the name each one connects to the engine as:
/// what comes before a device's id, if it has one, and eight hexadecimal
/// digits. The same list as iii-cloud's (`screen.rs`).
const CLIENTS: [(&str, bool); 4] = [
    // Every page of the ADE, in a browser or an app (`iii-browser-sdk`).
    ("browser:", false),
    // The iii apps.
    ("ide-android-", true),
    ("ide-apple-", true),
    ("iii-desktop-", false),
];

/// Whether this call comes from one of the person's own clients. The engine
/// puts the name a connection registered with on each of its calls; `iii call`
/// is `iii-cli:call`, and a program that names itself nothing `<host>:<pid>`.
/// Whatever has another name, or none, is no person.
fn by_a_person() -> bool {
    let ctx = iii_sdk::current_invocation();
    let caller = ctx.as_ref().and_then(|ctx| ctx.caller.as_ref());
    let name = caller.and_then(|caller| caller.worker_name.as_deref());
    name.is_some_and(is_client) && !crate::functions::send::is_automated(ctx.as_ref())
}

fn is_client(name: &str) -> bool {
    let random =
        |end: &str| end.len() == 8 && end.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let device = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric());
    CLIENTS.iter().any(|(start, has_device)| {
        name.strip_prefix(start).is_some_and(|rest| {
            if *has_device {
                rest.split_once('-')
                    .is_some_and(|(id, end)| device(id) && random(end))
            } else {
                random(rest)
            }
        })
    })
}

/// Put `confirmed: true` on every script a person said yes to, and take any
/// other `confirmed` off. When the store can't be read, none has it.
pub(crate) async fn mark(deps: &Deps, projects: &mut [Project]) {
    let mut any = false;
    for script in projects.iter_mut().flat_map(|p| &mut p.scripts) {
        any = true;
        if let Some(script) = script.as_object_mut() {
            script.remove(FLAG);
        }
    }
    if !any {
        return;
    }
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let rows = match crate::state::list_values::<Confirmed>(&deps.iii, SCOPE, timeout_ms).await {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "the confirmed scripts can't be read: none counts as confirmed");
            return;
        }
    };
    for project in projects {
        let Some(confirmed) = rows.iter().find(|row| row.project_id == project.id) else {
            continue;
        };
        for script in &mut project.scripts {
            if confirmed.has(script) {
                script[FLAG] = json!(true);
            }
        }
    }
}

/// After a write of the project's scripts: a changed and a removed script lose
/// their yes, for good. Best effort: a yes left behind counts only for the very
/// script the person saw.
pub(crate) async fn forget_changed(deps: &Deps, project: &Project) {
    let pruned = write(deps, &project.id, |confirmed| confirmed.keep_only(project)).await;
    if let Err(error) = pruned {
        tracing::warn!(project = %project.id, %error, "could not drop the yes to changed scripts");
    }
}

/// A deleted project takes its yeses with it. Best effort: its id never comes
/// back.
pub(crate) async fn forget_project(deps: &Deps, project_id: &str) {
    let dropped = write(deps, project_id, |confirmed| confirmed.scripts.clear()).await;
    if let Err(error) = dropped {
        tracing::warn!(project = %project_id, %error, "could not drop the yes to a deleted project's scripts");
    }
}

/// Change a project's row under compare-and-set. An empty one is no row.
async fn write(
    deps: &Deps,
    project_id: &str,
    change: impl Fn(&mut Confirmed),
) -> Result<(), HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    for _ in 0..8 {
        let current = crate::state::state_get(&deps.iii, SCOPE, project_id, timeout_ms).await?;
        // A row this harness can't read confirms nothing.
        let mut row: Confirmed = serde_json::from_value(current.clone()).unwrap_or_default();
        row.project_id = project_id.to_string();
        change(&mut row);
        let next = if row.scripts.is_empty() {
            Value::Null
        } else {
            json!(row)
        };
        if next == current {
            return Ok(());
        }
        let expected = (!current.is_null()).then_some(current);
        let lost =
            crate::state::cas_value(&deps.iii, SCOPE, project_id, expected, next, timeout_ms)
                .await?;
        if lost.is_none() {
            return Ok(());
        }
    }
    Err(HarnessError::State(format!(
        "the confirmed scripts of {project_id} kept changing"
    )))
}

#[cfg(test)]
#[path = "confirmed_scripts_tests.rs"]
pub(crate) mod tests;
