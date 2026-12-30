//! "Fix ready" (§6.2.5): an agent finished a fix and only the person puts it live, so it waits
//! for them in Needs you, as one `action_required` of that work.
//!
//! The `fixes` table says how a fix goes, and the memory of the link says what is live. The items
//! follow the two: [`fixes`] leaves open exactly what waits now, however many times it runs, so a
//! restart in the middle neither loses an item nor raises it twice.

use std::collections::HashSet;
use std::sync::Arc;

use iii_activity::{
    AttentionAction, AttentionOpen, AttentionRecord, AttentionSeverity, AttentionState,
    AttentionSubject, Authority, CallerCheck, IIICLOUD_REFERENCE, Origin, now_ms,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{action, close_and_tell, item};
use crate::ctx::Ctx;
use crate::federation::cloud::{self, Environment};
use crate::federation::fixes::{self as worker, Changed, Commits, Press};
use crate::ingest::{ATTENTION, Emit};
use crate::store::rows;
use crate::types::{AttentionEvent, AttentionPutLiveRequest};

/// What the id of the item of a fix begins with.
pub const PREFIX: &str = "control-plane:fix:";
/// The type of the item's subject. Only a `function_id` leaves the machine.
const SUBJECT: &str = "fix";
/// Why an item closed when what broke is live again and the fix is not needed: it stays closed.
const LIVE_AGAIN: &str = "live_again";
/// The answer that asks the agent to check the fix again, and why the item closed then.
pub(super) const CHECK_AGAIN: &str = "check_again";
/// How long the agent has to begin, before a refusal it was asked about waits for the person again.
const BEGINS_MS: i64 = 2 * 60_000;

/// A fix that is ready and waits for the person.
struct Ready {
    activity: String,
    project: Option<String>,
    environment: String,
    about: String,
    deployment: Option<String>,
    /// The number of that deployment.
    number: Option<u32>,
    incident: Option<String>,
    files: u32,
    commit: String,
    /// `found` or `not_found`, as the agent said it. `None`: nobody said.
    cause: Option<String>,
    /// Why it was refused, when the person tried already.
    refused: Option<String>,
    /// How many ready fixes go up with it.
    carries: u32,
    /// "Do it for me": its button leads to the review on the cloud's page.
    review: bool,
    /// The person's commits that go live with it, and the ones that stay in their folder.
    commits: Option<Commits>,
    leaves_out: Option<Commits>,
    /// Its main change in its agent's words, and how many more. `None`: the agent told of none.
    changed: Option<String>,
}

/// What an item knows of its fix, in its subject. Never in its id, which leaves the machine: iii
/// cloud is not told which deployment or incident the work is about.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Of {
    environment: String,
    about: String,
    commit: String,
    /// The number of what was live when it was raised.
    live: Option<u32>,
    /// The fix, as its chat was called while it was at work: "Fix #8 · production". One chat takes many
    /// fixes and goes by the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

/// The name of the fix that an item is about, from the item's subject.
pub(crate) fn name_of(subject: &Value) -> Option<String> {
    let value = subject["value"]
        .as_str()
        .filter(|_| subject["type"] == SUBJECT)?;
    serde_json::from_str::<Of>(value).ok()?.name
}

struct Raised {
    id: String,
    activity: String,
    state: String,
    title: String,
    description: String,
    /// The buttons, as they are stored.
    actions: String,
    closed_at: i64,
    why: Option<String>,
    of: Of,
}

impl Raised {
    /// Its button puts it live, with nothing before that.
    fn deploys(&self) -> bool {
        let actions: Vec<Value> = serde_json::from_str(&self.actions).unwrap_or_default();
        actions.iter().any(|a| a["id"] == "deploy")
    }
}

impl Ready {
    fn has(&self, item: &Raised) -> bool {
        self.activity == item.activity
            && self.environment == item.of.environment
            && self.about == item.of.about
    }

    /// The deployment that put right what broke, when it was not this fix. One of `ours` is another fix of
    /// this machine that went up while this one was at work: it ends nothing.
    fn live_again(
        &self,
        seen: &[Environment],
        before: Option<u32>,
        ours: &HashSet<String>,
    ) -> Option<u32> {
        let environment = seen.iter().find(|e| e.id == self.environment)?;
        let live = environment.current.as_ref()?;
        let newest = environment.latest.as_ref();
        // Newer than what was live when the fix began to wait; at first, the newest of all.
        let newer = before.map_or(newest.is_some_and(|d| d.id == live.id), |n| live.number > n)
            && !ours.contains(&live.id);
        let over = if let Some(failed) = &self.deployment {
            // The same one, on a retry; else any that came after it.
            live.id == *failed || newer && !live.rollback && newest.is_none_or(|d| d.id != *failed)
        } else {
            let sick = |kind: &str| matches!(kind, "crash_loop" | "start_failed");
            self.incident.is_some()
                && newer
                && !live.rollback
                && environment.health.as_deref() == Some("healthy")
                && !environment.needs.iter().any(|n| sick(&n.kind))
        };
        over.then_some(live.number)
    }

    /// Commits of the person's that never went up: there was nothing to fix.
    fn unpublished(&self) -> bool {
        self.about == "unpublished"
    }

    fn environment<'a>(&self, seen: &'a [Environment]) -> Option<&'a Environment> {
        seen.iter().find(|e| e.id == self.environment)
    }

    /// The words of the worker's own title of the chat, by what goes. None while the environment's name is not known.
    fn name(&self, seen: &[Environment]) -> Option<String> {
        let place = &self.environment(seen)?.name;
        let what = match self.number {
            Some(number) => format!("Fix #{number}"),
            None if self.unpublished() && self.commits.is_some() => "Publish commits".to_owned(),
            None if self.unpublished() => "Prepare the deploy".to_owned(),
            None if self.incident.is_some() => "Fix the live app".to_owned(),
            None if self.deployment.is_some() => return None,
            None => "Fix errors".to_owned(),
        };
        Some(format!("{what} · {place}"))
    }

    /// The person's commits that go, by the name of the newest.
    fn commits(&self) -> Option<String> {
        let commits = self.commits.as_ref()?;
        let name = commits.names.first()?;
        Some(match commits.count {
            0 | 1 => name.clone(),
            n => format!("{name} and {} more", n - 1),
        })
    }

    /// The person's commits that stay behind, in the words of the review on the cloud's page.
    fn leaves_out(&self) -> Option<String> {
        let left = self.leaves_out.as_ref()?;
        let names = left.names.join(", ");
        Some(match left.count.saturating_sub(left.names.len()) {
            _ if left.count < 2 => format!("Leaves out your commit {names}, not on GitHub yet."),
            0 => format!(
                "Leaves out your {} commits, not on GitHub yet: {names}.",
                left.count
            ),
            more => format!(
                "Leaves out your {} commits, not on GitHub yet: {names} and {more} more.",
                left.count
            ),
        })
    }

    fn title(&self) -> String {
        let what = match self.unpublished() {
            true => "Ready to deploy",
            false => "Fix ready",
        };
        if let Some(commits) = self.commits().filter(|_| self.unpublished()) {
            return format!("{what} · {commits}");
        }
        match self.files {
            0 => what.to_owned(),
            1 => format!("{what} · 1 file"),
            n => format!("{what} · {n} files"),
        }
    }

    /// What the person gets when they deploy it, and no more than the agent is sure of.
    fn description(&self, seen: &[Environment]) -> String {
        let environment = self.environment(seen);
        if let Some(code) = &self.refused {
            return refusal(code, environment.and_then(|e| e.branch.as_deref())).words();
        }
        let place = environment.map_or("iii cloud", |e| &e.name);
        let says = self.once_deployed(place);
        // What goes up of the person's is named in the title.
        let changed = self.changed.as_ref().filter(|_| !self.unpublished());
        let says = match changed {
            Some(changed) => format!("{changed}. {says}"),
            None => says,
        };
        let left = self.leaves_out().map(|left| format!(" {left}"));
        format!("{says}{}", left.unwrap_or_default())
    }

    fn once_deployed(&self, place: &str) -> String {
        if self.unpublished() {
            let says = match self.commits {
                _ if self.review => {
                    format!("Its review says what changes in {place} before anything goes live.")
                }
                Some(_) => format!("Deploy it to put your commits live in {place}."),
                None => format!("Deploy it to put the change live in {place}."),
            };
            return format!("Checked on this machine. {says}");
        }
        let gain = match self.deployment {
            Some(_) => format!("get your change live in {place}"),
            None => format!("get {place} working again"),
        };
        match self.cause.as_deref() {
            Some("not_found") => {
                format!("Checked, but the cause wasn't found. Deploying it may not {gain}.")
            }
            // Nobody said that what broke is what this fixes.
            None if self.deployment.is_none() => {
                format!("Checked on this machine. Deploy it to put the change live in {place}.")
            }
            _ => format!("Checked on this machine. Deploy it to {gain}."),
        }
    }

    fn actions(&self) -> Vec<AttentionAction> {
        let next = self.refused.as_deref().map(|code| refusal(code, None).next);
        let deploy = match self.carries {
            _ if self.unpublished() => "Deploy".to_owned(),
            0 => "Deploy the fix".to_owned(),
            1 => "Deploy both fixes".to_owned(),
            n => format!("Deploy {} fixes", n + 1),
        };
        let first = match next {
            Some(Next::CheckAgain) => Some(action(
                CHECK_AGAIN,
                "Ask to check it again",
                Some("primary"),
            )),
            Some(Next::Nothing) => None,
            Some(Next::Deploy) | None if self.review => Some(AttentionAction {
                open: Some(AttentionOpen {
                    page_id: "iii-cloud".into(),
                    context: json!({ "at": "deploy", "env": self.environment }),
                }),
                ..action("review", "Review and deploy", Some("primary"))
            }),
            Some(Next::Deploy) | None => Some(action("deploy", &deploy, Some("primary"))),
        };
        first
            .into_iter()
            .chain([action("dismiss", "Dismiss", None)])
            .collect()
    }

    fn record(&self, seen: &[Environment], live: Option<u32>, now: i64) -> AttentionRecord {
        let of = Of {
            environment: self.environment.clone(),
            about: self.about.clone(),
            commit: self.commit.clone(),
            live,
            name: self.name(seen),
        };
        AttentionRecord {
            created_at: now,
            subject: Some(AttentionSubject {
                kind: SUBJECT.into(),
                value: json!(of).to_string(),
                words: None,
                words_cut: false,
            }),
            ..item(
                format!("{PREFIX}{}", uuid::Uuid::new_v4().simple()),
                Some(self.activity.clone()),
                "action_required",
                AttentionSeverity::Warning,
                self.title(),
                self.description(seen),
                self.actions(),
            )
        }
    }
}

/// What the person can do about a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// The check no longer holds, or the agent is who can solve it.
    CheckAgain,
    /// Deploy again, once what the words say is done.
    Deploy,
    Nothing,
}

/// A refusal of a deploy: what happened, and what to do.
struct Refusal {
    /// With `CheckAgain`, only what happened: the agent is told the same.
    said: String,
    next: Next,
}

impl Refusal {
    fn words(&self) -> String {
        match self.next {
            Next::CheckAgain => format!("{} {ASK}", self.said),
            _ => self.said.clone(),
        }
    }
}

/// Every code the `iii-cloud` worker refuses a deploy with, and this control plane's own. None is
/// shown: one that is not here is a refusal the agent looks at.
fn refusal(code: &str, branch: Option<&str>) -> Refusal {
    use Next::{CheckAgain, Deploy, Nothing};
    let (said, next) = match code {
        "main_moved" => {
            let branch = branch.unwrap_or("The branch it goes into");
            return Refusal {
                said: format!("{branch} changed since the check."),
                next: CheckAgain,
            };
        }
        "not_ready" => ("It was checked before the last change.", CheckAgain),
        "values_changed" => ("A setting changed since the check.", CheckAgain),
        "source_changed" => (
            "The project's source or compose file changed since the check.",
            CheckAgain,
        ),
        "plan_changed" => (
            "What iii cloud would create changed since the check.",
            CheckAgain,
        ),
        "pr_head_changed" => ("The pull request changed since the check.", CheckAgain),
        "no_pull_request" | "now_production" | "merge_first" => (
            "How this environment is deployed changed since the check.",
            CheckAgain,
        ),
        "pr_not_mergeable" => ("GitHub can't merge the pull request.", CheckAgain),
        "wrong_worktree" => (
            "The agent's copy of the code is on another branch now.",
            CheckAgain,
        ),
        "no_project" => (
            "The agent's copy of the code lost its project in iii cloud.",
            CheckAgain,
        ),
        "invalid_input" => ("It isn't clear which change this would deploy.", CheckAgain),
        "deploy_busy" => (
            "Another deployment is on its way. Try again when it ends.",
            Deploy,
        ),
        "push_still_running" => (
            "It is on its way already, and what iii cloud would create changed since the check. Look at it in iii cloud before you try again.",
            Deploy,
        ),
        "push_unknown" => (
            "GitHub didn't say if it took the change. Look at the deployments in iii cloud before you try again.",
            Deploy,
        ),
        "push_refused" => (
            "GitHub refused the push. Check that you can push to this repository, then try again.",
            Deploy,
        ),
        "own_branch_taken" => (
            "GitHub already has a branch with this environment's name. Choose the environment's branch in iii cloud, then try again.",
            Deploy,
        ),
        "branch_not_moved" => (
            "iii cloud didn't change the environment's branch. Try again, or choose the branch in iii cloud.",
            Deploy,
        ),
        "gh_not_logged_in" => (
            "This machine is signed out of GitHub. Run gh auth login in a terminal, then try again.",
            Deploy,
        ),
        "gh_failed" => ("GitHub didn't answer as it should. Try again.", Deploy),
        "git_failed" => (
            "Git couldn't read the repository on this machine. Try again.",
            Deploy,
        ),
        "tool_missing" => (
            "Git or the GitHub CLI isn't installed on this machine. Install it, then try again.",
            Deploy,
        ),
        "signed_out" | "sign_in_required" => (
            "This machine is signed out of iii cloud. Sign in, then try again.",
            Deploy,
        ),
        "key_rejected" => (
            "iii cloud didn't accept this machine's key. Sign in again, then try again.",
            Deploy,
        ),
        "browser_session_only" => (
            "An API key can't do this. Sign in to iii cloud with the browser, then try again.",
            Deploy,
        ),
        "forbidden" | "no_access" => (
            "Your role in iii cloud can't deploy this. Ask an Owner or Admin of the team.",
            Deploy,
        ),
        "vault_unavailable" => (
            "This machine's secret store didn't answer. Nothing changed: try again.",
            Deploy,
        ),
        "worker_missing" => (
            "The iii-cloud worker isn't running on this machine. Nothing changed: start it, then try again.",
            Deploy,
        ),
        "worker_silent" => (
            "The iii-cloud worker on this machine didn't answer. Nothing changed: try again.",
            Deploy,
        ),
        // It may have gone: asked again, the worker answers with the same deployment.
        "no_answer" | "cloud_unreachable" | "invocation_stopped" => (
            "iii cloud didn't say if it took it. It's safe to try again.",
            Deploy,
        ),
        "cloud_error" | "idempotency_key_reused" => {
            ("iii cloud had a problem. Try again in a moment.", Deploy)
        }
        "failed" => ("This machine couldn't save the request. Try again.", Deploy),
        "project_deleted" | "environment_deleted" => (
            "It isn't in iii cloud any more, so there is nowhere to deploy it.",
            Nothing,
        ),
        _ => (OTHER, CheckAgain),
    };
    Refusal {
        said: said.into(),
        next,
    }
}

const OTHER: &str = "iii cloud didn't take it.";
const ASK: &str = "Ask the agent to check it again.";

fn ready(conn: &Connection) -> rusqlite::Result<Vec<Ready>> {
    conn.prepare_cached(
        "SELECT f.activity_id, a.project_id, f.environment_id, f.about, f.deployment_id, f.incident_id,
                COALESCE(json_extract(f.last, '$.files'), 0), COALESCE(json_extract(f.last, '$.commit'), ''),
                json_extract(f.last, '$.cause'), json_extract(f.last, '$.deploy.why'),
                COALESCE(json_array_length(f.last, '$.carries'), 0),
                json_extract(f.last, '$.deployment_number'), COALESCE(json_extract(f.last, '$.review'), 0),
                json_extract(f.last, '$.commits'), json_extract(f.last, '$.leaves_out'),
                COALESCE(json_extract(f.last, '$.handoff_id'), '')
         FROM fixes f JOIN activities a ON a.id = f.activity_id
         WHERE f.closed_at IS NULL AND json_extract(f.last, '$.state') = 'ready'
           AND COALESCE(json_extract(f.last, '$.deploy.state'), 'refused') = 'refused'",
    )?
    .query_map([], |r| {
        let commits = |at: usize| -> rusqlite::Result<Option<Commits>> {
            let text: Option<String> = r.get(at)?;
            Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
        };
        Ok(Ready {
            activity: r.get(0)?,
            project: r.get(1)?,
            environment: r.get(2)?,
            about: r.get(3)?,
            deployment: r.get(4)?,
            incident: r.get(5)?,
            files: r.get(6)?,
            commit: r.get(7)?,
            cause: r.get(8)?,
            refused: r.get(9)?,
            carries: r.get(10)?,
            number: r.get(11)?,
            review: r.get(12)?,
            commits: commits(13)?,
            leaves_out: commits(14)?,
            changed: Changed::of(conn, &r.get::<_, String>(15)?)?.in_a_line(),
        })
    })?
    .collect()
}

/// The deployments that are a fix of this machine.
fn deployed(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    conn.prepare_cached(
        "SELECT json_extract(last, '$.deploy.deployment_id') FROM fixes
          WHERE json_extract(last, '$.deploy.deployment_id') IS NOT NULL",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

/// The items of the fixes, the newest first.
fn raised(conn: &Connection) -> rusqlite::Result<Vec<Raised>> {
    conn.prepare_cached(
        "SELECT id, COALESCE(activity_id, ''), state, COALESCE(title, ''), COALESCE(description, ''),
                COALESCE(actions, ''), COALESCE(resolved_at, 0),
                CASE WHEN json_valid(resolved_by) THEN json_extract(resolved_by, '$.reason') END,
                CASE WHEN json_valid(subject) THEN json_extract(subject, '$.value') END
         FROM attention WHERE source = 'control-plane' AND substr(id, 1, ?2) = ?1
         ORDER BY created_at DESC, rowid DESC",
    )?
    .query_map(params![PREFIX, PREFIX.len() as i64], |r| {
        let of: Option<String> = r.get(8)?;
        Ok(Raised {
            id: r.get(0)?,
            activity: r.get(1)?,
            state: r.get(2)?,
            title: r.get(3)?,
            description: r.get(4)?,
            actions: r.get(5)?,
            closed_at: r.get(6)?,
            why: r.get(7)?,
            of: of
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
        })
    })?
    .collect()
}

/// Leaves open exactly the fixes that wait for the person.
pub async fn fixes(ctx: &Ctx) {
    let waiting = ctx.store.with_conn(ready).unwrap_or_default();
    // Read before the transaction: the memory of the link reads the store too.
    let mut projects: Vec<String> = waiting.into_iter().filter_map(|f| f.project).collect();
    projects.sort();
    projects.dedup();
    let seen: Vec<Environment> = projects
        .iter()
        .filter_map(|project| cloud::of(ctx, project))
        .flat_map(|status| status.folders)
        .flat_map(|folder| folder.projects)
        .flat_map(|project| project.environments)
        .collect();
    let events = ctx
        .store
        .with_tx(|conn| settle(conn, &seen, now_ms()))
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "the fixes that wait for the person were not read");
            vec![]
        });
    if !events.is_empty() {
        let emit = |event| Emit {
            function: ATTENTION,
            payload: json!(event),
        };
        ctx.send(events.into_iter().map(emit).collect()).await;
    }
}

fn settle(
    conn: &Connection,
    seen: &[Environment],
    now: i64,
) -> rusqlite::Result<Vec<AttentionEvent>> {
    let ready = ready(conn)?;
    let raised = raised(conn)?;
    let ours = deployed(conn)?;
    let mut events = vec![];
    let mut tell = |id: &str, op: &str, cp_rev: i64| {
        events.push(AttentionEvent {
            item_id: id.to_owned(),
            op: op.into(),
            cp_rev,
            kind: "action_required".into(),
            severity: "warning".into(),
        });
    };
    for item in raised.iter().filter(|i| i.state == "open") {
        let fix = ready.iter().find(|f| f.has(item));
        let again = fix.and_then(|f| f.live_again(seen, item.of.live, &ours));
        if let (Some(fix), None) = (fix, again) {
            // The link was not read yet, as after a restart: nothing new to say.
            if live_in(seen, fix).is_none() && fix.refused.is_none() {
                continue;
            }
            let now_says = fix.record(seen, item.of.live.or_else(|| live_in(seen, fix)), now);
            let (subject, actions) = (json!(now_says.subject), rows::json_text(&now_says.actions));
            if (&item.title, &item.description, &item.actions)
                != (&now_says.title, &now_says.description, &actions)
                || subject["value"] != json!(json!(item.of).to_string())
            {
                let rev = rows::next_rev(conn)?;
                conn.execute(
                    "UPDATE attention SET title = ?2, description = ?3, subject = ?4, cp_rev = ?5, actions = ?6
                     WHERE id = ?1",
                    params![item.id, now_says.title, now_says.description, subject.to_string(), rev, actions],
                )?;
                tell(&item.id, "set", rev);
            }
            continue;
        }
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET state = 'resolved', resolved_at = ?2, resolved_by = ?3, cp_rev = ?4,
                    title = COALESCE(?5, title) WHERE id = ?1",
            params![item.id, now, closed_by(again).to_string(), rev, again.map(live_again_title)],
        )?;
        tell(&item.id, "clear", rev);
    }
    for fix in &ready {
        let last = raised.iter().find(|i| fix.has(i));
        // Put aside by the person, or not needed any more: until the agent makes another commit.
        // Asked to check it again, the agent takes a moment to begin.
        let over = |i: &Raised| {
            let begins = fix.refused.is_some() && now - i.closed_at < BEGINS_MS;
            i.of.commit == fix.commit
                && (i.state == "dismissed"
                    || i.why.as_deref() == Some(LIVE_AGAIN)
                    || i.why.as_deref() == Some(CHECK_AGAIN) && begins)
        };
        if last.is_some_and(|i| i.state == "open" || over(i)) {
            continue;
        }
        let again = fix.live_again(seen, last.and_then(|i| i.of.live), &ours);
        let mut record = fix.record(seen, live_in(seen, fix), now);
        // The same work waits again, as after a refusal: one fix is one item.
        if let (Some(i), None) = (last.filter(|i| i.of.commit == fix.commit), again) {
            let rev = rows::next_rev(conn)?;
            conn.execute(
                "UPDATE attention SET state = 'open', created_at = ?2, resolved_at = NULL, resolved_by = NULL,
                        title = ?3, description = ?4, cp_rev = ?5, actions = ?6 WHERE id = ?1",
                params![i.id, now, record.title, record.description, rev, rows::json_text(&record.actions)],
            )?;
            tell(&i.id, "set", rev);
            continue;
        }
        let rev = rows::next_rev(conn)?;
        if let Some(number) = again {
            // It was over before anybody was told: kept closed, so nothing raises it later.
            record.title = live_again_title(number);
            record.state = AttentionState::Resolved;
            record.resolved_at = Some(now);
            record.resolved_by = Some(closed_by(again));
        } else {
            tell(&record.id, "set", rev);
        }
        rows::attention_put(conn, &record, rev)?;
    }
    Ok(events)
}

fn live_in(seen: &[Environment], fix: &Ready) -> Option<u32> {
    let environment = seen.iter().find(|e| e.id == fix.environment)?;
    environment.current.as_ref().map(|live| live.number)
}

fn live_again_title(number: u32) -> String {
    format!("Live again since #{number}")
}

fn closed_by(again: Option<u32>) -> Value {
    match again {
        Some(number) => json!({ "type": "system", "reason": LIVE_AGAIN, "deployment": number }),
        None => json!({ "type": "system", "reason": "no_longer_waits" }),
    }
}

fn item_of(ctx: &Ctx, id: &str) -> Option<Raised> {
    let all = ctx.store.with_conn(raised).unwrap_or_default();
    all.into_iter().find(|i| i.id == id)
}

fn refused(reason: &str, message: &str) -> Value {
    json!({ "status": "refused", "message": message, "reason": reason })
}

/// The `iii-cloud` worker keeps both presses for the person, and sees only this worker: who asks is told here.
fn no(error: iii_sdk::Error) -> Value {
    match error {
        iii_sdk::Error::Remote { code, message, .. } => refused(&code, &message),
        error => refused("failed", &error.to_string()),
    }
}

/// The person's "Ask to check it again", from the item. An agent answers many items for the person, in a
/// conversation of theirs, but never this one: it would renew what a fix may do with no OK.
pub(super) async fn check_again(ctx: &Arc<Ctx>, id: &str, by: &Authority) -> Value {
    let why = "Only the person asks to check it again.";
    if let Err(error) = crate::authority::person_here(ctx, why).await {
        return no(error);
    }
    let press = match crate::authority::on_the_page() {
        true => Press::Page,
        false => Press::Other,
    };
    let asked = match item_of(ctx, id) {
        Some(item) => ask_again(ctx, &item, by, press).await,
        None => Err("not_ready"),
    };
    match asked {
        Ok(()) => json!({ "status": "completed" }),
        Err("not_ready") => refused("not_ready", "It doesn't wait for this any more."),
        Err(reason) => refused(
            reason,
            "The agent's chat didn't take the message. Open the chat to see why.",
        ),
    }
}

/// The same press in iii cloud, of the fix the browser names. Pressed again, it is on its way already.
pub(crate) async fn check_fix(
    ctx: &Arc<Ctx>,
    activity: &str,
    (environment, about): (&str, &str),
    by: &Authority,
    press: Press,
) -> Result<(), &'static str> {
    let mut all = ctx.store.with_conn(raised).unwrap_or_default().into_iter();
    let its = |i: &Raised| {
        i.activity == activity && i.of.environment == environment && i.of.about == about
    };
    match all.find(its) {
        Some(item) if item.state == "open" => ask_again(ctx, &item, by, press).await,
        Some(item) if item.why.as_deref() == Some(CHECK_AGAIN) => Ok(()),
        _ => Err("not_ready"),
    }
}

/// After a refusal the agent can solve: the `iii-cloud` worker tells it why, and the fix waits for the
/// person again when it is ready.
async fn ask_again(
    ctx: &Arc<Ctx>,
    item: &Raised,
    by: &Authority,
    press: Press,
) -> Result<(), &'static str> {
    if !item.actions.contains(&json!(CHECK_AGAIN).to_string()) {
        return Err("not_ready");
    }
    let why = item.description.trim_end_matches(ASK).trim_end();
    let of = (&*item.activity, &*item.of.environment, &*item.of.about);
    worker::check_again(ctx, of, why, press).await?;
    let mut asked = json!(by);
    asked["reason"] = json!(CHECK_AGAIN);
    close_and_tell(ctx, &item.id, &asked, "resolved").await;
    Ok(())
}

/// What the agent that pressed the button tells the person: the answer comes seconds after the press, with the deploy
/// still on its way, and "completed" alone read as live (D-234).
fn on_its_way(name: Option<&str>) -> String {
    // What takes up commits of the person's has a name that is no fix's.
    let what = name
        .filter(|name| name.starts_with("Fix "))
        .map_or_else(|| "It".to_owned(), |name| format!("“{name}”"));
    format!(
        "{what} is going live now. Its deploy has only begun: it is not live yet, and may still fail. How it ends shows in Activity on this machine, and in My work in iii cloud."
    )
}

const ONLY_YOU_DEPLOY: &str = "Only the person puts a fix live, or the agent of a conversation they opened when they ask for it there in their own words. The agent of a fix never does: the person writes \"Deploy the fix\" in its chat, and that is the press, or they press it in Activity on this machine, or in iii cloud.";

/// "Deploy the fix", from the item: the person's, on the screen or in words to the agent of their conversation.
pub(super) async fn deploy(ctx: &Arc<Ctx>, id: &str, by: &Authority) -> Value {
    if let Err(error) = crate::authority::person_or_their_agent(ctx, ONLY_YOU_DEPLOY).await {
        return no(error);
    }
    press(ctx, item_of(ctx, id), None, by).await
}

/// The same press, by the words the person typed in the chat of that very fix. Its agent has no such power, whoever
/// opened the chat: the `iii-cloud` worker hears them before the agent does, with the harness's word that the person
/// typed them, and nobody else calls this. The commit is the one that was ready then.
pub(crate) async fn said_in_its_chat(
    ctx: &Arc<Ctx>,
    req: &AttentionPutLiveRequest,
) -> Result<Value, iii_sdk::Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    // The turn that brought the words may have hidden the fix: the item is as the worker has it now.
    if let Err(code) = cloud::read_fixes(ctx).await {
        return Ok(refused(code, &refusal(code, None).words()));
    }
    fixes(ctx).await;
    let place = worker::conversation_of(ctx, &req.handoff_id).and_then(|(activity, _)| {
        let (environment, about) = worker::place_of(ctx, &activity, &req.handoff_id)?;
        Some((activity, environment, about))
    });
    let its = |i: &Raised| {
        place
            .as_ref()
            .is_some_and(|(activity, environment, about)| {
                i.activity == *activity && i.of.environment == *environment && i.of.about == *about
            })
            && i.of.commit == req.commit
    };
    let mut all = ctx.store.with_conn(raised).unwrap_or_default();
    all.retain(its);
    // One that is on its way already is closed, and asked for again it is on its way still.
    let open = all.iter().position(|i| i.state == "open").unwrap_or(0);
    if all.is_empty() {
        return Ok(refused("not_ready", NOT_SHOWN));
    }
    let item = all.swap_remove(open);
    if item.state == "open" && !item.deploys() {
        // Its review comes first, or its agent has to check it again: the item says which.
        return Ok(refused("not_this_way", &item.description));
    }
    let mut by = crate::authority::current();
    by.origin = Origin::Local;
    Ok(press(ctx, Some(item), Some(&req.commit), &by).await)
}

const NOT_SHOWN: &str = "This machine doesn't show it as ready now. When it does, press \"Deploy the fix\" in Activity on this machine or in iii cloud, or write it here again.";

/// `commit`: no other goes.
async fn press(
    ctx: &Arc<Ctx>,
    item: Option<Raised>,
    commit: Option<&str>,
    by: &Authority,
) -> Value {
    let sent = match &item {
        Some(i) => {
            let of = (Some(&*i.of.environment), Some(&*i.of.about), commit);
            put_live(ctx, &i.activity, of, by).await
        }
        None => Err("not_ready".into()),
    };
    match sent {
        // The press is what was completed.
        Ok(()) => {
            let name = item.and_then(|i| i.of.name);
            json!({ "status": "completed", "message": on_its_way(name.as_deref()) })
        }
        Err(code) if code == worker::ON_MESSAGE => refused("not_ready", worker::ON_MESSAGE_SAYS),
        Err(code) => {
            // The item says it with the name of the branch.
            let said = item
                .and_then(|i| item_of(ctx, &i.id))
                .filter(|i| i.state == "open")
                .map_or_else(|| refusal(&code, None).words(), |i| i.description);
            json!({ "status": "refused", "message": said, "reason": code })
        }
    }
}

/// Puts the fix of a conversation live, for whoever asked and wherever they did: its item closes as
/// theirs, and a refusal opens it again. How the deploy goes from there is in `fixes`.
pub(crate) async fn put_live(
    ctx: &Arc<Ctx>,
    activity: &str,
    (environment, about, commit): (Option<&str>, Option<&str>, Option<&str>),
    by: &Authority,
) -> Result<(), String> {
    let mut open = ctx.store.with_conn(raised).unwrap_or_default();
    open.retain(|i| {
        i.state == "open"
            && i.activity == activity
            && environment.is_none_or(|e| i.of.environment == e)
            && about.is_none_or(|a| i.of.about == a)
    });
    // With more than one, the deploy asks which: none of them is on its way.
    if let [one] = &open[..] {
        close_and_tell(ctx, &one.id, by, "resolved").await;
    }
    let of = (environment, about, commit);
    let sent = crate::federation::fixes::deploy(ctx, activity, of).await;
    fixes(ctx).await;
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// The deploy has begun, and nothing says that it is over (D-234).
    #[test]
    fn a_deploy_that_began_is_not_said_to_be_live() {
        let fix = on_its_way(Some("Fix #6 · production"));
        assert!(
            fix.starts_with("“Fix #6 · production” is going live now."),
            "{fix}"
        );
        for name in [None, Some("Prepare the deploy · production")] {
            let said = on_its_way(name);
            assert!(said.starts_with("It is going live now."), "{said}");
        }
        for says in [
            "not live yet",
            "Activity on this machine",
            "My work in iii cloud",
        ] {
            assert!(fix.contains(says), "{fix}");
        }
    }

    /// What a refusal says is what happened: only iii cloud's silence is iii cloud's.
    #[test]
    fn a_refusal_says_who_did_not_answer() {
        for code in ["worker_missing", "worker_silent"] {
            let said = refusal(code, None).words();
            assert!(said.starts_with("The iii-cloud worker"), "{code}: {said}");
            assert!(said.contains("Nothing changed"), "{code}: {said}");
        }
        // Too long to answer may be after it took it.
        let said = |code: &str| refusal(code, None).words();
        assert_eq!(said("cloud_unreachable"), said("no_answer"));
    }

    /// D-92: a refusal read "iii cloud didn't take it (main_moved)". The list is every code the
    /// worker has, which a test of its own keeps whole.
    #[test]
    fn every_refusal_says_what_happened_and_what_to_do_and_none_shows_a_code() {
        let listed: Vec<Value> = serde_json::from_str(include_str!(
            "../../../iii-cloud/ui/src/__tests__/worker-codes.json"
        ))
        .unwrap();
        // What a deploy runs through: a code of these has words of its own.
        let deploys = [
            include_str!("../../../iii-cloud/src/deploy.rs"),
            include_str!("../../../iii-cloud/src/cloud.rs"),
            include_str!("../../../iii-cloud/src/tool.rs"),
        ]
        .map(|source| source.split("#[cfg(test)]").next().unwrap());
        let mut codes: Vec<(String, bool)> = listed
            .iter()
            .map(|entry| {
                let code = entry["code"].as_str().unwrap();
                let quoted = format!("\"{code}\"");
                let known = deploys.iter().any(|source| source.contains(&quoted));
                (crate::federation::fixes::code_of(code), known)
            })
            .collect();
        for code in [
            "not_ready",
            "invalid_input",
            "failed",
            "worker_missing",
            "worker_silent",
        ] {
            codes.push((code.into(), true));
        }
        for code in ["wrong_worktree", "no_project", "signed_out", "no_answer"] {
            codes.push((code.into(), true));
        }
        codes.push(("a_code_of_next_year".into(), false));
        assert!(codes.iter().filter(|(_, known)| *known).count() > 30);
        for (code, known) in codes {
            let refusal = refusal(&code, Some("main"));
            let said = refusal.words();
            assert!(!said.contains('_') && !said.contains('('), "{code}: {said}");
            assert!(said.ends_with('.'), "{code}: {said}");
            assert!(
                !known || refusal.said != OTHER,
                "{code} has no words of its own"
            );
            let solved = ["again", "Ask", "nowhere"]
                .iter()
                .any(|way| said.contains(way));
            assert!(solved, "{code} does not say what to do: {said}");
        }
        assert_eq!(
            refusal("main_moved", Some("main")).words(),
            "main changed since the check. Ask the agent to check it again."
        );
    }

    const FAILED: &str = "d42";

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute_batch("INSERT INTO activities (id, kind, project_id) VALUES ('s1', 'agent.session', 'p1');")
            })
            .unwrap();
        store
    }

    /// The worker's word on the fix of `about`, and the settling that follows it.
    fn told(store: &Store, about: &str, last: Value, seen: &Value) -> Vec<String> {
        let (deployment, incident) = match about {
            "i1" => (None, Some(about)),
            "errors" | "unpublished" => (None, None),
            _ => (Some(about), None),
        };
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO fixes (activity_id, environment_id, about, deployment_id, incident_id, at, last, closed_at)
                     VALUES ('s1', 'e1', ?1, ?2, ?3, 1, ?4, ?5)",
                    params![about, deployment, incident, last.to_string(), last["closed"].as_i64()],
                )
                .map(|_| ())
            })
            .unwrap();
        again(store, seen)
    }

    fn again(store: &Store, seen: &Value) -> Vec<String> {
        let seen: Vec<Environment> = serde_json::from_value(json!([seen])).unwrap();
        static NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
        let now = NOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let events = store.with_tx(|c| settle(c, &seen, now)).unwrap();
        events.into_iter().map(|e| e.op).collect()
    }

    /// `(state, title)` of every item, in the order they were raised.
    fn items(store: &Store) -> Vec<(String, String)> {
        let mut all = store.with_conn(raised).unwrap();
        all.reverse();
        all.into_iter().map(|i| (i.state, i.title)).collect()
    }

    /// `(id, label)` of the first button of the last item, or `dismiss`.
    fn button(store: &Store) -> (String, String) {
        let actions: String = store
            .with_conn(|c| {
                c.query_row(
                    "SELECT actions FROM attention ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        let first = &serde_json::from_str::<Value>(&actions).unwrap()[0];
        let word = |key: &str| first[key].as_str().unwrap().to_owned();
        (word("id"), word("label"))
    }

    fn open(title: &str) -> (String, String) {
        ("open".into(), title.into())
    }

    fn closed(title: &str) -> (String, String) {
        ("resolved".into(), title.into())
    }

    fn a_ready(files: u32, commit: &str) -> Value {
        json!({ "state": "ready", "files": files, "commit": commit })
    }

    /// Production with #41 live, and #42, the newest, broken.
    fn broken() -> Value {
        json!({ "id": "e1", "name": "production", "production": true, "health": "healthy",
            "current": { "id": "d41", "number": 41 }, "latest": { "id": FAILED, "number": 42, "status": "failed" } })
    }

    fn serving(id: &str, number: u32) -> Value {
        json!({ "id": "e1", "name": "production", "health": "healthy", "current": { "id": id, "number": number } })
    }

    /// D-330: "Checked on this machine" said nothing of what the fix does.
    #[test]
    fn a_ready_fix_says_its_main_change_and_how_many_more() {
        let store = store();
        let change = |what: &str| json!({ "what": what, "files": [{ "file": "a" }] });
        let changed = |changes: Value| {
            store
                .with_conn(|c| {
                    c.execute(
                        "INSERT OR REPLACE INTO fix_changes (handoff_id, changes) VALUES ('h1', ?1)",
                        [json!({ "changes": changes }).to_string()],
                    )
                    .map(|_| ())
                })
                .unwrap();
        };
        let ready = |why: Option<&str>| {
            let mut last = a_ready(3, "a");
            last["handoff_id"] = json!("h1");
            if let Some(why) = why {
                last["deploy"] = json!({ "state": "refused", "why": why });
            }
            last
        };
        let says = || store.with_conn(raised).unwrap().remove(0).description;
        let deploy = "Checked on this machine. Deploy it to get your change live in production.";
        changed(json!([
            change("Charges by weight."),
            change("Adds a test"),
            change("Adds /health")
        ]));
        assert_eq!(told(&store, FAILED, ready(None), &broken()), ["set"]);
        assert_eq!(
            says(),
            format!("Charges by weight, and 2 more changes. {deploy}")
        );
        // Its agent said more of it since: the same item says so.
        changed(json!([change("Charges by weight")]));
        assert_eq!(again(&store, &broken()), ["set"]);
        assert_eq!(says(), format!("Charges by weight. {deploy}"));
        changed(json!([{ "files": [{ "file": "a" }] }]));
        assert_eq!(again(&store, &broken()), ["set"]);
        assert_eq!(says(), deploy);
        // Refused, what counts is why.
        changed(json!([change("Charges by weight")]));
        told(&store, FAILED, ready(Some("main_moved")), &broken());
        assert!(!says().contains("weight"), "{}", says());
    }

    #[test]
    fn a_fix_waits_once_from_ready_until_it_goes_up() {
        let store = store();
        let working = json!({ "state": "working" });
        assert!(told(&store, FAILED, working.clone(), &broken()).is_empty());
        assert_eq!(told(&store, FAILED, a_ready(3, "a"), &broken()), ["set"]);
        // Read again, or after a restart, with the link still unread: the same one.
        assert!(again(&store, &broken()).is_empty());
        assert!(again(&store, &json!({ "id": "other" })).is_empty());
        assert_eq!(items(&store), [open("Fix ready · 3 files")]);
        let said = store.with_conn(raised).unwrap().remove(0);
        assert_eq!(
            said.description,
            "Checked on this machine. Deploy it to get your change live in production."
        );

        // The person asked the agent for more: the same one waits again when the agent ends.
        assert_eq!(told(&store, FAILED, working.clone(), &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, a_ready(3, "a"), &broken()), ["set"]);
        assert_eq!(items(&store), [open("Fix ready · 3 files")]);
        // Another commit is another one to look at.
        assert_eq!(told(&store, FAILED, working, &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, a_ready(1, "b"), &broken()), ["set"]);
        assert_eq!(
            items(&store),
            [closed("Fix ready · 3 files"), open("Fix ready · 1 file")]
        );

        // On its way it waits for nobody; refused, it does, and says why.
        let going = |state: &str| {
            let mut last = a_ready(1, "b");
            last["deploy"] =
                json!({ "state": state, "why": (state == "refused").then_some("values_changed") });
            last
        };
        assert_eq!(told(&store, FAILED, going("sending"), &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, going("refused"), &broken()), ["set"]);
        let said = store.with_conn(raised).unwrap().remove(0);
        assert_eq!(
            said.description,
            "A setting changed since the check. Ask the agent to check it again."
        );
        assert_eq!(button(&store).0, "check_again");
        // What the person solves is tried again from here.
        let mut busy = going("refused");
        busy["deploy"]["why"] = json!("deploy_busy");
        assert_eq!(told(&store, FAILED, busy, &broken()), ["set"]);
        assert_eq!(button(&store).0, "deploy");
        let mut sent = going("sent");
        sent["closed"] = json!(5);
        assert_eq!(told(&store, FAILED, sent, &serving("d43", 43)), ["clear"]);
        assert!(again(&store, &serving("d43", 43)).is_empty());
        assert!(items(&store).iter().all(|(state, _)| state == "resolved"));
    }

    /// Asked to check it again, the agent takes a moment to begin: the refusal does not come back
    /// meanwhile, and does when nothing begins.
    #[test]
    fn what_the_agent_was_asked_to_check_again_does_not_wait_for_the_person() {
        let store = store();
        let mut refused = a_ready(1, "a");
        refused["deploy"] = json!({ "state": "refused", "why": "main_moved" });
        let mut place = broken();
        place["branch"] = json!("main");
        assert_eq!(told(&store, FAILED, refused, &place), ["set"]);
        let said = store.with_conn(raised).unwrap().remove(0);
        assert!(
            said.description
                .starts_with("main changed since the check.")
        );
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE attention SET state = 'resolved', resolved_at = 1000,
                            resolved_by = '{\"actor\":{\"type\":\"user\"},\"reason\":\"check_again\"}'",
                    [],
                )
            })
            .unwrap();
        let seen: Vec<Environment> = serde_json::from_value(json!([place])).unwrap();
        let at = |now: i64| store.with_tx(|c| settle(c, &seen, now)).unwrap().len();
        assert_eq!(at(2_000), 0, "it begins");
        assert_eq!(at(1_000 + BEGINS_MS), 1, "nothing began");
    }

    #[test]
    fn it_ends_when_the_person_stops_the_agent_or_puts_it_aside() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        assert_eq!(
            told(&store, FAILED, json!({ "state": "stopped" }), &broken()),
            ["clear"]
        );
        assert!(again(&store, &broken()).is_empty());

        told(&store, FAILED, a_ready(2, "b"), &broken());
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE attention SET state = 'dismissed' WHERE state = 'open'",
                    [],
                )
            })
            .unwrap();
        assert!(again(&store, &broken()).is_empty(), "it stays put aside");
        assert_eq!(told(&store, FAILED, a_ready(2, "c"), &broken()), ["set"]);
    }

    /// D-93: it promised production would work again while the agent said it had not found why it
    /// broke.
    #[test]
    fn a_fix_promises_no_more_than_the_agent_is_sure_of() {
        let store = store();
        let said = |about: &str, cause: Value| {
            let mut last = a_ready(1, &format!("{about}{cause}"));
            last["cause"] = cause;
            told(&store, about, last, &broken());
            let all = store.with_conn(raised).unwrap();
            all.into_iter()
                .find(|i| i.of.about == about)
                .unwrap()
                .description
        };
        assert_eq!(
            said("i1", json!("found")),
            "Checked on this machine. Deploy it to get production working again."
        );
        assert_eq!(
            said("i1", json!("not_found")),
            "Checked, but the cause wasn't found. Deploying it may not get production working again."
        );
        assert_eq!(
            said("i1", Value::Null),
            "Checked on this machine. Deploy it to put the change live in production."
        );
        assert_eq!(
            said(FAILED, json!("not_found")),
            "Checked, but the cause wasn't found. Deploying it may not get your change live in production."
        );
        let mut last = a_ready(1, "with one that stays");
        last["leaves_out"] = json!({ "count": 1, "names": ["Later"] });
        told(&store, FAILED, last, &broken());
        assert_eq!(
            store.with_conn(raised).unwrap()[0].description,
            "Checked on this machine. Deploy it to get your change live in production. Leaves out your commit Later, not on GitHub yet."
        );
    }

    /// D-94: commits of the person's were offered as "the fix", with no word on what they are.
    /// D-188: nor on the first deploy, with nothing live to compare with. D-197: and one that stays in their
    /// folder was the name of what goes without it.
    #[test]
    fn commits_that_are_not_a_fix_say_which_they_are() {
        let store = store();
        let mut place = broken();
        let of = |names: &[&str], count: usize| json!({ "count": count, "names": names });
        let ready = |commits: Value, leaves_out: Value| {
            let mut ready = a_ready(1, "a");
            (ready["commits"], ready["leaves_out"]) = (commits, leaves_out);
            ready
        };
        let said = || {
            let all = store.with_conn(raised).unwrap();
            (all[0].title.clone(), all[0].description.clone())
        };
        let name = || store.with_conn(raised).unwrap()[0].of.name.clone().unwrap();
        let both = |title: &str, description: &str| (title.to_owned(), description.to_owned());
        // Whatever the folder has that is not live.
        place["not_live"] =
            json!({ "count": 9, "commits": [{ "sha": "1", "message": "Something else" }] });
        told(
            &store,
            "unpublished",
            ready(of(&["Ignora .venv/"], 1), Value::Null),
            &place,
        );
        let goes = "Checked on this machine. Deploy it to put your commits live in production.";
        assert_eq!(said(), both("Ready to deploy · Ignora .venv/", goes));
        assert_eq!(name(), "Publish commits · production");
        assert_eq!(button(&store), ("deploy".into(), "Deploy".into()));
        let three = of(&["Ignora .venv/", "Add coupons", "Fix"], 3);
        let next = told(
            &store,
            "unpublished",
            ready(three, of(&["Later"], 1)),
            &place,
        );
        assert_eq!(next, ["set"]);
        assert_eq!(
            said(),
            both(
                "Ready to deploy · Ignora .venv/ and 2 more",
                &format!("{goes} Leaves out your commit Later, not on GitHub yet."),
            )
        );
        // None of theirs goes: it has the name of the work, which says no commit of theirs goes, and says what stays.
        let four = of(&["One", "Two", "Three"], 4);
        told(&store, "unpublished", ready(Value::Null, four), &place);
        assert_eq!(
            said(),
            both(
                "Ready to deploy · 1 file",
                "Checked on this machine. Deploy it to put the change live in production. Leaves out your 4 commits, not on GitHub yet: One, Two, Three and 1 more.",
            )
        );
        assert_eq!(name(), "Prepare the deploy · production");
        // A fix is a fix, whatever else waits in the folder.
        told(&store, FAILED, a_ready(1, "b"), &place);
        assert_eq!(items(&store)[1], open("Fix ready · 1 file"));
        assert_eq!(button(&store).1, "Deploy the fix");
    }

    #[test]
    fn another_change_that_is_live_ends_it_and_a_rollback_does_not() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        let mut back = serving("d43", 43);
        back["current"]["rollback"] = json!(true);
        assert!(again(&store, &back).is_empty(), "the change is still out");
        assert_eq!(again(&store, &serving("d44", 44)), ["clear"]);
        assert_eq!(items(&store), [closed("Live again since #44")]);
        // One more on its way does not bring it back.
        let mut next = serving("d44", 44);
        next["latest"] = json!({ "id": "d45", "number": 45, "status": "queued" });
        assert!(again(&store, &next).is_empty());

        // It was over before the agent ended: nobody is told, then or later.
        let mut over = serving("d44", 44);
        over["latest"] = json!({ "id": "d44", "number": 44, "status": "live" });
        assert!(told(&store, "d40", a_ready(1, "z"), &over).is_empty());
        assert!(again(&store, &next).is_empty());
        assert_eq!(items(&store).len(), 2);
        // Not told which is the newest: not known to be over, so it waits.
        assert_eq!(
            told(&store, "d39", a_ready(1, "y"), &serving("d44", 44)),
            ["set"]
        );
    }

    #[test]
    fn two_fixes_of_one_conversation_are_two_items() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        assert_eq!(
            told(&store, "unpublished", a_ready(4, "b"), &broken()),
            ["set"]
        );
        assert_eq!(
            items(&store),
            [
                open("Fix ready · 2 files"),
                open("Ready to deploy · 4 files")
            ]
        );
        // What ends one leaves the other.
        assert_eq!(again(&store, &serving("d43", 43)), ["clear"]);
        assert_eq!(
            items(&store),
            [
                closed("Live again since #43"),
                open("Ready to deploy · 4 files")
            ]
        );
    }

    /// What the person puts up while the next fix works is not what ends that one.
    #[test]
    fn a_fix_of_this_machine_that_goes_live_does_not_end_the_next_one() {
        let store = store();
        let up = |id: &str, number: u32| {
            let mut e = serving(id, number);
            e["latest"] = json!({ "id": id, "number": number, "status": "live" });
            e
        };
        // The earlier one is ready, the next one works in the same conversation: it waits as it did.
        told(&store, "d40", a_ready(2, "a"), &broken());
        assert!(told(&store, FAILED, json!({ "state": "working" }), &broken()).is_empty());
        assert_eq!(items(&store), [open("Fix ready · 2 files")]);
        let first = store.with_conn(raised).unwrap().remove(0).id;

        // The next one is ready and takes it along; at work again, it gives the press back.
        let along = json!({ "state": "stopped", "why": "replaced", "goes_with": "h2" });
        told(&store, "d40", along, &broken());
        told(&store, FAILED, a_ready(3, "b"), &broken());
        assert_eq!(
            items(&store),
            [closed("Fix ready · 2 files"), open("Fix ready · 3 files")]
        );
        told(&store, FAILED, json!({ "state": "working" }), &broken());
        assert_eq!(told(&store, "d40", a_ready(2, "a"), &broken()), ["set"]);
        let waits = store.with_conn(raised).unwrap().into_iter();
        let waits: Vec<String> = waits.filter(|i| i.state == "open").map(|i| i.id).collect();
        assert_eq!(waits, [first], "one fix is one item");

        // The person puts it up as #43: the next one still waits for them when it is ready.
        let mut sent = a_ready(2, "a");
        (sent["deploy"], sent["closed"]) = (
            json!({ "state": "sent", "deployment_id": "d43", "number": 43 }),
            json!(5),
        );
        assert_eq!(told(&store, "d40", sent, &up("d43", 43)), ["clear"]);
        assert_eq!(
            told(&store, FAILED, a_ready(1, "c"), &up("d43", 43)),
            ["set"]
        );
        assert!(again(&store, &up("d43", 43)).is_empty());
        // Somebody else's ends it, as before.
        assert_eq!(again(&store, &up("d44", 44)), ["clear"]);
    }

    /// One press puts them all up, and the button says how many: the person's own commits are no fix.
    #[test]
    fn a_fix_that_takes_others_along_says_how_many_go_up() {
        let store = store();
        let with = |others: &[&str], commit: &str| {
            let mut last = a_ready(3, commit);
            last["carries"] = json!(others);
            last
        };
        for (others, label) in [
            (&[][..], "Deploy the fix"),
            (&["h1"][..], "Deploy both fixes"),
            (&["h1", "h2"][..], "Deploy 3 fixes"),
            // One of them went up by itself meanwhile: the same item says so.
            (&["h2"][..], "Deploy both fixes"),
        ] {
            assert_eq!(
                told(&store, FAILED, with(others, "a"), &broken()),
                ["set"],
                "{label}"
            );
            assert_eq!(button(&store), ("deploy".into(), label.into()));
        }
        assert_eq!(items(&store).len(), 1);
        // Refused, the first button is what comes next.
        let mut refused = with(&["h1"], "a");
        refused["deploy"] = json!({ "state": "refused", "why": "main_moved" });
        told(&store, FAILED, refused, &broken());
        assert_eq!(button(&store).1, "Ask to check it again");
        told(&store, "unpublished", with(&["h1"], "b"), &broken());
        assert_eq!(button(&store).1, "Deploy");
    }

    #[test]
    fn an_incident_is_over_only_with_another_deployment_that_is_well() {
        let store = store();
        let sick = |id: &str, number: u32| {
            let mut e = serving(id, number);
            e["health"] = json!("degraded");
            e["needs"] = json!([{ "kind": "crash_loop", "count": 1 }]);
            e
        };
        told(&store, "i1", a_ready(1, "a"), &sick("d41", 41));
        // Well between two crashes, and a new one that is as sick.
        assert!(again(&store, &serving("d41", 41)).is_empty());
        assert!(again(&store, &sick("d42", 42)).is_empty());
        assert_eq!(again(&store, &serving("d42", 42)), ["clear"]);
        // Nothing on this machine says that errors ended.
        told(&store, "errors", a_ready(1, "b"), &serving("d42", 42));
        assert!(again(&store, &serving("d43", 43)).is_empty());
    }
}
